extern crate std;
use super::*;
use soroban_sdk::{
    testutils::{storage::Persistent as _, Address as _, Ledger, MockAuth, MockAuthInvoke},
    IntoVal,
};
use std::string::ToString;
struct Fixture {
    e: Env,
    book: Address,
    rules: Address,
    issuer: Address,
    operator: Address,
    token: Address,
    classic_asset: Bytes,
    usdc: Address,
    lender: Address,
    borrower: Address,
    buyer: Address,
    id: Address,
    series: Symbol,
}
impl Fixture {
    fn new() -> Self {
        let e = Env::default();
        e.mock_all_auths();
        e.ledger().with_mut(|l| {
            l.timestamp = 1000;
            l.max_entry_ttl = TTL + 100;
        });
        let issuer = Address::generate(&e);
        let asset = e.register_stellar_asset_contract_v2(issuer.clone());
        asset
            .issuer()
            .set_flag(soroban_sdk::testutils::IssuerFlags::RevocableFlag);
        asset
            .issuer()
            .set_flag(soroban_sdk::testutils::IssuerFlags::RequiredFlag);
        asset.issuer().set_flag(soroban_sdk::testutils::IssuerFlags::ImmutableFlag);
        let token = asset.address();
        use soroban_sdk::xdr::{WriteXdr, Limits};
        let issuer_address: soroban_sdk::xdr::ScAddress = (&asset.issuer().address()).try_into().unwrap();
        let soroban_sdk::xdr::ScAddress::Account(issuer_account) = issuer_address else { panic!() };
        let classic = soroban_sdk::xdr::Asset::CreditAlphanum4(soroban_sdk::xdr::AlphaNum4 {
            asset_code: soroban_sdk::xdr::AssetCode4([b'a', b'a', b'a', 0]), issuer: issuer_account });
        let classic_asset = Bytes::from_slice(&e, &classic.to_xdr(Limits::none()).unwrap());
        let usd_asset = e.register_stellar_asset_contract_v2(issuer.clone());
        usd_asset
            .issuer()
            .set_flag(soroban_sdk::testutils::IssuerFlags::RevocableFlag);
        let usdc = usd_asset.address();
        let account = || {
            let other = e.register_stellar_asset_contract_v2(Address::generate(&e));
            let a = other.issuer().address();
            token::StellarAssetClient::new(&e, &usdc).trust(&a);
            token::StellarAssetClient::new(&e, &token).trust(&a);
            token::StellarAssetClient::new(&e, &token).set_authorized(&a, &true);
            a
        };
        let operator = Address::generate(&e);
        let book = Address::generate(&e);
        let rules = e.register(
            rendaval_bond_rules::BondRules,
            (issuer.clone(), book.clone(), operator.clone()),
        );
        e.register_at(
            &book,
            LoanBook,
            (
                operator.clone(),
                issuer.clone(),
                usdc.clone(),
                rules.clone(),
                7000u32,
                8500u32,
                2500u32,
                86400u64,
                500u32,
                30u32,
                30u64,
                60u64,
            ),
        );
        let f = Self {
            lender: account(),
            borrower: account(),
            buyer: account(),
            id: Address::generate(&e),
            series: Symbol::new(&e, "BOND_A"),
            e,
            book,
            rules,
            issuer,
            operator,
            token,
            classic_asset,
            usdc,
        };
        token::StellarAssetClient::new(&f.e, &f.usdc).mint(&f.lender, &(1000 * SCALE));
        token::StellarAssetClient::new(&f.e, &f.token).set_admin(&f.rules);
        f.c().register_series(&f.series, &f.classic_asset);
        f.c().publish_price(&f.series, &SCALE);
        f.c().list_series(&f.series);
        f.mint(&f.id, 200 * SCALE);
        f
    }
    fn c(&self) -> LoanBookClient<'_> {
        LoanBookClient::new(&self.e, &self.book)
    }
    fn open(&self) {
        self.c().open(
            &self.id,
            &self.series,
            &self.borrower,
            &self.lender,
            &(200 * SCALE),
            &(100 * SCALE),
        );
    }
    fn balance(&self, a: &Address) -> i128 {
        token::Client::new(&self.e, &self.usdc).balance(a)
    }
    fn prepare(&self, id: &Address, series: &Symbol) {
        if self.e.as_contract(&self.book, || self.e.storage().persistent().has(&Key::Vault(id.clone()))) { return; }
        let delivery = Address::generate(&self.e);
        let vc = rendaval_loan_vault::Config { book: self.book.clone(), bond: self.token.clone(), usdc: self.usdc.clone(),
            borrower: self.borrower.clone(), lender: self.lender.clone(), delivery: None,
            recipient: self.borrower.clone(), state: rendaval_loan_vault::State::Pending };
        self.e.register_at(&delivery, rendaval_loan_vault::LoanVault, (vc.clone(),));
        let mut main = vc; main.delivery = Some(delivery.clone());
        self.e.register_at(id, rendaval_loan_vault::LoanVault, (main,));
        token::StellarAssetClient::new(&self.e, &self.token).set_authorized(id, &true);
        token::StellarAssetClient::new(&self.e, &self.token).set_authorized(&delivery, &true);
        self.e.as_contract(&self.book, || self.e.storage().persistent().set(&Key::Vault(id.clone()),
            &VaultSpec { series: series.clone(), borrower: self.borrower.clone(), lender: self.lender.clone(),
            face: 200 * SCALE, principal: 100 * SCALE, delivery }));
        token::StellarAssetClient::new(&self.e, &self.usdc).mint(id, &net(100 * SCALE).unwrap());
    }
    fn terms(&self, id: &Address, series: &Symbol, face: i128, principal: i128) {
        self.prepare(id, series);
        self.e.as_contract(&self.book, || {
            let mut spec: VaultSpec = self.e.storage().persistent().get(&Key::Vault(id.clone())).unwrap();
            spec.series = series.clone(); spec.face = face; spec.principal = principal;
            spec.borrower = self.borrower.clone(); spec.lender = self.lender.clone();
            self.e.storage().persistent().set(&Key::Vault(id.clone()), &spec);
        });
        self.e.as_contract(id, || {
            let mut c: rendaval_loan_vault::Config = self.e.storage().instance().get(&0u32).unwrap();
            c.borrower = self.borrower.clone(); c.lender = self.lender.clone(); c.recipient = self.borrower.clone();
            self.e.storage().instance().set(&0u32, &c);
        });
        let delivery = self.c().get_vault(id).delivery;
        self.e.as_contract(&delivery, || {
            let mut c: rendaval_loan_vault::Config = self.e.storage().instance().get(&0u32).unwrap();
            c.borrower=self.borrower.clone(); c.lender=self.lender.clone(); c.recipient=self.borrower.clone();
            self.e.storage().instance().set(&0u32,&c);
        });
        let t = token::Client::new(&self.e, &self.usdc);
        t.burn(id, &t.balance(id));
        token::StellarAssetClient::new(&self.e, &self.usdc).mint(id, &net(principal).unwrap());
    }
    fn mint(&self, a: &Address, n: i128) {
        let t = if *a == self.borrower || *a == self.lender || *a == self.buyer {
            &self.usdc
        } else {
            &self.token
        };
        if *t == self.token { self.prepare(a, &self.series); }
        // A borrower tops up both interest and the explicit TW fee before repaying.
        let n = if *a == self.borrower && n == (100 * SCALE + 149) / 150 { n + 3 * SCALE / 10 } else { n };
        token::StellarAssetClient::new(&self.e, t).mint(a, &n);
    }
    fn publish(&self, id: &Address, price: i128) {
        let c = self.c();
        let mut old = c.get_price(id);
        while (price - old).abs() * 10000 > old * 2500 {
            old = if price < old {
                old - old / 4
            } else {
                old + old / 4
            };
            self.e.ledger().with_mut(|l| l.timestamp += 30);
            c.publish_price(&c.get_loan(id).loan.asset, &old);
        }
        if old != price {
            self.e.ledger().with_mut(|l| l.timestamp += 30);
        }
        c.publish_price(&c.get_loan(id).loan.asset, &price);
    }
    fn sale_price(&self) -> i128 {
        let l = self.c().get_loan(&self.id).loan;
        l.price.max(l.default_price)
    }
    fn default(&self, price: i128) {
        self.open();
        self.publish(&self.id, price);
        self.c().mark_default(&self.id);
        self.e.ledger().with_mut(|l| l.timestamp += 60);
    }
}
#[test]
fn disbursement_atomic_and_unique() {
    let f = Fixture::new();
    let c = f.c();
    f.open();
    assert_eq!(f.balance(&f.borrower), net(100 * SCALE).unwrap());
    assert_eq!(
        c.try_open(
            &f.id,
            &f.series,
            &f.borrower,
            &f.lender,
            &(200 * SCALE),
            &(100 * SCALE)
        ),
        Err(Ok(Error::Exists))
    );
    assert_eq!(f.balance(&f.borrower), net(100 * SCALE).unwrap());
    let other = Address::generate(&f.e);
    f.mint(&other, 4000 * SCALE); // mismatched immutable vault terms must not create a second debt
    assert!(c
        .try_open(
            &other,
            &f.series,
            &f.borrower,
            &f.lender,
            &(4000 * SCALE),
            &(2000 * SCALE)
        )
        .is_err());
    assert_eq!(c.try_get_loan(&other), Err(Ok(Error::Missing)));
    assert_eq!(f.balance(&f.borrower), net(100 * SCALE).unwrap());
}
#[test]
fn validates_amounts_and_cap() {
    let f = Fixture::new();
    let c = f.c();
    for (face, principal) in [
        (0, 1),
        (-1, 1),
        (200, 0),
        (200, -1),
        (200, 101),
        (i128::MAX, 1),
    ] {
        assert!(c
            .try_open(&f.id, &f.series, &f.borrower, &f.lender, &face, &principal)
            .is_err());
    }
    c.open(
        &f.id,
        &f.series,
        &f.borrower,
        &f.lender,
        &(200 * SCALE),
        &(100 * SCALE),
    );
    assert_eq!(c.get_loan(&f.id).loan.interest, (100 * SCALE + 149) / 150);
}
#[test]
fn thresholds_exact_and_recovery() {
    // principal 149 gives debt exactly 150; face 300, enabling exact rational boundaries.
    for (threshold, price) in [(7000u32, 5_000_000i128), (8500, 5_000_000)] {
        let f = Fixture::new();
        let c = f.c();
        // debt 150, value 150. Choose face to make debt/value equal requested threshold.
        f.mint(&f.id, 30000 * SCALE);
        f.mint(&f.lender, 30000 * SCALE);
        let principal = (if threshold == 7000 { 10500 } else { 12750 }) * SCALE * 150 / 151;
        f.terms(&f.id, &f.series, 30000 * SCALE, principal);
        // debt 10500 or 12750; collateral at price .5 is 15000.
        c.open(
            &f.id,
            &f.series,
            &f.borrower,
            &f.lender,
            &(30000 * SCALE),
            &principal,
        );
        f.publish(&f.id, price + 1000);
        if threshold == 7000 {
            assert_eq!(c.try_flag_margin(&f.id), Err(Ok(Error::Healthy)));
        } else {
            assert_eq!(c.try_mark_default(&f.id), Err(Ok(Error::Healthy)));
        }
        f.publish(&f.id, price);
        assert_eq!(c.get_loan(&f.id).health_bps, Some(threshold as i128));
        if threshold == 7000 {
            c.flag_margin(&f.id);
            c.flag_margin(&f.id);
            f.publish(&f.id, SCALE);
            assert_eq!(c.get_loan(&f.id).loan.status, Status::Active);
            f.publish(&f.id, price - 1000);
            c.flag_margin(&f.id);
        } else {
            c.mark_default(&f.id);
            c.mark_default(&f.id);
        }
    }
}
#[test]
fn healthy_and_overdue() {
    let f = Fixture::new();
    f.open();
    let c = f.c();
    assert_eq!(c.try_mark_default(&f.id), Err(Ok(Error::Healthy)));
    let due = c.get_loan(&f.id).loan.due;
    f.e.ledger().with_mut(|l| l.timestamp = due);
    assert_eq!(c.try_mark_default(&f.id), Err(Ok(Error::StalePrice)));
    f.e.ledger().with_mut(|l| l.timestamp = due + 31);
    c.mark_default(&f.id);
    assert_eq!(c.get_loan(&f.id).loan.status, Status::Defaulted);
}
#[test]
fn repayment_and_failure_rollback() {
    let f = Fixture::new();
    f.open();
    let c = f.c();
    assert!(c.try_repay(&f.id).is_err());
    assert_eq!(c.get_loan(&f.id).loan.status, Status::Active);
    f.mint(&f.borrower, c.get_loan(&f.id).loan.interest);
    c.repay(&f.id);
    let b = f.balance(&f.lender);
    c.repay(&f.id);
    assert_eq!(f.balance(&f.lender), b);
    assert_eq!(f.balance(&f.borrower), 0);
    assert_eq!(c.try_mark_default(&f.id), Err(Ok(Error::State)));
    // Series remains an independent feed after a holder repays.
    c.publish_price(&f.series, &SCALE);
    assert_eq!(
        c.try_liquidate(&f.id, &f.buyer, &f.sale_price()),
        Err(Ok(Error::State))
    );
}
#[test]
fn liquidation_surplus_shortfall_and_atomicity() {
    for price in [5_500_000, 4_000_000] {
        let f = Fixture::new();
        f.default(price);
        if price == 4_000_000 { token::Client::new(&f.e, &f.token).burn(&f.id, &(100*SCALE)); }
        let c = f.c();
        assert_eq!(
            c.try_liquidate(&f.id, &f.buyer, &f.sale_price()),
            Err(Ok(Error::Buyer))
        );
        c.set_buyer(&f.buyer, &true);
        let mut v = c.get_loan(&f.id);
        v.value = v.loan.face.min(v.loan.collateral.balance) * f.sale_price() / SCALE * 9500 / 10000;
        f.mint(&f.buyer, v.debt.min(v.value));
        if v.value > v.debt {
            assert!(c
                .try_liquidate(&f.id, &f.buyer, &f.sale_price())
                .is_err());
            assert_eq!(f.balance(&f.lender), 1000 * SCALE);
            assert_eq!(c.get_loan(&f.id).loan.status, Status::Defaulted);
            f.mint(&f.buyer, v.value - v.debt);
        }
        c.liquidate(&f.id, &f.buyer, &f.sale_price());
        let l = c.get_loan(&f.id).loan;
        assert_eq!(l.loss, (v.debt - v.value).max(0));
        assert_eq!(l.surplus, (v.value - v.debt).max(0));
        assert_eq!(f.balance(&f.borrower), net(100 * SCALE).unwrap() + l.surplus);
        assert_eq!(f.balance(&f.lender), 1000 * SCALE + v.debt.min(v.value));
        assert_eq!(c.try_repay(&f.id), Err(Ok(Error::State)));
        assert_eq!(
            c.try_liquidate(&f.id, &f.buyer, &f.sale_price()),
            Err(Ok(Error::State))
        );
    }
}
#[test]
fn authorization_and_isolated_prices() {
    let f = Fixture::new();
    f.open();
    let c = f.c();
    let second = Address::generate(&f.e);
    f.mint(&second, 200 * SCALE);
    let series2 = Symbol::new(&f.e, "BOND_B");
    c.register_series(&series2, &f.classic_asset);

    c.publish_price(&series2, &SCALE);
    f.terms(&second, &series2, 200 * SCALE, 100 * SCALE);
    c.open(
        &second,
        &series2,
        &f.borrower,
        &f.lender,
        &(200 * SCALE),
        &(100 * SCALE),
    );
    f.e.mock_auths(&[]);
    assert!(c.try_publish_price(&f.series, &6_500_000).is_err());
    assert!(c.try_set_buyer(&f.buyer, &true).is_err());
    assert!(c.try_repay(&f.id).is_err());
    assert!(c
        .try_open(
            &Address::generate(&f.e),
            &f.series,
            &f.borrower,
            &f.lender,
            &(200 * SCALE),
            &(100 * SCALE)
        )
        .is_err());
    f.e.ledger().with_mut(|l| l.timestamp += 30);
    c.mock_auths(&[MockAuth {
        address: &f.issuer,
        invoke: &MockAuthInvoke {
            contract: &f.book,
            fn_name: "publish_price",
            args: (f.series.clone(), 8_000_000i128).into_val(&f.e),
            sub_invokes: &[],
        },
    }])
    .publish_price(&f.series, &8_000_000);
    assert_eq!(c.get_price(&second), SCALE);
    f.e.mock_all_auths();
    assert_eq!(
        c.try_liquidate(&f.id, &f.buyer, &f.sale_price()),
        Err(Ok(Error::State))
    );
    f.publish(&f.id, 5_500_000);
    c.mark_default(&f.id);
    c.set_buyer(&f.buyer, &true);
    f.e.mock_auths(&[]);
    assert!(c
        .try_liquidate(&f.id, &f.buyer, &f.sale_price())
        .is_err());
}
#[test]
fn ttl_and_buyer_revocation() {
    let f = Fixture::new();
    f.open();
    let c = f.c();
    c.set_buyer(&f.buyer, &true);
    c.set_buyer(&f.buyer, &false);
    assert!(!c.is_buyer(&f.buyer));
    f.e.as_contract(&f.book, || {
        assert!(f.e.storage().persistent().get_ttl(&Key::Loan(f.id.clone())) >= 60 * 17280)
    });
    for p in [0, -1, SCALE + 1] {
        assert_eq!(c.try_publish_price(&f.series, &p), Err(Ok(Error::Invalid)));
    }
}

