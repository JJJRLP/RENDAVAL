#![no_std]
//! Lender offers for the Rendaval loan book.
//!
//! A lender locks USDC and sets the most it will lend per dollar of bonds. A
//! company whose bonds are already in its vault accepts, and the vault is funded
//! and the loan opened in one transaction. This contract is the lender of record
//! in the book, so repayments return here and each lender withdraws its own.
use soroban_sdk::{
    contract, contracterror, contractevent, contractimpl, contracttype, token, Address, Env, Symbol,
};

const TTL: u32 = 120 * 17280;
const SCALE: i128 = 10_000_000;
/// The book never lends above 50%, so a higher limit would mislead the lender.
pub const MAX_LTV_BPS: u32 = 5000;
pub const MIN_OFFER: i128 = SCALE;

// Wire-only copies of the book types. Field names must match the book exactly.
#[contracttype]
#[derive(Clone)]
pub struct VaultSpec {
    pub series: Symbol,
    pub borrower: Address,
    pub lender: Address,
    pub face: i128,
    pub principal: i128,
    pub delivery: Address,
}
#[contracttype]
#[derive(Clone)]
pub struct PriceData {
    pub price: i128,
    pub timestamp: u64,
}
#[contracttype]
#[derive(Clone)]
pub struct Series {
    pub token: Address,
    pub changed_at: u64,
    pub quote: PriceData,
}
#[contracttype]
#[derive(Clone, Eq, PartialEq)]
pub enum Status {
    Active,
    Margin,
    Defaulted,
    Repaid,
    Liquidated,
    WrittenOff,
}
#[contracttype]
#[derive(Clone)]
pub struct Collateral {
    pub balance: i128,
    pub authorized: bool,
    pub known: bool,
}
#[contracttype]
#[derive(Clone)]
pub struct Loan {
    pub net_disbursement: i128,
    pub escrow_fee: i128,
    pub default_price: i128,
    pub defaulted_at: u64,
    pub recipient: Address,
    pub collateral: Collateral,
    pub asset: Symbol,
    pub price_time: u64,
    pub borrower: Address,
    pub lender: Address,
    pub face: i128,
    pub principal: i128,
    pub interest: i128,
    pub due: u64,
    pub status: Status,
    pub price: i128,
    pub loss: i128,
    pub proceeds: i128,
    pub surplus: i128,
}
#[contracttype]
#[derive(Clone)]
pub struct View {
    pub loan: Loan,
    pub debt: i128,
    pub value: i128,
    pub health_bps: Option<i128>,
    pub overdue: bool,
    pub shortfall: Option<i128>,
}
#[soroban_sdk::contractclient(name = "BookClient")]
pub trait BookInterface {
    fn get_vault(e: Env, id: Address) -> VaultSpec;
    fn get_series(e: Env, name: Symbol) -> Series;
    fn get_loan(e: Env, id: Address) -> View;
    fn claimable(e: Env, recipient: Address) -> i128;
    fn claim(e: Env, recipient: Address);
    fn open(
        e: Env,
        id: Address,
        series: Symbol,
        borrower: Address,
        lender: Address,
        face: i128,
        principal: i128,
    );
}

#[soroban_sdk::contractclient(name = "VaultClient")]
pub trait VaultInterface {
    fn collect_bonds(e: Env);
}

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Error {
    Invalid = 1,
    Missing = 2,
    Expired = 3,
    Funds = 4,
    Ltv = 5,
    NotSettled = 6,
    Withdrawn = 7,
    Overflow = 8,
    Transfer = 9,
}
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Config {
    pub book: Address,
    pub usdc: Address,
    pub treasury: Address,
    /// Must be the same operator as the book.
    pub operator: Address,
}
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Offer {
    pub lender: Address,
    pub available: i128,
    pub max_ltv_bps: u32,
    pub expires: u64,
}
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Position {
    pub offer: u32,
    pub lender: Address,
    pub principal: i128,
    pub withdrawn: bool,
}
#[contracttype]
#[derive(Clone)]
enum Key {
    Config,
    Count,
    Offer(u32),
    Position(Address),
}
#[contractevent(topics = ["offer"])]
pub struct Offered {
    pub id: u32,
    pub offer: Offer,
}
#[contractevent(topics = ["cancel"])]
pub struct OfferCancelled {
    pub id: u32,
    pub returned: i128,
}
#[contractevent(topics = ["accept"])]
pub struct Accepted {
    pub vault: Address,
    pub position: Position,
}
#[contractevent(topics = ["withdraw"])]
pub struct Withdrawn {
    pub vault: Address,
    pub amount: i128,
}
#[contractevent(topics = ["withdraw_bonds"])]
pub struct BondsWithdrawn {
    pub vault: Address,
    pub asset: Address,
    pub amount: i128,
}

