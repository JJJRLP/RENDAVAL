// Testnet only. Deploys the loan offers contract and runs one full loan through it.
//   node --env-file=.env.local scripts/deploy-offers.mjs --check   read only
//   node --env-file=.env.local scripts/deploy-offers.mjs           deploy and run
// Safe to run again: finished steps are read from the journal and not repeated.
import { existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { dirname } from 'node:path';
import { createHash, randomBytes } from 'node:crypto';
import assert from 'node:assert/strict';
import {
  Address, Asset, Contract, Keypair, Networks, Operation, TransactionBuilder, authorizeEntry,
  nativeToScVal, rpc, scValToNative,
} from '@stellar/stellar-sdk';

const JOURNAL = 'scripts/evidence/offers.json';
const WASM = process.env.OFFERS_WASM ?? 'contracts/target/wasm32v1-none/release/rendaval_loan_offers.wasm';
const BOOK = 'CB6VYHQXCB3EKR4Q43LNDH7Y6GZXURIUBTOCHBWPCNSACANPHKSMSSKN';
const RULES = 'CCLLGSFJ2TOS22SH644XPL4Z7HLZJRPSJBFQII3VXT6T6745NUZ5HUKC';
const SERIES = 'OFFERS_DEMO';
const UNIT = 10_000_000n;
const PRINCIPAL = UNIT; // 1 USDC against 2 bonds
const FACE = 2n * UNIT;
const DEBT = PRINCIPAL + (PRINCIPAL + 149n) / 150n;
const FEE = PRINCIPAL * 30n / 10000n;

function secret(name) {
  assert(process.env[name], `Missing ${name} in .env.local`);
  return Keypair.fromSecret(process.env[name]);
}
const operator = secret('VAULT_SECRET_KEY');
const issuer = secret('BOND_ISSUER_SECRET_KEY');
const lender = secret('LENDER_SECRET_KEY');
// Demo accounts are derived in memory so nobody has to store more keys.
const derived = role => Keypair.fromRawEd25519Seed(
  createHash('sha256').update(process.env.VAULT_SECRET_KEY).update(`rendaval-offers-v1-${role}`).digest());
const company = derived('company');
const treasury = derived('treasury');
const signers = [operator, issuer, lender, company, treasury];

const server = new rpc.Server('https://soroban-testnet.stellar.org');
const bondAsset = new Asset('RBOND', issuer.publicKey());
const usdcAsset = new Asset('USDC', 'GBBD47IF6LWK7P7MDEVSCWR7DPUWV3NY3DTQEVFL4NAT4AQH3ZLLFLA5');
const BOND = bondAsset.contractId(Networks.TESTNET);
const USDC = usdcAsset.contractId(Networks.TESTNET);
const addr = s => new Address(s).toScVal();
const i128 = n => nativeToScVal(BigInt(n), { type: 'i128' });
const u32 = n => nativeToScVal(n, { type: 'u32' });
const u64 = n => nativeToScVal(BigInt(n), { type: 'u64' });
const sym = s => nativeToScVal(s, { type: 'symbol' });

const journal = existsSync(JOURNAL) ? JSON.parse(readFileSync(JOURNAL, 'utf8')) : {
  network: 'TESTNET', startedAt: new Date().toISOString(), book: BOOK, rules: RULES,
  operator: operator.publicKey(), issuer: issuer.publicKey(), lender: lender.publicKey(),
  company: company.publicKey(), treasury: treasury.publicKey(), salts: {}, steps: [], checks: {},
};
function save() {
  const text = JSON.stringify(journal, (_, v) => typeof v === 'bigint' ? v.toString() : v, 2);
  assert(!/\bS[A-Z2-7]{55}\b/.test(text), 'Refusing to write a secret key');
  mkdirSync(dirname(JOURNAL), { recursive: true });
  const tmp = `${JOURNAL}.tmp.${process.pid}`;
  writeFileSync(tmp, text + '\n', { mode: 0o600 });
  renameSync(tmp, JOURNAL);
}
function salt(name) {
  if (!journal.salts[name]) { journal.salts[name] = randomBytes(32).toString('hex'); save(); }
  return Buffer.from(journal.salts[name], 'hex');
}
async function build(ops, source) {
  const builder = new TransactionBuilder(await server.getAccount(source.publicKey()),
    { fee: '1000000', networkPassphrase: Networks.TESTNET });
  for (const op of ops) builder.addOperation(op);
  return builder.setTimeout(180).build();
}
async function read(id, method, ...args) {
  const sim = await server.simulateTransaction(await build([new Contract(id).call(method, ...args)], operator));
  assert(rpc.Api.isSimulationSuccess(sim), `${method}: ${sim.error}`);
  return scValToNative(sim.result.retval);
}
const balance = (token, who) => read(token, 'balance', addr(who));

function recordResult(step, r) {
  step.status = r.status;
  step.ledger = r.ledger;
  const value = r.returnValue ? scValToNative(r.returnValue) : null;
  step.value = typeof value === 'bigint' ? value.toString() : typeof value === 'object' ? null : value;
  delete step.xdr;
  save();
  assert.equal(r.status, 'SUCCESS', `${step.label} failed: ${step.hash}`);
  return step.value;
}
async function confirm(step) {
  for (let n = 0; n < 40; n++) {
    const r = await server.getTransaction(step.hash);
    if (r.status !== 'NOT_FOUND') return recordResult(step, r);
    await new Promise(done => setTimeout(done, 1500));
  }
  throw new Error(`No result yet for ${step.label}. Check ${step.hash} manually and run again.`);
}
async function sendAndConfirm(step, tx) {
  const sent = await server.sendTransaction(tx);
  if (sent.status === 'ERROR' || sent.status === 'TRY_AGAIN_LATER') {
    const r = await server.getTransaction(step.hash);
    if (r.status !== 'NOT_FOUND') return recordResult(step, r);
    throw new Error(`${step.label} was not accepted by the network: ${sent.status}. Run again to reconcile ${step.hash}.`);
  }
  const value = await confirm(step);
  console.log(`${step.label}: https://stellar.expert/explorer/testnet/tx/${step.hash}`);
  return value;
}
async function submit(label, source, ops, soroban) {
  const done = journal.steps.find(s => s.label === label);
  if (done) {
    if (done.status === 'SUCCESS') return done.value;
    if (done.status === 'FAILED') throw new Error(`${done.label} previously failed: ${done.hash}`);
    const r = await server.getTransaction(done.hash);
    if (r.status !== 'NOT_FOUND') return recordResult(done, r);
    if (!done.xdr) {
      // Legacy entries can still be confirmed by hash.
      return confirm(done);
    }
    const tx = TransactionBuilder.fromXDR(done.xdr, Networks.TESTNET);
    assert.equal(Buffer.from(tx.hash()).toString('hex'), done.hash, `Journal hash mismatch for ${label}`);
    const maxTime = Number(tx.timeBounds?.maxTime);
    assert(Number.isSafeInteger(maxTime) && maxTime > 0, `Missing transaction expiry for ${label}`);
    if (!(Number(r.latestLedgerCloseTime) > maxTime)) return sendAndConfirm(done, tx);

    const oldestLedger = Number(r.oldestLedger);
    assert(Number.isSafeInteger(oldestLedger) && oldestLedger > 0 && oldestLedger <= done.signedLedger,
      `${label} expired (${done.hash}) outside the available RPC history. Verify manually before retrying.`);
  }
  const preSignLedger = (await server.getLatestLedger()).sequence;
  let tx = await build(ops, source);
  if (soroban) {
    const sim = await server.simulateTransaction(tx);
    assert(rpc.Api.isSimulationSuccess(sim), `${label}: ${sim.error}`);
    for (const [n, auth] of sim.result.auth.entries()) {
      if (auth.credentials.type === 'sorobanCredentialsSourceAccount') continue;
      const who = Address.fromScAddress(auth.credentials.value.address).toString();
      const key = signers.find(k => k.publicKey() === who);
      assert(key, `${label}: unexpected signature request from ${who}`);
      sim.result.auth[n] = await authorizeEntry(auth, key, sim.latestLedger + 100, Networks.TESTNET);
    }
    tx = rpc.assembleTransaction(tx, sim).build();
    // Signed entries change the footprint, so simulate again with real signatures.
    const enforced = await server.simulateTransaction(tx, undefined, 'enforce');
    assert(rpc.Api.isSimulationSuccess(enforced), `${label}: ${enforced.error}`);
  }
  tx.sign(source);
  const step = {
    label,
    hash: Buffer.from(tx.hash()).toString('hex'),
    status: 'PENDING',
    xdr: tx.toXDR(),
    signedLedger: preSignLedger,
  };
  // Replace an expired attempt only after the new transaction is ready to save.
  if (done) journal.steps.splice(journal.steps.indexOf(done), 1);
  journal.steps.push(step);
  save();
  return sendAndConfirm(step, tx);
}
const call = (label, source, id, method, ...args) =>
  submit(label, source, [new Contract(id).call(method, ...args)], true);
const classic = (label, source, ...ops) => submit(label, source, ops, false);

async function exists(key) {
  try { await server.getAccount(key.publicKey()); return true; } catch { return false; }
}
async function check() {
  assert.equal((await server.getNetwork()).passphrase, Networks.TESTNET);
  const config = await read(BOOK, 'get_config');
  assert.equal(config.operator, operator.publicKey(), 'VAULT_SECRET_KEY is not the book operator');
  assert.equal(config.publisher, operator.publicKey(), 'The operator is not the price publisher');
  assert.equal(config.issuer, issuer.publicKey(), 'BOND_ISSUER_SECRET_KEY is not the book issuer');
  assert.equal(config.usdc, USDC);
  assert.equal(config.rules, RULES);
  for (const [role, account] of [['operator', operator], ['issuer', issuer], ['lender', lender]]) {
    assert.equal(journal[role], account.publicKey(), `Journal belongs to a different ${role} account`);
  }
  const funds = await balance(USDC, lender.publicKey());
  const lenderStepStarted = journal.steps.some(s => s.label === 'company_interest_money' || s.label === 'create_offer');
  if (!lenderStepStarted) {
    assert(funds >= 2n * PRINCIPAL, 'The lender needs at least 2 testnet USDC. See scripts/fund-lender.ts');
  }
  assert(existsSync(WASM), `Contract file not found: ${WASM}`);
  console.log(`Keys match the loan book. Lender has ${Number(funds) / 1e7} testnet USDC.`);
}
async function main() {
  await check();
  if (process.argv.includes('--check')) return;

  const wasm = readFileSync(WASM);
  const hash = createHash('sha256').update(wasm).digest();
  if (journal.wasm) assert.equal(journal.wasm, hash.toString('hex'), 'The contract changed. Move the old journal away first.');
  journal.wasm = hash.toString('hex');
  save();

  for (const [name, key] of [['company', company], ['treasury', treasury]]) {
    const label = `create_${name}`;
    if (journal.steps.some(s => s.label === label) || !await exists(key)) {
      await classic(label, operator, Operation.createAccount({ destination: key.publicKey(), startingBalance: '20' }));
    }
  }
  await classic('company_trustlines', company,
    Operation.changeTrust({ asset: usdcAsset }), Operation.changeTrust({ asset: bondAsset }));
  await classic('treasury_trustline', treasury, Operation.changeTrust({ asset: usdcAsset }));

  await submit('upload_offers', operator, [Operation.uploadContractWasm({ wasm })], true);
  const offers = await submit('deploy_offers', operator, [Operation.createCustomContract({
    address: new Address(operator.publicKey()), wasmHash: hash, salt: salt('offers'),
    constructorArgs: [addr(BOOK), addr(USDC), addr(treasury.publicKey()), addr(operator.publicKey())],
  })], true);
  journal.offers = offers;
  save();

  const xdr = Buffer.from(bondAsset.toXDRObject().toXDR());
  await call('register_series', issuer, BOOK, 'register_series', sym(SERIES), nativeToScVal(xdr));
  await call(`publish_price_${new Date().toISOString().slice(0, 10)}`, operator, BOOK, 'publish_price', sym(SERIES), i128(UNIT));
  await call('authorize_company', issuer, RULES, 'set_authorized', addr(BOND), addr(company.publicKey()), nativeToScVal(true));
  await classic('issue_bonds', issuer, Operation.payment({ destination: company.publicKey(), asset: bondAsset, amount: '2' }));
  // The company needs a little extra USDC to pay the interest.
  await classic('company_interest_money', lender, Operation.payment({ destination: company.publicKey(), asset: usdcAsset, amount: '0.02' }));

  const expires = Math.floor(Date.now() / 1000) + 30 * 86400;
  const offer = await call('create_offer', lender, offers, 'create_offer',
    addr(lender.publicKey()), i128(PRINCIPAL), u32(5000), u64(expires));
  const vault = await call('create_vault', operator, BOOK, 'create_vault', nativeToScVal(salt('vault')), sym(SERIES),
    addr(company.publicKey()), addr(offers), i128(FACE), i128(PRINCIPAL));
  const { delivery } = await read(BOOK, 'get_vault', addr(vault));
  await call('authorize_vault', issuer, RULES, 'set_authorized', addr(BOND), addr(vault), nativeToScVal(true));
  await call('authorize_delivery', issuer, RULES, 'set_authorized', addr(BOND), addr(delivery), nativeToScVal(true));
  await call('deposit_bonds', company, BOND, 'transfer', addr(company.publicKey()), addr(vault), i128(FACE));

  await call('accept_offer', company, offers, 'accept', u32(Number(offer)), addr(vault));
  await call('repay_loan', company, BOOK, 'repay', addr(vault));
  const paid = await call('withdraw', lender, offers, 'withdraw', addr(vault));

  assert.equal(BigInt(paid), DEBT, 'The lender was not paid the full debt');
  assert.equal(await balance(BOND, company.publicKey()), FACE, 'The company did not get its bonds back');
  assert.equal(await balance(USDC, treasury.publicKey()), FEE, 'The fee did not reach the Rendaval account');
  assert.equal((await read(BOOK, 'get_loan', addr(vault))).loan.status[0], 'Repaid');
  journal.vault = vault;
  journal.checks = { lenderPaid: paid, fee: FEE, bondsReturned: FACE, finishedAt: new Date().toISOString() };
  save();
  console.log(`\nDone. Loan offers contract: ${offers}\nEvidence saved in ${JOURNAL}`);
}
main().catch(error => { console.error(error.message); process.exitCode = 1; });