#[test]
fn terminal_default_and_quote_protection() {
    let f = Fixture::new();
    f.default(5_500_000);
    let c = f.c();
    c.set_buyer(&f.buyer, &true);
    assert!(c.try_repay(&f.id).is_err()); // insufficient interest, still curable
    assert_eq!(c.try_flag_margin(&f.id), Err(Ok(Error::State)));
    assert_eq!(
        c.try_liquidate(&f.id, &f.buyer, &5_400_000),
        Err(Ok(Error::PriceChanged))
    );
    f.publish(&f.id, SCALE);
    assert_eq!(c.get_loan(&f.id).loan.status, Status::Defaulted);
    c.set_buyer(&f.buyer, &false);
    assert_eq!(
        c.try_liquidate(&f.id, &f.buyer, &SCALE),
        Err(Ok(Error::Buyer))
    );
}

#[test]
fn lender_can_be_buyer_and_margin_can_be_repaid() {
    let f = Fixture::new();
    f.default(5_500_000);
    let c = f.c();
    c.set_buyer(&f.lender, &true);
    let before = f.balance(&f.lender);
    c.liquidate(&f.id, &f.lender, &f.sale_price());
    let l = c.get_loan(&f.id).loan;
    assert_eq!(f.balance(&f.lender), before - l.surplus);
    let g = Fixture::new();
    g.open();
    let c = g.c();
    g.publish(&g.id, 6_500_000);
    c.flag_margin(&g.id);
    g.mint(&g.borrower, c.get_loan(&g.id).loan.interest);
    c.repay(&g.id);
    assert_eq!(c.get_loan(&g.id).loan.status, Status::Repaid);
}

#[test]
fn events_and_retries() {
    use soroban_sdk::testutils::Events;
    let f = Fixture::new();
    f.open();
    let c = f.c();
    f.publish(&f.id, 6_500_000);
    assert_eq!(f.e.events().all().events().len(), 1);
    c.flag_margin(&f.id);
    assert_eq!(f.e.events().all().events().len(), 1);
    c.flag_margin(&f.id);
    assert_eq!(f.e.events().all().events().len(), 0);
    f.publish(&f.id, SCALE);
    assert_eq!(f.e.events().all().events().len(), 1);
    f.publish(&f.id, SCALE);
    assert_eq!(f.e.events().all().events().len(), 0);
}