fn config(e: &Env) -> Config {
    e.storage().instance().extend_ttl(TTL / 2, TTL);
    e.storage().instance().get(&Key::Config).unwrap()
}
fn save<V: soroban_sdk::IntoVal<Env, soroban_sdk::Val>>(e: &Env, k: &Key, v: &V) {
    e.storage().persistent().set(k, v);
    e.storage().persistent().extend_ttl(k, TTL / 2, TTL);
}
fn offer(e: &Env, id: u32) -> Result<Offer, Error> {
    e.storage().persistent().get(&Key::Offer(id)).ok_or(Error::Missing)
}
fn position(e: &Env, vault: &Address) -> Result<Position, Error> {
    e.storage().persistent().get(&Key::Position(vault.clone())).ok_or(Error::Missing)
}
fn mul(a: i128, b: i128) -> Result<i128, Error> {
    a.checked_mul(b).ok_or(Error::Overflow)
}

#[contract]
pub struct LoanOffers;

#[contractimpl]
impl LoanOffers {
    pub fn __constructor(e: Env, book: Address, usdc: Address, treasury: Address, operator: Address) {
        e.storage().instance().set(&Key::Config, &Config { book, usdc, treasury, operator });
        e.storage().instance().set(&Key::Count, &0u32);
        e.storage().instance().extend_ttl(TTL / 2, TTL);
    }
    pub fn get_config(e: Env) -> Config {
        config(&e)
    }
    /// Offer ids run from 0 to count - 1.
    pub fn count(e: Env) -> u32 {
        e.storage().instance().get(&Key::Count).unwrap_or(0)
    }
    pub fn get_offer(e: Env, id: u32) -> Result<Offer, Error> {
        offer(&e, id)
    }
    pub fn get_position(e: Env, vault: Address) -> Result<Position, Error> {
        position(&e, &vault)
    }
    /// Lock `amount` USDC. One offer can fund several loans until it runs out.
    pub fn create_offer(
        e: Env,
        lender: Address,
        amount: i128,
        max_ltv_bps: u32,
        expires: u64,
    ) -> Result<u32, Error> {
        lender.require_auth();
        let c = config(&e);
        if amount < MIN_OFFER
            || max_ltv_bps == 0
            || max_ltv_bps > MAX_LTV_BPS
            || expires <= e.ledger().timestamp()
        {
            return Err(Error::Invalid);
        }
        let id = Self::count(e.clone());
        let o = Offer { lender, available: amount, max_ltv_bps, expires };
        e.storage().instance().set(&Key::Count, &id.checked_add(1).ok_or(Error::Overflow)?);
        save(&e, &Key::Offer(id), &o);
        token::Client::new(&e, &c.usdc).transfer(&o.lender, &e.current_contract_address(), &amount);
        Offered { id, offer: o }.publish(&e);
        Ok(id)
    }
    /// Return the unused USDC. Loans already funded are not affected.
    pub fn cancel_offer(e: Env, id: u32) -> Result<i128, Error> {
        let mut o = offer(&e, id)?;
        o.lender.require_auth();
        let returned = o.available;
        if returned == 0 {
            return Err(Error::Funds);
        }
        o.available = 0;
        save(&e, &Key::Offer(id), &o);
        token::Client::new(&e, &config(&e).usdc).transfer(
            &e.current_contract_address(),
            &o.lender,
            &returned,
        );
        OfferCancelled { id, returned }.publish(&e);
        Ok(returned)
    }
    /// Fund the vault and open the loan. If the book refuses, nothing moves.
    /// The book asks for the operator inside `open`, so its signature is required
    /// here first. Without this the network cannot simulate the transaction.
    pub fn accept(e: Env, id: u32, vault: Address) -> Result<(), Error> {
        let c = config(&e);
        let me = e.current_contract_address();
        let book = BookClient::new(&e, &c.book);
        let spec = book.get_vault(&vault);
        spec.borrower.require_auth();
        c.operator.require_auth();
        let mut o = offer(&e, id)?;
        if spec.lender != me || spec.borrower == o.lender {
            return Err(Error::Invalid);
        }
        if e.ledger().timestamp() >= o.expires {
            return Err(Error::Expired);
        }
        if spec.principal > o.available {
            return Err(Error::Funds);
        }
        let value = mul(spec.face, book.get_series(&spec.series).quote.price)? / SCALE;
        if mul(spec.principal, 10000)? > mul(value, o.max_ltv_bps as i128)? {
            return Err(Error::Ltv);
        }
        o.available -= spec.principal;
        save(&e, &Key::Offer(id), &o);
        let p = Position {
            offer: id,
            lender: o.lender,
            principal: spec.principal,
            withdrawn: false,
        };
        save(&e, &Key::Position(vault.clone()), &p);
        // Same 0.3% the book already discounts from the disbursement.
        let fee = mul(spec.principal, 30)? / 10000;
        let usdc = token::Client::new(&e, &c.usdc);
        usdc.transfer(&me, &vault, &(spec.principal - fee));
        if fee > 0 {
            usdc.transfer(&me, &c.treasury, &fee);
        }
        // The book rejects a vault that already has a loan, which undoes all of the above.
        book.open(&vault, &spec.series, &spec.borrower, &me, &spec.face, &spec.principal);
        Accepted { vault, position: p }.publish(&e);
        Ok(())
    }
    /// Pay the lender what the book collected for this loan. Anyone may call it;
    /// the money only goes to the lender.
    pub fn withdraw(e: Env, vault: Address) -> Result<i128, Error> {
        let c = config(&e);
        let me = e.current_contract_address();
        let mut p = position(&e, &vault)?;
        if p.withdrawn {
            return Err(Error::Withdrawn);
        }
        let book = BookClient::new(&e, &c.book);
        let view = book.get_loan(&vault);
        // WrittenOff pays in bonds, not USDC; use `withdraw_bonds` for that path.
        if view.loan.status != Status::Repaid && view.loan.status != Status::Liquidated {
            return Err(Error::NotSettled);
        }
        let amount = view.debt.checked_sub(view.loan.loss).ok_or(Error::Overflow)?;
        p.withdrawn = true;
        save(&e, &Key::Position(vault.clone()), &p);
        if book.claimable(&me) > 0 {
            book.claim(&me);
        }
        if amount > 0 {
            token::Client::new(&e, &c.usdc).transfer(&me, &p.lender, &amount);
        }
        Withdrawn { vault, amount }.publish(&e);
        Ok(amount)
    }
    /// Deliver the bonds recovered for a written-off loan to that position's lender.
    /// Anyone may call it; if the delivery vault still holds the bonds, it collects
    /// them first. Transfer failures roll back state so the call can be retried once
    /// the issuer authorizes the recipient(s).
    pub fn withdraw_bonds(e: Env, vault: Address) -> Result<i128, Error> {
        let c = config(&e);
        let me = e.current_contract_address();
        let mut p = position(&e, &vault)?;
        if p.withdrawn {
            return Err(Error::Withdrawn);
        }
        let book = BookClient::new(&e, &c.book);
        let view = book.get_loan(&vault);
        if view.loan.status != Status::WrittenOff {
            return Err(Error::NotSettled);
        }
        if !view.loan.collateral.known || view.loan.collateral.balance < 0 {
            return Err(Error::Invalid);
        }
        let amount = view.loan.collateral.balance;
        let asset = book.get_series(&view.loan.asset).token;
        p.withdrawn = true;
        save(&e, &Key::Position(vault.clone()), &p);
        if amount > 0 {
            let bond = token::Client::new(&e, &asset);
            let delivery = book.get_vault(&vault).delivery;
            if bond.balance(&delivery) > 0
                && !matches!(VaultClient::new(&e, &delivery).try_collect_bonds(), Ok(Ok(())))
            {
                return Err(Error::Transfer);
            }
            if !matches!(bond.try_transfer(&me, &p.lender, &amount), Ok(Ok(()))) {
                return Err(Error::Transfer);
            }
        }
        BondsWithdrawn { vault, asset, amount }.publish(&e);
        Ok(amount)
    }
}
#[cfg(test)]
mod test;
