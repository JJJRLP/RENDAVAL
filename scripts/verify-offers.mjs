// Read only and needs no keys. Checks the saved loan offers run against Stellar testnet.
//   npm run offers:verify
import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';
import { Address, Contract, Networks, TransactionBuilder, rpc, scValToNative } from '@stellar/stellar-sdk';

const saved = JSON.parse(readFileSync(new URL('./evidence/offers.json', import.meta.url), 'utf8'));
const server = new rpc.Server('https://soroban-testnet.stellar.org');
const addr = s => new Address(s).toScVal();

async function read(id, method, ...args) {
  const source = await server.getAccount(saved.operator);
  const tx = new TransactionBuilder(source, { fee: '100', networkPassphrase: Networks.TESTNET })
    .addOperation(new Contract(id).call(method, ...args)).setTimeout(60).build();
  const sim = await server.simulateTransaction(tx);
  assert(rpc.Api.isSimulationSuccess(sim), `${method}: ${sim.error}`);
  return scValToNative(sim.result.retval);
}
async function main() {
  for (const step of saved.steps) {
    const response = await fetch(`https://horizon-testnet.stellar.org/transactions/${step.hash}`);
    assert(response.ok, `${step.label}: transaction not found`);
    const tx = await response.json();
    assert.equal(tx.successful, true, `${step.label}: transaction failed`);
    assert.equal(tx.ledger, step.ledger, `${step.label}: different ledger`);
    console.log(`ok  ${step.label}`);
  }
  const config = await read(saved.offers, 'get_config');
  assert.equal(config.book, saved.book);
  assert.equal(config.treasury, saved.treasury);
  assert.equal(config.operator, saved.operator);
  const position = await read(saved.offers, 'get_position', addr(saved.vault));
  assert.equal(position.lender, saved.lender);
  assert.equal(position.withdrawn, true);
  const { loan } = await read(saved.book, 'get_loan', addr(saved.vault));
  assert.equal(loan.status[0], 'Repaid');
  assert.equal(loan.lender, saved.offers);
  console.log(`\nAll ${saved.steps.length} transactions succeeded. The loan is repaid and the lender was paid.`);
}
main().catch(error => { console.error(error.message); process.exitCode = 1; });