#[test]
fn operator_required_even_with_lender_signature() {
    let mut f = Fixture::new();
    f.lender = Address::generate(&f.e);
    f.mint(&f.lender, 1000 * SCALE);
    f.terms(&f.id, &f.series, 200 * SCALE, 100 * SCALE);
    let c = f.c();
    f.e.mock_auths(&[]);
    assert!(c
        .mock_auths(&[MockAuth {
            address: &f.lender,
            invoke: &MockAuthInvoke {
                contract: &f.book,
                fn_name: "open",
                args: (
                    f.id.clone(),
                    f.series.clone(),
                    f.borrower.clone(),
                    f.lender.clone(),
                    200i128,
                    100i128
                )
                    .into_val(&f.e),
                sub_invokes: &[],
            },
        }])
        .try_open(
            &f.id,
            &f.series,
            &f.borrower,
            &f.lender,
            &(200 * SCALE),
            &(100 * SCALE)
        )
        .is_err());
    assert_eq!(c.try_get_loan(&f.id), Err(Ok(Error::Missing)));
    assert_eq!(f.balance(&f.borrower), 0);
    f.e.mock_all_auths();
    f.open();
    assert_eq!(c.get_config().operator, f.operator);
}
#[test]
fn step_boundaries_and_demo_path() {
    let f = Fixture::new();
    f.open();
    let c = f.c();
    assert_eq!(
        c.try_publish_price(&f.series, &7_499_999),
        Err(Ok(Error::PriceStep))
    );
    f.e.ledger().with_mut(|l| l.timestamp += 30);
    c.publish_price(&f.series, &7_500_000);
    assert_eq!(
        c.try_publish_price(&f.series, &9_375_001),
        Err(Ok(Error::PriceStep))
    );
    f.e.ledger().with_mut(|l| l.timestamp += 30);
    c.publish_price(&f.series, &9_375_000);
    f.e.ledger().with_mut(|l| l.timestamp += 30);
    c.publish_price(&f.series, &SCALE);
    for p in [8_000_000, 6_500_000, 5_000_000] {
        f.e.ledger().with_mut(|l| l.timestamp += 30);
        c.publish_price(&f.series, &p);
    }
    assert_eq!(
        c.try_publish_price(&f.series, &SCALE),
        Err(Ok(Error::PriceStep))
    );
    f.publish(&f.id, SCALE);
}
#[test]
fn freshness_refresh_and_overdue_liquidation() {
    let f = Fixture::new();
    f.open();
    let c = f.c();
    f.publish(&f.id, 5_500_000);
    f.e.ledger().with_mut(|l| l.timestamp += 86401);
    assert_eq!(c.try_mark_default(&f.id), Err(Ok(Error::StalePrice)));
    assert_eq!(c.try_flag_margin(&f.id), Err(Ok(Error::StalePrice)));
    c.publish_price(&f.series, &5_500_000);
    assert_eq!(c.get_loan(&f.id).loan.price_time, f.e.ledger().timestamp());
    f.e.ledger().with_mut(|l| l.timestamp += 86400);
    c.mark_default(&f.id); // age equal to max is accepted
    c.set_buyer(&f.buyer, &true);
    f.mint(&f.buyer, 200 * SCALE);
    f.e.ledger().with_mut(|l| l.timestamp += 60);
    assert_eq!(
        c.try_liquidate(&f.id, &f.buyer, &f.sale_price()),
        Err(Ok(Error::StalePrice))
    );
    c.publish_price(&f.series, &5_500_000);
    f.e.ledger().with_mut(|l| l.timestamp += 86400);
    c.liquidate(&f.id, &f.buyer, &f.sale_price());
    let g = Fixture::new();
    g.open();
    let c = g.c();
    g.e.ledger().with_mut(|l| l.timestamp += TERM + 31);
    c.mark_default(&g.id);
    c.set_buyer(&g.buyer, &true);
    g.e.ledger().with_mut(|l| l.timestamp += 60);
    assert_eq!(
        c.try_liquidate(&g.id, &g.buyer, &SCALE),
        Err(Ok(Error::StalePrice))
    );
}
#[test]
fn cure_is_full_atomic_and_retry_safe() {
    let f = Fixture::new();
    f.default(5_500_000);
    let c = f.c();
    assert!(c.try_repay(&f.id).is_err());
    assert_eq!(c.get_loan(&f.id).loan.status, Status::Defaulted);
    f.mint(&f.borrower, c.get_loan(&f.id).loan.interest);
    c.repay(&f.id);
    let balance = f.balance(&f.lender);
    c.repay(&f.id);
    assert_eq!(f.balance(&f.lender), balance);
    assert_eq!(c.get_loan(&f.id).loan.status, Status::Repaid);
    assert_eq!(
        c.try_liquidate(&f.id, &f.buyer, &f.sale_price()),
        Err(Ok(Error::State))
    );
}
#[test]
fn sep40_reads_and_retention() {
    let f = Fixture::new();
    f.open();
    let c = f.c();
    let asset = Asset::Other(c.get_loan(&f.id).loan.asset);
    assert_eq!(c.base(), Asset::Other(Symbol::new(&f.e, "USD")));
    assert_eq!(c.decimals(), 7);
    assert_eq!(c.resolution(), 30);
    assert_eq!(c.assets(), soroban_sdk::vec![&f.e, asset.clone()]);
    let p = PriceData {
        price: SCALE,
        timestamp: 1000,
    };
    assert_eq!(c.lastprice(&asset), Some(p.clone()));
    assert_eq!(c.price(&asset, &1000), Some(p.clone()));
    assert_eq!(c.prices(&asset, &1), Some(soroban_sdk::vec![&f.e, p]));
    assert_eq!(c.prices(&asset, &0), None);
    assert_eq!(c.prices(&asset, &2).unwrap().len(), 1);
    assert_eq!(c.price(&asset, &999), None);
    assert_eq!(c.lastprice(&Asset::Stellar(f.id.clone())), None);
    assert_eq!(
        c.lastprice(&Asset::Other(Symbol::new(&f.e, "unknown"))),
        None
    );
    f.e.ledger().with_mut(|l| l.timestamp += 1);
    c.publish_price(&f.series, &SCALE);
    assert_eq!(c.price(&asset, &1000), None);
    assert_eq!(c.lastprice(&asset).unwrap().timestamp, 1001);
}

#[test]
fn constructor_guard_boundaries() {
    for (step, age, discount, valid) in [
        (0u32, 1u64, 0u32, false),
        (10001, 1, 0, false),
        (1, 0, 0, false),
        (1, 1, 10000, false),
        (1, 1, 0, true),
        (10000, 1, 9999, false),
        (2500, 1, 9999, true),
        (2501, 1, 0, false),
    ] {
        let f = Fixture::new();
        let e = f.e.clone();
        e.as_contract(&f.book, || {
            let result = LoanBook::__constructor(
                e.clone(),
                Address::generate(&e),
                Address::generate(&e),
                Address::generate(&e),
                f.rules.clone(),
                7000,
                8500,
                step,
                age,
                discount,
                30,
                30,
                60,
            );
            assert_eq!(result.is_ok(), valid);
        });
    }
}

