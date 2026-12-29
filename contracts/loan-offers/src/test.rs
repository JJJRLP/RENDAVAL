extern crate std;
use super::*;
use rendaval_loan_book::{LoanBook, LoanBookClient};
use rendaval_loan_vault as vault_code;
use soroban_sdk::{
    testutils::{Address as _, IssuerFlags, Ledger, MockAuth, MockAuthInvoke},
    xdr::{AlphaNum4, Asset, AssetCode4, Limits, ScAddress, WriteXdr},
    Bytes, IntoVal,
};

// Same encoding as the book's private storage key. Native tests cannot deploy the vault Wasm.
#[contracttype]
enum BookKey {
    Vault(Address),
}
struct F {
    e: Env,
    book: Address,
    offers: Address,
    usdc: Address,
    bond: Address,
    lender: Address,
    other: Address,
    company: Address,
    buyer: Address,
    treasury: Address,
    series: Symbol,
}
const FACE: i128 = 200 * SCALE;
const LOAN: i128 = 100 * SCALE;
const DEBT: i128 = LOAN + (LOAN + 149) / 150;
impl F {
    fn new() -> Self {
        let e = Env::default();
        e.mock_all_auths();
        e.ledger().with_mut(|l| {
            l.timestamp = 1000;
            l.max_entry_ttl = TTL + 100;
        });
        let issuer = Address::generate(&e);
        let operator = Address::generate(&e);
        let asset = e.register_stellar_asset_contract_v2(issuer.clone());
        for flag in [IssuerFlags::RevocableFlag, IssuerFlags::RequiredFlag, IssuerFlags::ImmutableFlag] {
            asset.issuer().set_flag(flag);
        }
        let bond = asset.address();
        let ScAddress::Account(account) = (&asset.issuer().address()).try_into().unwrap() else { panic!() };
        let classic = Asset::CreditAlphanum4(AlphaNum4 {
            asset_code: AssetCode4([b'a', b'a', b'a', 0]),
            issuer: account,
        });
        let classic = Bytes::from_slice(&e, &classic.to_xdr(Limits::none()).unwrap());
        let usdc = e.register_stellar_asset_contract_v2(issuer.clone()).address();
        let account = || {
            let a = e.register_stellar_asset_contract_v2(Address::generate(&e)).issuer().address();
            token::StellarAssetClient::new(&e, &usdc).trust(&a);
            token::StellarAssetClient::new(&e, &bond).trust(&a);
            token::StellarAssetClient::new(&e, &bond).set_authorized(&a, &true);
            a
        };
        let book = Address::generate(&e);
        let rules = e.register(rendaval_bond_rules::BondRules, (issuer.clone(), book.clone(), operator.clone()));
        e.register_at(&book, LoanBook, (
            operator.clone(), issuer, usdc.clone(), rules.clone(), 7000u32, 8500u32, 2500u32, 86400u64,
            500u32, 30u32, 30u64, 60u64,
        ));
        let treasury = account();
        let offers = e.register(LoanOffers, (book.clone(), usdc.clone(), treasury.clone(), operator.clone()));
        let f = F {
            lender: account(), other: account(), company: account(), buyer: account(),
            series: Symbol::new(&e, "BOND_A"), e, book, offers, usdc, bond, treasury,
        };
        let usd = token::StellarAssetClient::new(&f.e, &f.usdc);
        for a in [&f.lender, &f.other, &f.company, &f.buyer] {
            usd.mint(a, &(1000 * SCALE));
        }
        token::StellarAssetClient::new(&f.e, &f.bond).set_admin(&rules);
        let b = f.book();
        b.register_series(&f.series, &classic);
        b.publish_price(&f.series, &SCALE);
        b.list_series(&f.series);
        f
    }
    fn book(&self) -> LoanBookClient<'_> { LoanBookClient::new(&self.e, &self.book) }
    fn o(&self) -> LoanOffersClient<'_> { LoanOffersClient::new(&self.e, &self.offers) }
    fn usd(&self, a: &Address) -> i128 { token::Client::new(&self.e, &self.usdc).balance(a) }
    fn bonds(&self, a: &Address) -> i128 { token::Client::new(&self.e, &self.bond).balance(a) }
    fn offer(&self, who: &Address, amount: i128, ltv: u32) -> u32 {
        self.o().create_offer(who, &amount, &ltv, &100_000)
    }
    fn vault(&self, lender: &Address, bonds: i128) -> Address {
        let (id, delivery) = (Address::generate(&self.e), Address::generate(&self.e));
        let mut c = vault_code::Config {
            book: self.book.clone(), bond: self.bond.clone(), usdc: self.usdc.clone(),
            borrower: self.company.clone(), lender: lender.clone(), delivery: None,
            recipient: self.company.clone(), state: vault_code::State::Pending,
        };
        self.e.register_at(&delivery, vault_code::LoanVault, (c.clone(),));
        c.delivery = Some(delivery.clone());
        self.e.register_at(&id, vault_code::LoanVault, (c,));
        let t = token::StellarAssetClient::new(&self.e, &self.bond);
        t.set_authorized(&id, &true);
        t.set_authorized(&delivery, &true);
        if bonds > 0 { t.mint(&id, &bonds); }
        self.e.as_contract(&self.book, || self.e.storage().persistent().set(
            &BookKey::Vault(id.clone()),
            &VaultSpec { series: self.series.clone(), borrower: self.company.clone(),
                lender: lender.clone(), face: FACE, principal: LOAN, delivery },
        ));
        id
    }
}
#[test]
fn offer_loan_repay_withdraw() {
    let f = F::new();
    let id = f.offer(&f.lender, 300 * SCALE, 5000);
    let v = f.vault(&f.offers, FACE);
    f.o().accept(&id, &v);
    assert_eq!(f.usd(&f.company), 1000 * SCALE + LOAN * 997 / 1000);
    assert_eq!(f.usd(&f.treasury), LOAN * 3 / 1000);
    assert_eq!(f.o().get_offer(&id).available, 200 * SCALE);
    assert_eq!(f.o().try_withdraw(&v), Err(Ok(Error::NotSettled)));
    f.book().repay(&v);
    assert_eq!(f.bonds(&f.company), FACE);
    assert_eq!(f.o().withdraw(&v), DEBT);
    assert_eq!(f.usd(&f.lender), 700 * SCALE + DEBT);
    assert_eq!(f.o().try_withdraw(&v), Err(Ok(Error::Withdrawn)));
}
#[test]
fn one_lender_cannot_take_another_lenders_money() {
    let f = F::new();
    let (a, b) = (f.offer(&f.lender, LOAN, 5000), f.offer(&f.other, LOAN, 5000));
    let (va, vb) = (f.vault(&f.offers, FACE), f.vault(&f.offers, FACE));
    f.o().accept(&a, &va);
    f.o().accept(&b, &vb);
    f.book().repay(&va);
    assert_eq!(f.o().try_withdraw(&vb), Err(Ok(Error::NotSettled)));
    f.o().withdraw(&va);
    assert_eq!(f.usd(&f.lender), 900 * SCALE + DEBT);
    assert_eq!(f.usd(&f.other), 900 * SCALE);
    f.book().repay(&vb);
    f.o().withdraw(&vb);
    assert_eq!(f.usd(&f.other), 900 * SCALE + DEBT);
    assert_eq!(f.usd(&f.offers), 0);
}
#[test]
fn default_sale_pays_the_lender_in_full_when_bonds_cover_the_debt() {
    let f = F::new();
    let id = f.offer(&f.lender, LOAN, 5000);
    let v = f.vault(&f.offers, FACE);
    f.o().accept(&id, &v);
    let b = f.book();
    b.set_buyer(&f.buyer, &true);
    for price in [7_500_000, 5_625_000] {
        f.e.ledger().with_mut(|l| l.timestamp += 31);
        b.publish_price(&f.series, &price);
    }
    b.mark_default(&v);
    f.e.ledger().with_mut(|l| l.timestamp += 61);
    let l = b.get_loan(&v).loan;
    b.liquidate(&v, &f.buyer, &l.price.max(l.default_price));
    assert_eq!(f.o().withdraw(&v), DEBT);
    assert_eq!(f.usd(&f.offers), 0);
}
#[test]
fn a_loss_reaches_only_the_lender_of_that_loan() {
    let f = F::new();
    let (a, b) = (f.offer(&f.lender, LOAN, 5000), f.offer(&f.other, LOAN, 5000));
    let (va, vb) = (f.vault(&f.offers, FACE), f.vault(&f.offers, FACE));
    f.o().accept(&a, &va);
    f.o().accept(&b, &vb);
    // Force missing collateral. The deployed vault has no way to do this.
    token::Client::new(&f.e, &f.bond).transfer(&va, &f.other, &(100 * SCALE));
    let book = f.book();
    book.set_buyer(&f.buyer, &true);
    book.mark_default(&va);
    f.e.ledger().with_mut(|l| l.timestamp += 61);
    book.liquidate(&va, &f.buyer, &SCALE);
    let paid = 95 * SCALE;
    assert_eq!(book.get_loan(&va).loan.loss, DEBT - paid);
    book.repay(&vb);
    assert_eq!(f.o().withdraw(&va), paid);
    assert_eq!(f.o().withdraw(&vb), DEBT);
    assert_eq!(f.usd(&f.offers), 0);
}
#[test]
fn refused_accept_moves_nothing() {
    let f = F::new();
    let id = f.offer(&f.lender, LOAN, 5000);
    let empty = f.vault(&f.offers, 0);
    assert!(f.o().try_accept(&id, &empty).is_err());
    assert_eq!(f.usd(&f.offers), LOAN);
    assert_eq!(f.usd(&f.treasury), 0);
    assert_eq!(f.o().get_offer(&id).available, LOAN);
    assert_eq!(f.o().try_get_position(&empty).err(), Some(Ok(Error::Missing)));
}
#[test]
fn same_vault_cannot_be_funded_twice() {
    let f = F::new();
    let id = f.offer(&f.lender, 300 * SCALE, 5000);
    let v = f.vault(&f.offers, FACE);
    f.o().accept(&id, &v);
    assert!(f.o().try_accept(&id, &v).is_err());
    assert_eq!(f.o().get_offer(&id).available, 200 * SCALE);
}
#[test]
fn offer_limits_are_enforced() {
    let f = F::new();
    let v = f.vault(&f.offers, FACE);
    let strict = f.offer(&f.lender, LOAN, 4999);
    assert_eq!(f.o().try_accept(&strict, &v), Err(Ok(Error::Ltv)));
    let small = f.offer(&f.lender, LOAN - 1, 5000);
    assert_eq!(f.o().try_accept(&small, &v), Err(Ok(Error::Funds)));
    let foreign = f.vault(&f.other, FACE);
    let ok = f.offer(&f.lender, LOAN, 5000);
    assert_eq!(f.o().try_accept(&ok, &foreign), Err(Ok(Error::Invalid)));
    f.e.ledger().with_mut(|l| l.timestamp = 100_000);
    assert_eq!(f.o().try_accept(&ok, &v), Err(Ok(Error::Expired)));
}
#[test]
fn invalid_offers_are_rejected() {
    let f = F::new();
    for (amount, ltv, expires) in [(SCALE - 1, 5000, 2000), (SCALE, 0, 2000), (SCALE, 5001, 2000), (SCALE, 5000, 1000)] {
        assert_eq!(f.o().try_create_offer(&f.lender, &amount, &ltv, &expires), Err(Ok(Error::Invalid)));
    }
}
#[test]
fn cancel_returns_only_unused_money_once() {
    let f = F::new();
    let id = f.offer(&f.lender, 300 * SCALE, 5000);
    f.o().accept(&id, &f.vault(&f.offers, FACE));
    assert_eq!(f.o().cancel_offer(&id), 200 * SCALE);
    assert_eq!(f.usd(&f.lender), 900 * SCALE);
    assert_eq!(f.o().try_cancel_offer(&id), Err(Ok(Error::Funds)));
}
#[test]
fn only_the_lender_cancels_and_only_the_company_accepts() {
    let f = F::new();
    let id = f.offer(&f.lender, LOAN, 5000);
    let v = f.vault(&f.offers, FACE);
    let stranger = Address::generate(&f.e);
    let sign = |fn_name: &'static str, args: soroban_sdk::Vec<soroban_sdk::Val>| {
        f.e.mock_auths(&[MockAuth { address: &stranger, invoke: &MockAuthInvoke {
            contract: &f.offers, fn_name, args, sub_invokes: &[] } }]);
    };
    sign("cancel_offer", (id,).into_val(&f.e));
    assert!(f.o().try_cancel_offer(&id).is_err());
    sign("accept", (id, v.clone()).into_val(&f.e));
    assert!(f.o().try_accept(&id, &v).is_err());
    assert_eq!(f.usd(&f.offers), LOAN);
}
#[test]
fn accept_needs_company_and_operator_signatures() {
    let f = F::new();
    let id = f.offer(&f.lender, LOAN, 5000);
    let v = f.vault(&f.offers, FACE);
    f.o().accept(&id, &v);
    let signers: std::vec::Vec<Address> = f.e.auths().into_iter().map(|(who, _)| who).collect();
    assert_eq!(signers, std::vec![f.company.clone(), f.o().get_config().operator]);
}
#[test]
fn write_off_withdraw_bonds_isolates_two_loans_and_blocks_double_withdraw() {
    let f = F::new();
    let rules = rendaval_bond_rules::BondRulesClient::new(&f.e, &f.book().get_config().rules);
    rules.set_authorized(&f.bond, &f.offers, &true);
    let (a, b) = (f.offer(&f.lender, LOAN, 5000), f.offer(&f.other, LOAN, 5000));
    let (va, vb) = (f.vault(&f.offers, FACE), f.vault(&f.offers, FACE));
    f.o().accept(&a, &va);
    f.o().accept(&b, &vb);
    let book = f.book();
    for price in [7_500_000, 5_625_000] {
        f.e.ledger().with_mut(|l| l.timestamp += 31);
        book.publish_price(&f.series, &price);
    }
    book.mark_default(&va);
    book.mark_default(&vb);
    f.e.ledger().with_mut(|l| l.timestamp += 180 * 86400 + 1);
    book.write_off(&va);
    book.write_off(&vb);
    assert_eq!(f.bonds(&f.offers), 2 * FACE);
    assert_eq!(f.o().try_withdraw(&va), Err(Ok(Error::NotSettled)));
    assert_eq!(f.o().withdraw_bonds(&va), FACE);
    assert_eq!(f.bonds(&f.lender), FACE);
    assert_eq!(f.bonds(&f.other), 0);
    assert_eq!(f.bonds(&f.offers), FACE);
    assert_eq!(f.o().try_withdraw_bonds(&va), Err(Ok(Error::Withdrawn)));
    assert_eq!(f.o().withdraw_bonds(&vb), FACE);
    assert_eq!(f.bonds(&f.other), FACE);
    assert_eq!(f.bonds(&f.offers), 0);
    assert_eq!(f.o().try_withdraw_bonds(&vb), Err(Ok(Error::Withdrawn)));
}
#[test]
fn write_off_withdraw_bonds_uses_delivery_fallback_and_retries_authorization() {
    let f = F::new();
    let rules = rendaval_bond_rules::BondRulesClient::new(&f.e, &f.book().get_config().rules);
    let id = f.offer(&f.lender, LOAN, 5000);
    let v = f.vault(&f.offers, FACE);
    f.o().accept(&id, &v);
    let book = f.book();
    for price in [7_500_000, 5_625_000] {
        f.e.ledger().with_mut(|l| l.timestamp += 31);
        book.publish_price(&f.series, &price);
    }
    book.mark_default(&v);
    f.e.ledger().with_mut(|l| l.timestamp += 180 * 86400 + 1);
    book.write_off(&v);
    let delivery = book.get_vault(&v).delivery;
    assert_eq!(f.bonds(&delivery), FACE);
    assert_eq!(f.bonds(&f.offers), 0);
    assert_eq!(f.o().try_withdraw_bonds(&v), Err(Ok(Error::Transfer)));
    assert!(!f.o().get_position(&v).withdrawn);
    rules.set_authorized(&f.bond, &f.offers, &true);
    rules.set_authorized(&f.bond, &f.lender, &false);
    assert_eq!(f.o().try_withdraw_bonds(&v), Err(Ok(Error::Transfer)));
    assert!(!f.o().get_position(&v).withdrawn);
    rules.set_authorized(&f.bond, &f.lender, &true);
    assert_eq!(f.o().withdraw_bonds(&v), FACE);
    assert_eq!(f.bonds(&f.lender), FACE);
    assert_eq!(f.bonds(&delivery), 0);
    assert_eq!(f.bonds(&f.offers), 0);
    assert!(f.o().get_position(&v).withdrawn);
}
