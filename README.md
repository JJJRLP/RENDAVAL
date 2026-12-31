# Rendaval

**A company with tokenized bonds borrows USDC for 30 days, at a cost it knows on day one, without selling its bonds.**

Built on Stellar. This is a testnet prototype. The bonds and the dollars have no real value, and the contracts have no external audit.

[Live app](https://vault-mvp-kappa.vercel.app/) · [Loan offers contract](https://stellar.expert/explorer/testnet/contract/CDY7CETBOTT53MACVBEULZWFENITB7OD3XJSUF6JUZGB56MBG6C7Z7GA) · [README en español](README.es.md)

## Who it is for

A company that holds tokenized government bonds and needs short-term cash. Today it has to sell the bonds. With Rendaval it locks them, receives USDC and gets all of them back when it repays.

Our first market is Mexico, where tokenized CETES already exist. Brazil is second. We have no agreement with an issuer and no pilot customer yet. What we learned from talking to people is in our [field work](docs/field-work.md).

## What we built during Stellar Hacks: Full Orbit

Rendaval started in November 2026 at a hackathon in Bolivia. At that point the only lender was a test key on our server. Since December 14 we added:

- **Loan offers**, a new contract in [contracts/loan-offers](contracts/loan-offers/src/lib.rs). A lender locks USDC and chooses the amount, the most it will lend against the bonds and the expiry date. A company accepts, and one transaction pays the company and opens the loan. If any part fails, nothing moves.
- **Recovery of bonds.** If a loan is never repaid and is written off, the lender can collect the bonds.
- **A Rendaval fee.** 0.3% of each offer loan goes to a separate Rendaval account, visible on chain.
- **A full loan on testnet**, with a command that checks it without any keys.
- **Automatic checks** on every push: contract tests, lint, types, app build and the testnet check.

Everything else in this repository was built before December 14.

## Check it yourself

You need Node.js 22.12 or newer. No keys and no account.

```sh
git clone https://github.com/JJJRLP/RENDAVAL.git
cd RENDAVAL
npm ci
npm run offers:verify
```

This reads the saved run and confirms on Stellar testnet that all 19 transactions succeeded, the loan was repaid and the lender was paid.

The loan, step by step:

1. [The lender locks 1 USDC in an offer](https://stellar.expert/explorer/testnet/tx/244fb5af28186db6f26785fb37ffa1088d147091b91f0a3d704533a23f65f1dc).
2. [The company deposits 2 bonds in its own vault](https://stellar.expert/explorer/testnet/tx/7fac1c0006bf9446a495fd61ec1df7aafe07c544eb7b1a7b02da66a8ad2a09da).
3. [The company accepts](https://stellar.expert/explorer/testnet/tx/4cd5ef34ce03924ab8763e7ea17dc1349e3b631a3fae35af5760b2eebd94dd1d). It receives 0.997 USDC and Rendaval receives 0.003 USDC.
4. [The company repays 1.0066667 USDC](https://stellar.expert/explorer/testnet/tx/3ea3b4ba6e15add03d36cdfbe6606fb47a7c42801562b41f6cf4c38a71465ad3) and gets both bonds back in the same transaction.
5. [The lender withdraws 1.0066667 USDC](https://stellar.expert/explorer/testnet/tx/5484c275b7c46ea46d21fbacdd14d00855584e556b16c4a7d2bf524ca71e4a0e).

Contracts on testnet: [loan offers](https://stellar.expert/explorer/testnet/contract/CDY7CETBOTT53MACVBEULZWFENITB7OD3XJSUF6JUZGB56MBG6C7Z7GA), [loan book](https://stellar.expert/explorer/testnet/contract/CB6VYHQXCB3EKR4Q43LNDH7Y6GZXURIUBTOCHBWPCNSACANPHKSMSSKN), [bond rules](https://stellar.expert/explorer/testnet/contract/CCLLGSFJ2TOS22SH644XPL4Z7HLZJRPSJBFQII3VXT6T6745NUZ5HUKC) and [the vault of this loan](https://stellar.expert/explorer/testnet/contract/CAKZRBIHIH62PGXM3F7OH2YMKDFDEQGPXKBDWFEYWB56FRX7J4OJAY4O).

## How to run it

**Contract tests.** You need Rust with rustup and Stellar CLI 30.0.1.

```sh
npm run test:contracts
```

**The app.** It needs your own testnet keys for Pollar, Didit and Trustless Work.

```sh
cp .env.example .env.local
npm run dev
```

Open http://localhost:3000/app. Each variable is explained in the [Spanish README](README.es.md#puesta-en-marcha).

## How it works

Each loan has its own vault contract that holds only its bonds. The loan book records the debt, the price and the health of the loan. The offers contract holds the lenders' USDC and is the lender of record in the book. When a loan is repaid, the money returns to the offers contract and only that lender can receive it.

A company can borrow up to 50% of the value of its bonds. Interest is 8% a year for 30 days. At 85% debt to value, or if the loan is not repaid on time, the bonds can be sold to a buyer the issuer has approved. The lender is paid first and the company keeps what is left.

The contract interface is in [contracts/INTERFAZ.md](contracts/INTERFAZ.md), in Spanish.

## What is simulated or missing

- **The app does not use loan offers yet.** The live app still runs the November flow, with one test lender through Trustless Work. Loan offers work in the contract and in the testnet run.
- The bond on testnet is a test asset. There is no custodian behind it.
- The rate and the term are fixed in the loan book. Lenders cannot change them.
- Lenders are not verified yet.
- The bond issuer publishes the price. There is no independent oracle.
- Rendaval's operator signs each loan together with the company.
- Three internal reviews found no way to steal funds in the November contracts. The new contract has its own tests but no separate review by a security firm. None of this is ready for real money.

## License

[MIT](LICENSE)