#[test]
#[ignore = "stress test: opens 10,000 loans and takes many minutes; run with -- --ignored"]
fn opening_cost_is_independent_of_ten_thousand_existing_loans() {
    let mut f = Fixture::new();
    f.mint(&f.lender, 2_000_000 * SCALE);
    f.e.set_config(soroban_sdk::testutils::EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let mut baseline = None;
    for n in 0u32..=10_000 {
        // A real transaction has a fresh host and loads only its footprint.
        // Reusing one SDK host meters its ever-growing cached test state too.
        if n == 10 || n % 100 == 0 {
            let mut e = Env::from_snapshot(f.e.to_snapshot());
            e.set_config(soroban_sdk::testutils::EnvTestConfig {
                capture_snapshot_at_drop: false,
            });
            let mut seed = [0u8; 32];
            seed[..4].copy_from_slice(&(n + 1).to_be_bytes());
            e.host().set_base_prng_seed(seed).unwrap();
            e.mock_all_auths();
            let rebind = |a: &Address| Address::from_str(&e, &a.to_string().to_string());
            f.book = rebind(&f.book);
            f.rules = rebind(&f.rules);
            e.register_at(
                &f.rules,
                rendaval_bond_rules::BondRules,
                (rebind(&f.issuer), f.book.clone(), rebind(&f.operator)),
            );
            f.operator = rebind(&f.operator);
            f.issuer = rebind(&f.issuer);
            f.classic_asset = Bytes::from_slice(&e, &f.classic_asset.iter().collect::<std::vec::Vec<_>>());
            f.token = rebind(&f.token);
            f.usdc = rebind(&f.usdc);
            f.borrower = rebind(&f.borrower);
            f.lender = rebind(&f.lender);
            f.buyer = rebind(&f.buyer);
            f.id = rebind(&f.id);
            f.series = Symbol::new(&e, "BOND_A");
            e.register_at(
                &f.book,
                LoanBook,
                (
                    f.operator.clone(),
                    f.issuer.clone(),
                    f.usdc.clone(),
                    f.rules.clone(),
                    7000u32,
                    8500u32,
                    2500u32,
                    86400u64,
                    500u32,
                    30u32,
                    30u64,
                    60u64,
                ),
            );
            f.e = e;
        }
        let id = Address::generate(&f.e);
        f.mint(&id, 200 * SCALE);
        f.c().open(
            &id,
            &f.series,
            &f.borrower,
            &f.lender,
            &(200 * SCALE),
            &(100 * SCALE),
        );
        let r = f.e.cost_estimate().resources();
        if n == 10 {
            baseline = Some(r.clone());
        }
        if n == 100 || n == 1000 || n == 10_000 {
            let b = baseline.as_ref().unwrap();
            // Includes token transfer, entry writes, events and TTL rent; native SDK
            // metering excludes Wasm VM overhead, tested separately on testnet.
            assert_eq!(r.write_entries, b.write_entries);
            assert_eq!(r.write_bytes, b.write_bytes);
            assert_eq!(r.memory_read_entries, b.memory_read_entries);
            assert_eq!(r.disk_read_entries, b.disk_read_entries);
            assert_eq!(
                r.persistent_rent_ledger_bytes,
                b.persistent_rent_ledger_bytes
            );
            assert_eq!(r.contract_events_size_bytes, b.contract_events_size_bytes);
            // Multiple native contract dispatches have small address-dependent host costs.
            // Footprint, bytes and rent stay exact; CPU/memory must stay within 1%.
            assert!(r.instructions.abs_diff(b.instructions) <= (b.instructions / 100) as u64);
            assert!(r.mem_bytes.abs_diff(b.mem_bytes) <= (b.mem_bytes / 100) as u64);
            std::println!("existing={n}: {r:?}");
        }
    }
    assert_eq!(f.c().assets().len(), 1);
    // Inspect the backing ledger too: persistent().all() only sees the host cache.
    let snapshot = f.e.to_ledger_snapshot();
    let contract: soroban_sdk::xdr::ScAddress = (&f.book).try_into().unwrap();
    let entries = snapshot
        .ledger_entries
        .iter()
        .filter(|(key, _)| {
            matches!(key.as_ref(), soroban_sdk::xdr::LedgerKey::ContractData(d)
            if d.contract == contract
            && d.durability == soroban_sdk::xdr::ContractDataDurability::Persistent
            && d.key != soroban_sdk::xdr::ScVal::LedgerKeyContractInstance)
        })
        .count();
    // Loan x 10,001 + Series + Assets, including those not touched by the last call.
    assert_eq!(entries, 20_005);
    assert_eq!(f.balance(&f.borrower), 10_001 * net(100 * SCALE).unwrap());
}

#[test]
fn series_capacity_and_shared_price() {
    let f = Fixture::new();
    let c = f.c();
    f.open();
    let second = Address::generate(&f.e);
    f.mint(&second, 200 * SCALE);
    c.open(
        &second,
        &f.series,
        &f.borrower,
        &f.lender,
        &(200 * SCALE),
        &(100 * SCALE),
    );
    f.e.ledger().with_mut(|l| l.timestamp += 30);
    c.publish_price(&f.series, &8_000_000);
    assert_eq!(c.get_price(&f.id), 8_000_000);
    assert_eq!(c.get_price(&second), 8_000_000);
    assert_eq!(
        c.try_register_series(&f.series, &f.classic_asset),
        Err(Ok(Error::Exists))
    );
    for n in 1..MAX_LISTED_SERIES {
        let name = Symbol::new(&f.e, &std::format!("SERIES_{n:025}"));
        c.register_series(&name, &f.classic_asset);

        c.publish_price(&name, &SCALE);
        c.list_series(&name);
    }
    assert_eq!(c.assets().len(), MAX_LISTED_SERIES);
    use soroban_sdk::xdr::ToXdr;
    assert!(c.assets().to_xdr(&f.e).len() < 5000);
    c.register_series(&Symbol::new(&f.e, "FULL"), &f.classic_asset);

    c.publish_price(&Symbol::new(&f.e, "FULL"), &SCALE);
    assert_eq!(
        c.try_list_series(&Symbol::new(&f.e, "FULL")),
        Err(Ok(Error::Capacity))
    );
    // Full catalogue does not prevent more loans in an existing series.
    let extra = Address::generate(&f.e);
    f.mint(&extra, 2000 * SCALE);
    f.terms(&extra, &f.series, 2000 * SCALE, 800 * SCALE);
    c.open(
        &extra,
        &f.series,
        &f.borrower,
        &f.lender,
        &(2000 * SCALE),
        &(800 * SCALE),
    );
    assert!(c
        .try_open(
            &Address::generate(&f.e),
            &f.series,
            &f.borrower,
            &f.lender,
            &(200 * SCALE),
            &(81 * SCALE)
        )
        .is_err());
    let stale_id = Address::generate(&f.e);
    f.mint(&stale_id, 2000 * SCALE);
    f.terms(&stale_id, &f.series, 2000 * SCALE, 800 * SCALE);
    f.e.ledger().with_mut(|l| l.timestamp += 86401);
    assert_eq!(
        c.try_open(
            &stale_id,
            &f.series,
            &f.borrower,
            &f.lender,
            &(2000 * SCALE),
            &(800 * SCALE)
        ),
        Err(Ok(Error::StalePrice))
    );
}

#[test]
fn closed_loans_keep_snapshot_and_do_not_renew_rent() {
    let f = Fixture::new();
    f.open();
    let c = f.c();
    f.mint(&f.borrower, c.get_loan(&f.id).loan.interest);
    c.repay(&f.id);
    let initial = c.get_loan(&f.id);
    let elapsed = TTL / 2 + 10;
    f.e.ledger().with_mut(|l| l.sequence_number += elapsed);
    let before = f.e.as_contract(&f.book, || {
        f.e.storage().persistent().get_ttl(&Key::Loan(f.id.clone()))
    });
    f.e.ledger().with_mut(|l| l.timestamp += 30);
    c.publish_price(&f.series, &8_000_000);
    assert_eq!(c.get_loan(&f.id), initial);
    c.repay(&f.id);
    let after = f.e.as_contract(&f.book, || {
        f.e.storage().persistent().get_ttl(&Key::Loan(f.id.clone()))
    });
    assert_eq!(before, after);
    assert!(after < TTL / 2);
    assert_eq!(
        c.try_open(
            &f.id,
            &f.series,
            &f.borrower,
            &f.lender,
            &(2000 * SCALE),
            &(800 * SCALE)
        ),
        Err(Ok(Error::Exists))
    );
    c.set_buyer(&f.buyer, &true);
    c.set_buyer(&f.buyer, &false);
    f.e.as_contract(&f.book, || {
        assert!(!f.e.storage().persistent().has(&Key::Buyer(f.buyer.clone())))
    });
}

#[test]
fn opening_requires_real_authorized_collateral() {
    let f = Fixture::new();
    let c = f.c();
    let id = Address::generate(&f.e);
    assert_eq!(
        c.try_open(
            &id,
            &f.series,
            &f.borrower,
            &f.lender,
            &(200 * SCALE),
            &(100 * SCALE)
        ),
        Err(Ok(Error::Collateral))
    );
    f.mint(&id, 199 * SCALE);
    assert_eq!(
        c.try_open(
            &id,
            &f.series,
            &f.borrower,
            &f.lender,
            &(200 * SCALE),
            &(100 * SCALE)
        ),
        Err(Ok(Error::Collateral))
    );
    f.mint(&id, SCALE);
    let sac = token::StellarAssetClient::new(&f.e, &f.token);
    sac.set_authorized(&id, &false);
    assert_eq!(
        c.try_open(
            &id,
            &f.series,
            &f.borrower,
            &f.lender,
            &(200 * SCALE),
            &(100 * SCALE)
        ),
        Err(Ok(Error::Collateral))
    );
    assert_eq!(f.balance(&f.borrower), 0);
    assert_eq!(c.try_get_loan(&id), Err(Ok(Error::Missing)));
    sac.set_authorized(&id, &true);
    c.open(
        &id,
        &f.series,
        &f.borrower,
        &f.lender,
        &(200 * SCALE),
        &(100 * SCALE),
    );
}

#[test]
fn shortfall_changes_health_and_defaults_without_price_or_auth() {
    let f = Fixture::new();
    f.open();
    let c = f.c();
    token::Client::new(&f.e, &f.token).burn(&f.id, &(10 * SCALE));
    let v = c.get_loan(&f.id);
    assert_eq!(v.value, 190 * SCALE);
    assert_eq!(v.shortfall, Some(10 * SCALE));
    assert_eq!(v.health_bps, Some(v.debt * 10000 / v.value));
    assert!(v.health_bps.unwrap() < 7000); // default is not caused by the price ratio
    f.e.ledger().with_mut(|l| l.timestamp += 86401);
    f.e.mock_auths(&[]);
    c.mark_default(&f.id);
    assert_eq!(c.get_loan(&f.id).loan.status, Status::Defaulted);
    c.mark_default(&f.id);
    f.e.mock_all_auths();
    f.mint(&f.borrower, v.loan.interest);
    c.repay(&f.id);
    let closed = c.get_loan(&f.id);
    assert_eq!(closed.loan.status, Status::Repaid);
    assert_eq!(closed.shortfall, Some(10 * SCALE));
    assert_eq!(closed.loan.surplus, 0); // no compensation or bond-return obligation
    token::Client::new(&f.e, &f.token).burn(&f.borrower, &(190 * SCALE));
    assert_eq!(c.get_loan(&f.id), closed); // closing snapshot, no further token reads
}

#[test]
fn frozen_collateral_defaults_but_cannot_be_sold_until_authorized() {
    let f = Fixture::new();
    f.open();
    let c = f.c();
    let sac = token::StellarAssetClient::new(&f.e, &f.token);
    sac.set_authorized(&f.id, &false);
    f.e.ledger().with_mut(|l| l.timestamp += 86401);
    f.e.mock_auths(&[]);
    c.mark_default(&f.id);
    let v = c.get_loan(&f.id);
    assert!(!v.loan.collateral.authorized);
    assert_eq!(v.shortfall, Some(0));
    f.e.mock_all_auths();
    c.set_buyer(&f.buyer, &true);
    c.publish_price(&f.series, &SCALE);
    f.e.ledger().with_mut(|l| l.timestamp += 60);
    assert_eq!(
        c.try_liquidate(&f.id, &f.buyer, &SCALE),
        Err(Ok(Error::Collateral))
    );
    f.e.ledger().with_mut(|l| l.timestamp += 60);
    sac.set_authorized(&f.id, &true);
    assert_eq!(c.get_loan(&f.id).loan.status, Status::Defaulted);
    // Buyer pays only remaining bonds; excess above face never increases payment.
    token::Client::new(&f.e, &f.token).burn(&f.id, &(150 * SCALE));
    f.mint(&f.buyer, 100 * SCALE);
    c.liquidate(&f.id, &f.buyer, &SCALE);
    let v = c.get_loan(&f.id);
    assert_eq!(v.loan.proceeds, 475_000_000);
    assert_eq!(v.loan.loss, v.debt - 475_000_000);
    assert_eq!(v.shortfall, Some(150 * SCALE));
}

#[contract]
struct BrokenToken;
#[contractimpl]
impl BrokenToken {
    pub fn __constructor(e: Env, admin: Address) {
        e.storage().instance().set(&1u32, &admin);
    }
    pub fn admin(e: Env) -> Address {
        e.storage().instance().get(&1u32).unwrap()
    }
    pub fn balance(e: Env, _id: Address) -> i128 {
        match e.storage().instance().get::<_, u32>(&0u32).unwrap_or(0) {
            0 => 200 * SCALE,
            1 => -1,
            _ => soroban_sdk::panic_with_error!(&e, Error::Invalid),
        }
    }
    pub fn authorized(_e: Env, _id: Address) -> bool {
        true
    }
    pub fn break_token(e: Env, mode: u32) {
        e.storage().instance().set(&0u32, &mode);
    }
}

#[test]
fn series_registration_cost_is_constant_and_unlisted_quotes_work() {
    let mut f = Fixture::new();
    let mut baseline = None;
    for n in 0u32..=1024 {
        if n % 64 == 0 {
            let mut e = Env::from_snapshot(f.e.to_snapshot());
            let mut seed = [0u8; 32];
            seed[..4].copy_from_slice(&(n + 1).to_be_bytes());
            e.host().set_base_prng_seed(seed).unwrap();
            e.set_config(soroban_sdk::testutils::EnvTestConfig {
                capture_snapshot_at_drop: false,
            });
            e.mock_all_auths();
            let rebind = |a: &Address| Address::from_str(&e, &a.to_string().to_string());
            f.book = rebind(&f.book);
            f.rules = rebind(&f.rules);
            e.register_at(
                &f.rules,
                rendaval_bond_rules::BondRules,
                (rebind(&f.issuer), f.book.clone(), rebind(&f.operator)),
            );
            f.issuer = rebind(&f.issuer);
            f.operator = rebind(&f.operator);
            f.classic_asset = Bytes::from_slice(&e, &f.classic_asset.iter().collect::<std::vec::Vec<_>>());
            f.token = rebind(&f.token);
            f.usdc = rebind(&f.usdc);
            e.register_at(
                &f.book,
                LoanBook,
                (
                    f.operator.clone(),
                    f.issuer.clone(),
                    f.usdc.clone(),
                    f.rules.clone(),
                    7000u32,
                    8500u32,
                    2500u32,
                    86400u64,
                    500u32,
                    30u32,
                    30u64,
                    60u64,
                ),
            );
            f.e = e;
        }
        let name = Symbol::new(&f.e, &std::format!("DEMO_{n:027}"));
        f.c().register_series(&name, &f.classic_asset);

        let r = f.e.cost_estimate().resources();
        if n == 64 {
            baseline = Some(r.clone());
        }
        if n == 128 || n == 1024 {
            let b = baseline.as_ref().unwrap();
            assert_eq!(r.instructions, b.instructions);
            assert_eq!(r.mem_bytes, b.mem_bytes);
            assert_eq!(r.write_entries, b.write_entries);
            assert_eq!(r.write_bytes, b.write_bytes);
            assert_eq!(r.memory_read_entries, b.memory_read_entries);
            assert_eq!(r.disk_read_entries, b.disk_read_entries);
            assert_eq!(
                r.persistent_rent_ledger_bytes,
                b.persistent_rent_ledger_bytes
            );
            assert_eq!(r.contract_events_size_bytes, b.contract_events_size_bytes);
            std::println!("series_existing={n}: {r:?}");
        }
    }
    let c = f.c();
    assert_eq!(c.assets().len(), 1);
    let name = Symbol::new(&f.e, "DEMO_000000000000000000000001024");
    c.publish_price(&name, &SCALE);
    let asset = Asset::Other(name.clone());
    assert!(!c.assets().contains(&asset));
    assert_eq!(c.lastprice(&asset).unwrap().price, SCALE);
    assert!(c.price(&asset, &1000).is_some());
    assert!(c.prices(&asset, &1).is_some());
    f.e.mock_auths(&[]);
    assert!(c.try_list_series(&name).is_err());
    assert!(c
        .try_register_series(&Symbol::new(&f.e, "NO_AUTH"), &f.classic_asset)
        .is_err());
    f.e.mock_all_auths();
    c.list_series(&name);
    c.list_series(&name);
    assert_eq!(c.assets().len(), 2);
}

#[test]
fn excess_collateral_is_capped_and_artificial_total_loss_is_recorded() {
    let f = Fixture::new();
    f.mint(&f.id, 200 * SCALE);
    f.open();
    let c = f.c();
    assert_eq!(c.get_loan(&f.id).loan.collateral.balance, 400 * SCALE);
    assert_eq!(c.get_loan(&f.id).value, 200 * SCALE);
    assert_eq!(c.get_loan(&f.id).shortfall, Some(0));
    token::Client::new(&f.e, &f.token).burn(&f.id, &(400 * SCALE));
    c.mark_default(&f.id);
    c.set_buyer(&f.buyer, &true);
    f.e.ledger().with_mut(|l| l.timestamp += 60);
    c.liquidate(&f.id, &f.buyer, &SCALE);
    let v = c.get_loan(&f.id);
    assert_eq!(v.value, 0);
    assert_eq!(v.loan.loss, v.debt);
    assert_eq!(v.loan.proceeds, 0);
    assert_eq!(v.loan.surplus, 0);
    assert_eq!(f.balance(&f.buyer), 0);
}

#[test]
fn revoked_borrower_can_repay_and_bonds_go_to_delivery_without_blocking_replacement() {
    let f = Fixture::new(); f.open();
    let r = rendaval_bond_rules::BondRulesClient::new(&f.e, &f.rules);
    assert!(r.try_set_authorized(&f.token, &f.id, &false).is_err());
    token::StellarAssetClient::new(&f.e, &f.token).set_authorized(&f.borrower, &false);
    f.mint(&f.borrower, f.c().get_loan(&f.id).loan.interest);
    f.c().repay(&f.id);
    let delivery = f.c().get_vault(&f.id).delivery;
    assert_eq!(token::Client::new(&f.e, &f.token).balance(&f.id), 0);
    assert_eq!(token::Client::new(&f.e, &f.token).balance(&delivery), 200 * SCALE);
    assert_eq!(r.live_pledges(), 0);
    let d = rendaval_loan_vault::LoanVaultClient::new(&f.e, &delivery);
    assert!(d.try_collect_bonds().is_err());
    token::StellarAssetClient::new(&f.e, &f.token).set_authorized(&f.borrower, &true);
    f.e.mock_auths(&[]); d.collect_bonds(); d.collect_bonds();
    assert_eq!(token::Client::new(&f.e, &f.token).balance(&f.borrower), 200 * SCALE);
}

#[test]
fn opening_requires_rules_admin_and_correct_book_binding() {
    let f = Fixture::new();
    token::StellarAssetClient::new(&f.e, &f.token).set_admin(&f.issuer);
    assert_eq!(
        f.c().try_open(
            &f.id,
            &f.series,
            &f.borrower,
            &f.lender,
            &(200 * SCALE),
            &(100 * SCALE)
        ),
        Err(Ok(Error::Rules))
    );
    assert_eq!(f.balance(&f.borrower), 0);
    token::StellarAssetClient::new(&f.e, &f.token).set_admin(&f.rules);
    f.e.register_at(
        &f.rules,
        rendaval_bond_rules::BondRules,
        (
            f.issuer.clone(),
            Address::generate(&f.e),
            f.operator.clone(),
        ),
    );
    assert_eq!(
        f.c().try_open(
            &f.id,
            &f.series,
            &f.borrower,
            &f.lender,
            &(200 * SCALE),
            &(100 * SCALE)
        ),
        Err(Ok(Error::Rules))
    );
}

#[test]
fn audit_borrower_blocks_liquidation_with_surplus() {
    let f = Fixture::new();
    f.default(5_500_000);
    let c = f.c();
    c.set_buyer(&f.buyer, &true);
    f.mint(&f.buyer, 500 * SCALE);
    let sac = token::StellarAssetClient::new(&f.e, &f.usdc);
    sac.set_authorized(&f.borrower, &false);
    c.liquidate(&f.id, &f.buyer, &f.sale_price());
    let l = c.get_loan(&f.id).loan;
    assert_eq!(l.status, Status::Liquidated);
    assert!(l.surplus > 0);
    assert_eq!(c.claimable(&f.borrower), l.surplus);
    assert_eq!(c.try_claim(&f.borrower), Err(Ok(Error::Payment)));
    assert_eq!(c.claimable(&f.borrower), l.surplus);
    sac.set_authorized(&f.borrower, &true);
    c.claim(&f.borrower);
    c.claim(&f.borrower);
    assert_eq!(c.claimable(&f.borrower), 0);
    assert_eq!(f.balance(&f.borrower), net(100 * SCALE).unwrap() + l.surplus);
}
#[test]
fn audit_lender_blocks_repay_then_buys() {
    let f = Fixture::new();
    f.open();
    let c = f.c();
    f.mint(&f.borrower, c.get_loan(&f.id).loan.interest);
    let sac = token::StellarAssetClient::new(&f.e, &f.usdc);
    sac.set_authorized(&f.lender, &false);
    c.repay(&f.id);
    c.repay(&f.id);
    assert_eq!(c.get_loan(&f.id).loan.status, Status::Repaid);
    assert_eq!(c.try_mark_default(&f.id), Err(Ok(Error::State)));
    assert_eq!(c.claimable(&f.lender), c.get_loan(&f.id).debt);
    assert_eq!(c.try_claim(&f.lender), Err(Ok(Error::Payment)));
    sac.set_authorized(&f.lender, &true);
    c.claim(&f.lender);
    assert_eq!(c.claimable(&f.lender), 0);
}
#[test]
fn audit_price_crash_default_liquidate_same_ledger() {
    let f = Fixture::new();
    f.open();
    let c = f.c();
    assert_eq!(
        c.try_publish_price(&f.series, &7_500_000),
        Err(Ok(Error::PriceRate))
    );
    f.e.ledger().with_mut(|l| l.timestamp += 30);
    c.publish_price(&f.series, &7_500_000);
    assert_eq!(
        c.try_publish_price(&f.series, &5_625_000),
        Err(Ok(Error::PriceRate))
    );
    f.e.ledger().with_mut(|l| l.timestamp += 30);
    c.publish_price(&f.series, &5_625_000);
    c.mark_default(&f.id);
    let at = c.get_loan(&f.id).loan.defaulted_at;
    c.mark_default(&f.id);
    assert_eq!(c.get_loan(&f.id).loan.defaulted_at, at);
    c.set_buyer(&f.buyer, &true);
    f.mint(&f.buyer, 200 * SCALE);
    f.e.ledger().with_mut(|l| l.timestamp = at + 59);
    assert_eq!(
        c.try_liquidate(&f.id, &f.buyer, &5_625_000),
        Err(Ok(Error::Cure))
    );
    f.e.ledger().with_mut(|l| l.timestamp = at + 60);
    c.liquidate(&f.id, &f.buyer, &f.sale_price());
}
#[test]
fn audit_price_stuck_at_tiny() {
    let f = Fixture::new();
    let c = f.c();
    let name = Symbol::new(&f.e, "TINY");
    c.register_series(&name, &f.classic_asset);
    c.publish_price(&name, &3);
    for p in [2, 1, 2, 3, 4] {
        f.e.ledger().with_mut(|l| l.timestamp += 30);
        c.publish_price(&name, &p);
    }
    assert_eq!(c.lastprice(&Asset::Other(name)).unwrap().price, 4);
}
#[test]
fn audit_dust_loan_defaultable_at_open() {
    let f = Fixture::new();
    assert_eq!(
        f.c()
            .try_open(&f.id, &f.series, &f.borrower, &f.lender, &2, &1),
        Err(Ok(Error::Invalid))
    );
}
#[test]
fn audit_open_without_borrower_auth_and_liquidate_unauthorized_bond_buyer() {
    let mut f = Fixture::new();
    f.lender = Address::generate(&f.e);
    f.borrower = Address::generate(&f.e);
    f.mint(&f.lender, 1000 * SCALE);
    f.terms(&f.id, &f.series, 200 * SCALE, 100 * SCALE);
    let c = f.c();
    f.e.mock_auths(&[]);
    let args: soroban_sdk::Vec<soroban_sdk::Val> = (
        f.id.clone(),
        f.series.clone(),
        f.borrower.clone(),
        f.lender.clone(),
        200 * SCALE,
        100 * SCALE,
    )
        .into_val(&f.e);
    assert!(c
        .mock_auths(&[
            MockAuth {
                address: &f.operator,
                invoke: &MockAuthInvoke {
                    contract: &f.book,
                    fn_name: "open",
                    args: args.clone(),
                    sub_invokes: &[]
                }
            },
            MockAuth {
                address: &f.lender,
                invoke: &MockAuthInvoke {
                    contract: &f.book,
                    fn_name: "open",
                    args,
                    sub_invokes: &[MockAuthInvoke {
                        contract: &f.usdc,
                        fn_name: "transfer",
                        args: (f.lender.clone(), f.borrower.clone(), 100 * SCALE).into_val(&f.e),
                        sub_invokes: &[]
                    }]
                }
            }
        ])
        .try_open(
            &f.id,
            &f.series,
            &f.borrower,
            &f.lender,
            &(200 * SCALE),
            &(100 * SCALE)
        )
        .is_err());
    f.e.mock_all_auths();
    f.default(5_500_000);
    c.set_buyer(&f.buyer, &true);
    f.mint(&f.buyer, 200 * SCALE);
    token::StellarAssetClient::new(&f.e, &f.token).set_authorized(&f.buyer, &false);
    assert_eq!(
        c.try_liquidate(&f.id, &f.buyer, &f.sale_price()),
        Err(Ok(Error::Buyer))
    );
}
#[test]
fn audit_error_code_aliasing() {
    let f = Fixture::new();
    f.open();
    let c = f.c();
    assert_eq!(c.try_repay(&f.id), Err(Ok(Error::Payment)));
    let other = Address::generate(&f.e);
    f.mint(&other, 4000 * SCALE);
    f.terms(&other, &f.series, 4000 * SCALE, 2000 * SCALE);
    token::Client::new(&f.e, &f.usdc).burn(&other, &1);
    assert_eq!(
        c.try_open(
            &other,
            &f.series,
            &f.borrower,
            &f.lender,
            &(4000 * SCALE),
            &(2000 * SCALE)
        ),
        Err(Ok(Error::Payment))
    );
    f.publish(&f.id, 5_500_000);
    c.mark_default(&f.id);
    c.set_buyer(&f.buyer, &true);
    f.e.ledger().with_mut(|l| l.timestamp += 60);
    assert_eq!(
        c.try_liquidate(&f.id, &f.buyer, &f.sale_price()),
        Err(Ok(Error::Payment))
    );
}
#[test]
fn unpublished_grace_and_stale_margin() {
    let f = Fixture::new();
    let c = f.c();
    let name = Symbol::new(&f.e, "UNPRICED");
    c.register_series(&name, &f.classic_asset);
    assert_eq!(c.lastprice(&Asset::Other(name.clone())), None);
    f.terms(&f.id, &name, 200 * SCALE, 100 * SCALE);
    assert_eq!(
        c.try_open(
            &f.id,
            &name,
            &f.borrower,
            &f.lender,
            &(200 * SCALE),
            &(100 * SCALE)
        ),
        Err(Ok(Error::Unpublished))
    );
    f.terms(&f.id, &f.series, 200 * SCALE, 100 * SCALE);
    f.open();
    let due = c.get_loan(&f.id).loan.due;
    f.e.ledger().with_mut(|l| l.timestamp = due + 30);
    c.publish_price(&f.series, &SCALE);
    assert_eq!(c.try_mark_default(&f.id), Err(Ok(Error::Healthy)));
    f.e.ledger().with_mut(|l| l.timestamp += 1);
    c.mark_default(&f.id);
    f.mint(&f.borrower, c.get_loan(&f.id).loan.interest);
    c.repay(&f.id);
    let g = Fixture::new();
    g.open();
    g.publish(&g.id, 6_500_000);
    g.c().flag_margin(&g.id);
    g.e.ledger().with_mut(|l| l.timestamp += 30);
    g.c().publish_price(&g.series, &8_000_000);
    g.e.ledger().with_mut(|l| l.timestamp += 86401);
    assert_eq!(g.c().get_loan(&g.id).loan.status, Status::Margin);
}

#[test]
fn credits_accumulate_and_only_owner_can_claim() {
    let f = Fixture::new();
    let c = f.c();
    f.open();
    let second = Address::generate(&f.e);
    f.mint(&second, 200 * SCALE);
    c.open(
        &second,
        &f.series,
        &f.borrower,
        &f.lender,
        &(200 * SCALE),
        &(100 * SCALE),
    );
    let debt = c.get_loan(&f.id).debt;
    f.mint(&f.borrower, 2 * c.get_loan(&f.id).loan.interest + 6 * SCALE / 10);
    let sac = token::StellarAssetClient::new(&f.e, &f.usdc);
    sac.set_authorized(&f.lender, &false);
    c.repay(&f.id);
    c.repay(&second);
    assert_eq!(c.claimable(&f.lender), 2 * debt);
    assert_eq!(token::Client::new(&f.e, &f.usdc).balance(&f.book), 2 * debt);
    f.e.mock_auths(&[]);
    assert!(c.try_claim(&f.lender).is_err());
    assert_eq!(c.claimable(&f.lender), 2 * debt);
    f.e.mock_all_auths();
    sac.set_authorized(&f.lender, &true);
    c.claim(&f.lender);
    assert_eq!(token::Client::new(&f.e, &f.usdc).balance(&f.book), 0);
}
#[test]
fn minimum_principal_and_positive_time_parameters() {
    let f = Fixture::new();
    let c = f.c();
    assert_eq!(
        c.try_open(
            &f.id,
            &f.series,
            &f.borrower,
            &f.lender,
            &(2 * SCALE),
            &(SCALE - 1)
        ),
        Err(Ok(Error::Invalid))
    );
    f.terms(&f.id, &f.series, 2 * SCALE, SCALE);
    c.open(
        &f.id,
        &f.series,
        &f.borrower,
        &f.lender,
        &(2 * SCALE),
        &SCALE,
    );
    assert_eq!(c.try_mark_default(&f.id), Err(Ok(Error::Healthy)));
    for (interval, grace, cure) in [(0, 30, 60), (30, 0, 60), (30, 30, 0)] {
        f.e.as_contract(&f.book, || {
            assert_eq!(
                LoanBook::__constructor(
                    f.e.clone(),
                    f.operator.clone(),
                    f.issuer.clone(),
                    f.usdc.clone(),
                    f.rules.clone(),
                    7000,
                    8500,
                    2500,
                    86400,
                    500,
                    interval,
                    grace,
                    cure
                ),
                Err(Error::Invalid)
            )
        });
    }
}

// Second audit: positive paths use exactly one tree per distinct signer.
#[test]
fn a2_default_price_is_a_floor_even_after_further_price_cuts() {
    let f = Fixture::new();
    f.default(5_500_000);
    let c = f.c();
    f.publish(&f.id, 4_000_000);
    c.mark_default(&f.id); // retry cannot lower the floor
    assert_eq!(c.get_loan(&f.id).loan.default_price, 5_921_569);
    c.set_buyer(&f.buyer, &true);
    f.mint(&f.buyer, 200 * SCALE);
    assert_eq!(
        c.try_liquidate(&f.id, &f.buyer, &4_000_000),
        Err(Ok(Error::PriceChanged))
    );
    c.liquidate(&f.id, &f.buyer, &f.sale_price());
    assert_eq!(c.get_loan(&f.id).loan.proceeds, 200 * 5_921_569 * 95 / 100);
}

#[test]
fn a2_rejects_immediate_default_thresholds_and_collapsed_authorities() {
    let f = Fixture::new();
    for (margin, default, collapsed, valid) in [
        (5001, 5002, false, false),
        (5033, 8500, false, false),
        (5034, 5035, false, true),
        (7000, 8500, true, false),
    ] {
        f.e.as_contract(&f.book, || {
            assert_eq!(
                LoanBook::__constructor(
                    f.e.clone(),
                    if collapsed {
                        f.issuer.clone()
                    } else {
                        f.operator.clone()
                    },
                    f.issuer.clone(),
                    f.usdc.clone(),
                    f.rules.clone(),
                    margin,
                    default,
                    2500,
                    86400,
                    500,
                    30,
                    30,
                    60
                )
                .is_ok(),
                valid
            );
        });
    }
}

#[test]
fn a2_publisher_and_buyer_approval_are_separate_roles() {
    let f = Fixture::new();
    let publisher = Address::generate(&f.e);
    let c = f.c();
    let args = (publisher.clone(),).into_val(&f.e);
    let change = MockAuthInvoke {
        contract: &f.book,
        fn_name: "set_publisher",
        args,
        sub_invokes: &[],
    };
    c.mock_auths(&[
        MockAuth {
            address: &f.issuer,
            invoke: &change,
        },
        MockAuth {
            address: &f.operator,
            invoke: &change,
        },
    ])
    .set_publisher(&publisher);
    f.e.ledger().with_mut(|l| l.timestamp += 30);
    let publish = MockAuthInvoke {
        contract: &f.book,
        fn_name: "publish_price",
        args: (f.series.clone(), 7_500_000i128).into_val(&f.e),
        sub_invokes: &[],
    };
    assert!(c
        .mock_auths(&[MockAuth {
            address: &f.issuer,
            invoke: &publish
        }])
        .try_publish_price(&f.series, &7_500_000)
        .is_err());
    c.mock_auths(&[MockAuth {
        address: &publisher,
        invoke: &publish,
    }])
    .publish_price(&f.series, &7_500_000);
    let buyer = MockAuthInvoke {
        contract: &f.book,
        fn_name: "set_buyer",
        args: (f.buyer.clone(), true).into_val(&f.e),
        sub_invokes: &[],
    };
    assert!(c
        .mock_auths(&[MockAuth {
            address: &publisher,
            invoke: &buyer
        }])
        .try_set_buyer(&f.buyer, &true)
        .is_err());
    c.mock_auths(&[MockAuth {
        address: &f.issuer,
        invoke: &buyer,
    }])
    .set_buyer(&f.buyer, &true);
}

#[test]
fn a2_rules_must_agree_on_both_authorities() {
    for mismatch_issuer in [false, true] {
        let f = Fixture::new();
        let wrong = Address::generate(&f.e);
        f.e.register_at(
            &f.rules,
            rendaval_bond_rules::BondRules,
            (
                if mismatch_issuer {
                    wrong.clone()
                } else {
                    f.issuer.clone()
                },
                f.book.clone(),
                if mismatch_issuer {
                    f.operator.clone()
                } else {
                    wrong
                },
            ),
        );
        assert_eq!(
            f.c().try_open(
                &f.id,
                &f.series,
                &f.borrower,
                &f.lender,
                &(200 * SCALE),
                &(100 * SCALE)
            ),
            Err(Ok(Error::Rules))
        );
        assert_eq!(f.balance(&f.borrower), 0);
    }
}

#[test]
fn a2_credit_conservation_across_settlement_retry_and_claim() {
    let f = Fixture::new();
    f.default(5_500_000);
    let c = f.c();
    c.set_buyer(&f.buyer, &true);
    f.mint(&f.buyer, 200 * SCALE);
    let usdc = token::StellarAssetClient::new(&f.e, &f.usdc);
    let invariant = || {
        assert_eq!(
            c.claimable(&f.lender) + c.claimable(&f.borrower) + c.claimable(&f.buyer),
            f.balance(&f.book)
        )
    };
    invariant();
    usdc.set_authorized(&f.lender, &false);
    usdc.set_authorized(&f.borrower, &false);
    c.liquidate(&f.id, &f.buyer, &f.sale_price());
    invariant();
    assert!(c.try_claim(&f.lender).is_err());
    invariant();
    assert!(c.try_liquidate(&f.id, &f.buyer, &f.sale_price()).is_err());
    invariant();
    usdc.set_authorized(&f.borrower, &true);
    c.claim(&f.borrower);
    invariant();
    c.claim(&f.borrower);
    invariant();
    usdc.set_authorized(&f.lender, &true);
    c.claim(&f.lender);
    invariant();
    assert_eq!(f.balance(&f.book), 0);
}

// C3: native fixture uses the exact vault implementation; factory deployment is
// additionally exercised with compiled WASM in the testnet runner.
#[test]
fn c3_open_exact_auth_and_no_account_payout_authorization() {
    for shared in [0, 1, 2] {
        let mut f = Fixture::new();
        f.lender = Address::generate(&f.e); f.borrower = Address::generate(&f.e);
        if shared == 1 { f.lender = f.operator.clone(); }
        if shared == 2 { f.borrower = f.operator.clone(); }
        f.terms(&f.id, &f.series, 200 * SCALE, 100 * SCALE);
        let args = (f.id.clone(), f.series.clone(), f.borrower.clone(), f.lender.clone(), 200 * SCALE, 100 * SCALE).into_val(&f.e);
        let tree = MockAuthInvoke { contract: &f.book, fn_name: "open", args, sub_invokes: &[] };
        let mut auth = std::vec![MockAuth { address: &f.borrower, invoke: &tree }, MockAuth { address: &f.lender, invoke: &tree }];
        if shared == 0 { auth.push(MockAuth { address: &f.operator, invoke: &tree }); }
        f.e.mock_auths(&auth); f.open();
        assert_eq!(f.balance(&f.borrower), net(100 * SCALE).unwrap());
        assert_eq!(f.balance(&f.id), 0);
    }
}
#[test]
fn c3_no_funding_wrong_amount_and_split_resolution_cannot_open() {
    for amount in [0, 1, 50 * SCALE, net(100 * SCALE).unwrap() - 1] {
        let f = Fixture::new();
        let t = token::Client::new(&f.e, &f.usdc);
        t.burn(&f.id, &t.balance(&f.id));
        token::StellarAssetClient::new(&f.e, &f.usdc).mint(&f.id, &amount);
        assert_eq!(f.c().try_open(&f.id, &f.series, &f.borrower, &f.lender, &(200*SCALE), &(100*SCALE)), Err(Ok(Error::Payment)));
        assert_eq!(f.balance(&f.borrower), 0);
        assert_eq!(f.balance(&f.id), amount);
        assert_eq!(f.c().try_get_loan(&f.id), Err(Ok(Error::Missing)));
        assert_eq!(rendaval_bond_rules::BondRulesClient::new(&f.e, &f.rules).live_pledges(), 0);
    }
}
#[test]
fn c3_cancel_by_either_owner_early_and_late_release_refunded_to_lender() {
    for by_lender in [false, true] {
        let f = Fixture::new(); let v = rendaval_loan_vault::LoanVaultClient::new(&f.e, &f.id);
        let t = token::Client::new(&f.e, &f.usdc); t.burn(&f.id, &t.balance(&f.id));
        assert!(f.c().try_cancel(&f.id, &f.operator).is_err());
        let who = if by_lender { &f.lender } else { &f.borrower };
        f.c().cancel(&f.id, who); f.c().cancel(&f.id, who);
        f.e.mock_auths(&[]); v.collect_bonds(); v.refund_usdc();
        assert_eq!(token::Client::new(&f.e, &f.token).balance(&f.borrower), 200*SCALE);
        f.e.mock_all_auths();
        token::StellarAssetClient::new(&f.e, &f.usdc).mint(&f.id, &net(100*SCALE).unwrap());
        assert!(f.c().try_open(&f.id, &f.series, &f.borrower, &f.lender, &(200*SCALE), &(100*SCALE)).is_err());
        let before = f.balance(&f.lender);
        f.e.mock_auths(&[]); v.refund_usdc(); v.refund_usdc();
        assert_eq!(f.balance(&f.lender) - before, net(100*SCALE).unwrap());
        assert_eq!(f.balance(&f.id), 0);
    }
}
#[test]
fn c3_release_before_bonds_waits_and_can_be_refunded() {
    let f = Fixture::new(); let t=token::Client::new(&f.e,&f.token); t.burn(&f.id,&(200*SCALE));
    assert_eq!(f.c().try_open(&f.id,&f.series,&f.borrower,&f.lender,&(200*SCALE),&(100*SCALE)),Err(Ok(Error::Collateral)));
    f.c().cancel(&f.id,&f.lender);
    let before=f.balance(&f.lender); f.e.mock_auths(&[]);
    rendaval_loan_vault::LoanVaultClient::new(&f.e,&f.id).refund_usdc();
    assert_eq!(f.balance(&f.lender)-before,net(100*SCALE).unwrap());
}
#[test]
fn c3_active_vault_has_no_exit_and_other_loans_cannot_spend_it() {
    let f=Fixture::new(); f.open();
    let v=rendaval_loan_vault::LoanVaultClient::new(&f.e,&f.id);
    let d=f.c().get_vault(&f.id).delivery;
    assert!(v.try_cancel(&f.borrower).is_err());
    assert!(v.try_refund_usdc().is_err()); assert!(v.try_collect_bonds().is_err());
    f.e.mock_auths(&[]);
    assert!(v.try_finish(&f.buyer,&false,&(200*SCALE)).is_err());
    assert!(rendaval_loan_vault::LoanVaultClient::new(&f.e,&d).try_assign(&f.lender).is_err());
    assert!(rendaval_loan_vault::LoanVaultClient::new(&f.e,&d).try_collect_bonds().is_err());
    f.e.mock_all_auths();
    let other=Address::generate(&f.e); f.mint(&other,200*SCALE);
    token::Client::new(&f.e,&f.usdc).burn(&other,&net(100*SCALE).unwrap());
    token::StellarAssetClient::new(&f.e,&f.usdc).mint(&f.id,&net(100*SCALE).unwrap());
    assert_eq!(f.c().try_open(&other,&f.series,&f.borrower,&f.lender,&(200*SCALE),&(100*SCALE)),Err(Ok(Error::Payment)));
    assert_eq!(f.balance(&f.id),net(100*SCALE).unwrap());
}
#[test]
fn c3_liquidation_delivers_atomically_and_terminal_dust_never_repledges() {
    let f=Fixture::new(); f.default(5_500_000); f.c().set_buyer(&f.buyer,&true); f.mint(&f.buyer,200*SCALE);
    let b=token::StellarAssetClient::new(&f.e,&f.token);
    // Authorized buyer at its classic trustline limit: payment succeeds internally,
    // bond delivery fails, and the entire transaction including credits rolls back.
    b.mint(&f.buyer, &(i64::MAX as i128));
    let usd_before = f.balance(&f.buyer); let lender_before = f.balance(&f.lender);
    assert!(f.c().try_liquidate(&f.id,&f.buyer,&f.sale_price()).is_err());
    assert_eq!(f.balance(&f.buyer), usd_before); assert_eq!(f.balance(&f.lender), lender_before);
    assert_eq!(f.balance(&f.book), 0);
    assert_eq!(f.c().get_loan(&f.id).loan.status, Status::Defaulted);
    assert_eq!(rendaval_bond_rules::BondRulesClient::new(&f.e,&f.rules).live_pledges(), 2);
    token::Client::new(&f.e,&f.token).burn(&f.buyer, &(i64::MAX as i128));
    // Revoked buyer is rejected without collecting money.
    b.set_authorized(&f.buyer,&false);
    let before=f.balance(&f.buyer);
    assert!(f.c().try_liquidate(&f.id,&f.buyer,&f.sale_price()).is_err());
    assert_eq!(f.balance(&f.buyer),before);
    b.set_authorized(&f.buyer,&true);
    f.c().liquidate(&f.id,&f.buyer,&f.sale_price());
    let t=token::Client::new(&f.e,&f.token);
    assert_eq!(t.balance(&f.id),0); assert_eq!(t.balance(&f.buyer),200*SCALE);
    assert!(f.balance(&f.buyer)<before);
    f.mint(&f.id,1);
    assert_eq!(rendaval_bond_rules::BondRulesClient::new(&f.e,&f.rules).live_pledges(),0);
    f.e.mock_auths(&[]); f.c().release_pledge(&f.id);
    rendaval_loan_vault::LoanVaultClient::new(&f.e,&f.id).collect_bonds();
    assert_eq!(t.balance(&f.buyer),200*SCALE);
    assert_eq!(t.balance(&f.borrower),1);
}
#[test]
fn c3_writeoff_ends_pledges_without_price_buyer_or_lender_authorization() {
    let f=Fixture::new(); f.default(5_500_000);
    assert!(f.c().try_write_off(&f.id).is_err());
    let start=f.c().get_loan(&f.id).loan.defaulted_at;
    token::StellarAssetClient::new(&f.e,&f.token).set_authorized(&f.lender,&false);
    let delivery=f.c().get_vault(&f.id).delivery;
    f.e.ledger().with_mut(|l|l.timestamp=start+ABANDONMENT);
    f.e.mock_auths(&[]); f.c().write_off(&f.id); f.c().write_off(&f.id);
    let view=f.c().get_loan(&f.id);
    assert_eq!(view.loan.status,Status::WrittenOff); assert_eq!(view.loan.loss,view.debt);
    assert_eq!(token::Client::new(&f.e,&f.token).balance(&f.id),0);
    assert_eq!(token::Client::new(&f.e,&f.token).balance(&delivery),200*SCALE);
    assert_eq!(rendaval_bond_rules::BondRulesClient::new(&f.e,&f.rules).live_pledges(),0);
}
#[test]
fn c3_vault_terms_prevent_borrower_substitution_and_fake_receivers() {
    let f=Fixture::new();
    assert_eq!(f.c().try_open(&f.id,&f.series,&f.buyer,&f.lender,&(200*SCALE),&(100*SCALE)),Err(Ok(Error::Invalid)));
    let fake=f.e.register(rendaval_loan_vault::LoanVault,(rendaval_loan_vault::Config {
        book:f.book.clone(),bond:f.token.clone(),usdc:f.usdc.clone(),borrower:f.borrower.clone(),lender:f.lender.clone(),
        delivery:Some(f.id.clone()),recipient:f.borrower.clone(),state:rendaval_loan_vault::State::Pending },));
    token::StellarAssetClient::new(&f.e,&f.token).set_authorized(&fake,&true);
    token::StellarAssetClient::new(&f.e,&f.token).mint(&fake,&(200*SCALE));
    assert_eq!(f.c().try_open(&fake,&f.series,&f.borrower,&f.lender,&(200*SCALE),&(100*SCALE)),Err(Ok(Error::Missing)));
}
#[test]
fn c3_series_derives_real_sac_and_rejects_proxy_address_bytes() {
    let f=Fixture::new();
    assert_eq!(f.c().get_series(&f.series).token,f.token);
    let proxy=f.e.register(BrokenToken,(f.rules.clone(),));
    use soroban_sdk::xdr::ToXdr;
    assert!(f.c().try_register_series(&Symbol::new(&f.e,"PROXY"),&proxy.to_xdr(&f.e)).is_err());
}
#[test]
fn c3_replacement_blocks_old_book_but_old_credits_remain_claimable() {
    let mut f=Fixture::new(); f.open();
    let r=rendaval_bond_rules::BondRulesClient::new(&f.e,&f.rules);
    let next=f.e.register(LoanBook,(f.operator.clone(),f.issuer.clone(),f.usdc.clone(),f.rules.clone(),7000u32,8500u32,2500u32,86400u64,500u32,30u32,30u64,60u64));
    assert!(r.try_replace_book(&next).is_err());
    let pending=Address::generate(&f.e); f.mint(&pending,200*SCALE);
    f.mint(&f.borrower,f.c().get_loan(&f.id).loan.interest);
    let usd=token::StellarAssetClient::new(&f.e,&f.usdc); usd.set_authorized(&f.lender,&false);
    f.c().repay(&f.id);
    let old=f.book.clone(); let credit=f.c().claimable(&f.lender); assert!(credit>0);
    r.replace_book(&next);
    assert_eq!(f.c().try_open(&pending,&f.series,&f.borrower,&f.lender,&(200*SCALE),&(100*SCALE)),Err(Ok(Error::Rules)));
    f.book=next; f.id=Address::generate(&f.e);
    f.c().register_series(&f.series,&f.classic_asset); f.c().publish_price(&f.series,&SCALE);
    f.mint(&f.id,200*SCALE); f.open();
    usd.set_authorized(&f.lender,&true);
    let old_client=LoanBookClient::new(&f.e,&old); old_client.claim(&f.lender); old_client.claim(&f.lender);
    assert_eq!(old_client.claimable(&f.lender),0); assert_eq!(f.balance(&old),0);
    // Pending vaults on the retired book remain cancellable and refundable.
    old_client.cancel(&pending,&f.borrower);
    let pending_vault=rendaval_loan_vault::LoanVaultClient::new(&f.e,&pending);
    f.e.mock_auths(&[]); pending_vault.refund_usdc(); pending_vault.collect_bonds();
    assert_eq!(f.balance(&pending),0);
    assert_eq!(r.get_config().book,f.book);
}
#[test]
fn c3_exact_deposit_and_cancel_authorization_trees() {
    let mut f=Fixture::new();
    f.borrower=Address::generate(&f.e);
    f.terms(&f.id,&f.series,200*SCALE,100*SCALE);
    let t=token::StellarAssetClient::new(&f.e,&f.token);
    t.set_authorized(&f.borrower,&true);t.mint(&f.borrower,&SCALE);
    let nested=[MockAuthInvoke {contract:&f.token,fn_name:"transfer",args:(f.borrower.clone(),f.id.clone(),SCALE).into_val(&f.e),sub_invokes:&[]}];
    f.e.mock_auths(&[MockAuth {address:&f.borrower,invoke:&MockAuthInvoke {contract:&f.id,fn_name:"deposit",args:(SCALE,).into_val(&f.e),sub_invokes:&nested}}]);
    rendaval_loan_vault::LoanVaultClient::new(&f.e,&f.id).deposit(&SCALE);
    let cancel_nested=[MockAuthInvoke {contract:&f.id,fn_name:"cancel",args:(f.borrower.clone(),).into_val(&f.e),sub_invokes:&[]}];
    f.e.mock_auths(&[MockAuth {address:&f.borrower,invoke:&MockAuthInvoke {contract:&f.book,fn_name:"cancel",args:(f.id.clone(),f.borrower.clone()).into_val(&f.e),sub_invokes:&cancel_nested}}]);
    f.c().cancel(&f.id,&f.borrower);
    f.e.mock_auths(&[]);rendaval_loan_vault::LoanVaultClient::new(&f.e,&f.id).collect_bonds();
    assert_eq!(token::Client::new(&f.e,&f.token).balance(&f.borrower),201*SCALE);
}
#[test]
fn c3_late_usdc_after_repay_is_lenders_and_refund_survives_blocked_recipient() {
    let f=Fixture::new();f.open();f.mint(&f.borrower,f.c().get_loan(&f.id).loan.interest);f.c().repay(&f.id);
    let t=token::StellarAssetClient::new(&f.e,&f.usdc);t.mint(&f.id,&SCALE);t.set_authorized(&f.lender,&false);
    let v=rendaval_loan_vault::LoanVaultClient::new(&f.e,&f.id);assert!(v.try_refund_usdc().is_err());assert_eq!(f.balance(&f.id),SCALE);
    t.set_authorized(&f.lender,&true);let before=f.balance(&f.lender);
    f.e.mock_auths(&[]);v.refund_usdc();v.refund_usdc();assert_eq!(f.balance(&f.lender)-before,SCALE);
}

// Third independent audit reproductions, now asserting the corrected behavior.
#[test]
fn a3_stranger_stroop_cannot_block_open_and_excess_belongs_to_lender() {
    for extra in [1, SCALE] {
        let f=Fixture::new(); f.mint(&f.buyer,extra);
        token::Client::new(&f.e,&f.usdc).transfer(&f.buyer,&f.id,&extra);
        f.open(); assert_eq!(f.balance(&f.borrower),net(100*SCALE).unwrap());
        assert_eq!(f.balance(&f.id),extra);
        f.mint(&f.borrower,f.c().get_loan(&f.id).loan.interest);f.c().repay(&f.id);
        let before=f.balance(&f.lender);f.e.mock_auths(&[]);
        rendaval_loan_vault::LoanVaultClient::new(&f.e,&f.id).refund_usdc();
        assert_eq!(f.balance(&f.lender)-before,extra);
    }
}
#[test]
fn a3_unknown_ids_return_missing_and_terminal_cancel_cannot_emit() {
    use soroban_sdk::testutils::Events;
    let f=Fixture::new();let unknown=Address::generate(&f.e);
    assert_eq!(f.c().try_get_vault(&unknown),Err(Ok(Error::Missing)));
    assert_eq!(f.c().try_cancel(&unknown,&f.borrower),Err(Ok(Error::Missing)));
    f.open();f.mint(&f.borrower,f.c().get_loan(&f.id).loan.interest);f.c().repay(&f.id);
    assert_eq!(f.c().try_cancel(&f.id,&f.lender),Err(Ok(Error::State)));
    assert_eq!(f.c().get_loan(&f.id).loan.status,Status::Repaid);
    let g=Fixture::new();
    rendaval_loan_vault::LoanVaultClient::new(&g.e,&g.id).cancel(&g.borrower);
    g.c().cancel(&g.id,&g.borrower);g.c().cancel(&g.id,&g.borrower);
    assert_eq!(g.e.events().all().events().len(),0);
    let delivery=g.c().get_vault(&g.id).delivery;
    assert_eq!(rendaval_loan_vault::LoanVaultClient::new(&g.e,&delivery).get_config().state,rendaval_loan_vault::State::Closed);
}
#[test]
fn a3_liquidator_only_receives_paid_pledge_excess_returns_even_if_borrower_blocked() {
    for blocked in [false,true] {
        let f=Fixture::new();f.default(5_500_000);
        let b=token::StellarAssetClient::new(&f.e,&f.token);
        let before=f.c().get_loan(&f.id).health_bps;
        b.mint(&f.id,&(100*SCALE));
        assert_eq!(f.c().get_loan(&f.id).health_bps,before); // excess is not pledged
        b.set_authorized(&f.borrower,&!blocked);
        f.c().set_buyer(&f.buyer,&true);f.mint(&f.buyer,200*SCALE);
        let price=f.sale_price();f.c().liquidate(&f.id,&f.buyer,&price);
        let t=token::Client::new(&f.e,&f.token);
        assert_eq!(t.balance(&f.buyer),200*SCALE);
        assert_eq!(t.balance(&f.id),0);
        let delivery=f.c().get_vault(&f.id).delivery;
        assert_eq!(t.balance(if blocked {&delivery} else {&f.borrower}),100*SCALE);
        assert_eq!(rendaval_bond_rules::BondRulesClient::new(&f.e,&f.rules).live_pledges(),0);
        if blocked {b.set_authorized(&f.borrower,&true);rendaval_loan_vault::LoanVaultClient::new(&f.e,&delivery).collect_bonds();}
        assert_eq!(t.balance(&f.borrower),100*SCALE);
    }
}
#[test]
fn a3_unobserved_price_walk_cannot_sell_at_dust() {
    let f=Fixture::new();f.open();let mut p=SCALE;let mut first=0;
    while p>1 {
        p-=(p/4).max(1);f.e.ledger().with_mut(|l|l.timestamp+=30);
        f.c().publish_price(&f.series,&p);
        if first==0 && 200*p*8500 <= (100*SCALE+(100*SCALE+149)/150)*10000 {first=p;}
    }
    f.c().mark_default(&f.id);
    let floor=f.c().get_loan(&f.id).loan.default_price;assert!(floor>=first && first>1);
    f.e.ledger().with_mut(|l|l.timestamp+=60);f.c().set_buyer(&f.buyer,&true);f.mint(&f.buyer,200*SCALE);
    assert_eq!(f.c().try_liquidate(&f.id,&f.buyer,&1),Err(Ok(Error::PriceChanged)));
    f.c().liquidate(&f.id,&f.buyer,&floor);
    assert!(f.c().get_loan(&f.id).loan.proceeds>=200*first*95/100);
}
#[test]
fn a3_overdue_floor_cannot_be_walked_down_after_due() {
    let f=Fixture::new();f.open();let due=f.c().get_loan(&f.id).loan.due;
    f.e.ledger().with_mut(|l|l.timestamp=due+31);
    f.publish(&f.id,4_000_000);f.c().mark_default(&f.id);
    assert_eq!(f.c().get_loan(&f.id).loan.default_price,SCALE);
}
#[test]
fn a3_permissionless_maintenance_keeps_every_live_entry_through_writeoff() {
    use soroban_sdk::testutils::Deployer;
    let f=Fixture::new();f.open();let delivery=f.c().get_vault(&f.id).delivery;
    f.e.mock_auths(&[]);
    for day in 1..=212 {
        f.e.ledger().with_mut(|l| {l.timestamp+=86400;l.sequence_number+=17280;});
        f.c().keep_alive(&f.id);
        if day==31 {f.c().mark_default(&f.id);}
        assert!(f.e.deployer().get_contract_instance_ttl(&f.id)>TTL/2);
        assert!(f.e.deployer().get_contract_instance_ttl(&delivery)>TTL/2);
        assert!(rendaval_bond_rules::BondRulesClient::new(&f.e,&f.rules).pledged(&f.token,&f.id));
        f.e.as_contract(&f.book,|| {
            assert!(f.e.storage().persistent().get_ttl(&Key::Vault(f.id.clone()))>TTL/2);
            assert!(f.e.storage().persistent().get_ttl(&Key::Loan(f.id.clone()))>TTL/2);
        });
    }
    f.c().write_off(&f.id);
    assert_eq!(f.c().get_loan(&f.id).loan.status,Status::WrittenOff);
    // Disclosed economic limit: all collateral to lender, no borrower surplus.
    assert_eq!(token::Client::new(&f.e,&f.token).balance(&f.lender),200*SCALE);
    assert_eq!(f.c().claimable(&f.borrower),0);
}
#[test]
fn a3_real_wasm_factory_full_cycle_and_uneven_fee() {
    let f=Fixture::new();
    let wasm=include_bytes!("../../target/wasm32v1-none/release/rendaval_loan_vault.wasm");
    let hash=f.e.deployer().upload_contract_wasm(wasm.as_slice());
    f.c().set_vault_code(&hash);
    let salt=BytesN::from_array(&f.e,&[77;32]);
    let id=f.c().create_vault(&salt,&f.series,&f.borrower,&f.lender,&(200*SCALE),&(100*SCALE));
    assert_eq!(f.c().try_create_vault(&salt,&f.series,&f.borrower,&f.lender,&(200*SCALE),&(100*SCALE)),Err(Ok(Error::Exists)));
    let d=f.c().get_vault(&id).delivery;
    let r=rendaval_bond_rules::BondRulesClient::new(&f.e,&f.rules);
    r.set_authorized(&f.token,&id,&true);r.set_authorized(&f.token,&d,&true);
    token::StellarAssetClient::new(&f.e,&f.token).mint(&f.borrower,&(200*SCALE));
    rendaval_loan_vault::LoanVaultClient::new(&f.e,&id).deposit(&(200*SCALE));
    token::StellarAssetClient::new(&f.e,&f.usdc).mint(&id,&(net(100*SCALE).unwrap()+1));
    f.c().open(&id,&f.series,&f.borrower,&f.lender,&(200*SCALE),&(100*SCALE));
    assert_eq!(r.live_pledges(),2);
    f.mint(&f.borrower,f.c().get_loan(&id).loan.interest);f.c().repay(&id);
    assert_eq!(r.live_pledges(),0);
    assert_eq!(token::Client::new(&f.e,&f.token).balance(&f.borrower),200*SCALE);
    assert_eq!(net(10_000_001).unwrap(),9_970_001); // real TW release C4
}
