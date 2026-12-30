//! Protected linear inventories, ADR 0005.
//!
//! A [`Token`] is the authority over one lot. It cannot be cloned or built
//! outside this module, and only [`Ledger::issue`] creates lots, so every unit
//! is disposed of once or returned at [`Ledger::close`].
//!
//! Every operation that takes a token consumes it. A fault aborts the world, so
//! nothing is handed back on failure.

use crate::fault::{Fault, Run};
use crate::value::Val;
use omen_diag::{Code, Phase};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// A lot within a lineage. Splitting and merging extend the path.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LotId {
    pub ledger: Arc<str>,
    pub asset: Arc<str>,
    pub lot: Arc<str>,
    pub path: Vec<u32>,
}

impl LotId {
    fn child(&self, step: u32) -> LotId {
        let mut child = self.clone();
        child.path.push(step);
        child
    }
}

/// An opening lot as a snapshot describes it. Holding one grants nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct Description {
    pub ledger: Arc<str>,
    pub asset: Arc<str>,
    pub lot: Arc<str>,
    pub quantity: i64,
    /// Currency subunits.
    pub basis: i64,
    pub attributes: Vec<(Arc<str>, Val)>,
}

/// The readable fields of a lot.
#[derive(Clone, Debug, PartialEq)]
pub struct Metadata {
    pub id: LotId,
    pub quantity: i64,
    /// Currency subunits.
    pub basis: i64,
    /// Sorted by name.
    pub attributes: Vec<(Arc<str>, Val)>,
    /// The issued lots this one holds units of, sorted.
    pub origins: Vec<Arc<str>>,
}

#[derive(Debug)]
pub struct Token {
    /// The ledger that issued it.
    owner: Arc<()>,
    data: Metadata,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Amount {
    quantity: i128,
    basis: i128,
}

impl Amount {
    fn add(&mut self, quantity: i64, basis: i64) {
        self.quantity += i128::from(quantity);
        self.basis += i128::from(basis);
    }
}

/// Totals of one asset in one ledger.
#[derive(Default)]
struct Account {
    issued: Amount,
    disposed: Amount,
}

type Book = (Arc<str>, Arc<str>);

/// The inventory of one hypothetical execution. A replay starts a new one.
pub struct Ledger {
    world: i64,
    brand: Arc<()>,
    snapshots: BTreeSet<String>,
    lots: BTreeSet<LotId>,
    accounts: BTreeMap<Book, Account>,
}

fn data(message: &str) -> Box<Fault> {
    Fault::new(Code::EData, Phase::Data, message)
}

fn linear(message: &str) -> Box<Fault> {
    Fault::new(Code::ELinear, Phase::Vm, message)
}

/// Kinds of sort key, which do not mix.
fn kind(key: &Val) -> Option<u8> {
    match key {
        Val::Num(_) => Some(0),
        Val::Date(_) => Some(1),
        Val::Str(_) => Some(2),
        _ => None,
    }
}

fn order(a: &Val, b: &Val) -> Ordering {
    match (a, b) {
        (Val::Num(a), Val::Num(b)) => a.order(*b),
        (Val::Date(a), Val::Date(b)) => a.cmp(b),
        (Val::Str(a), Val::Str(b)) => a.cmp(b),
        _ => Ordering::Equal,
    }
}

impl Ledger {
    pub fn new(world: i64) -> Ledger {
        Ledger {
            world,
            brand: Arc::new(()),
            snapshots: BTreeSet::new(),
            lots: BTreeSet::new(),
            accounts: BTreeMap::new(),
        }
    }

    pub fn world(&self) -> i64 {
        self.world
    }

    /// Materializes a snapshot's opening lots, once. `snapshot` identifies the
    /// data, not the hook that read it. Nothing is issued if any lot is bad.
    pub fn issue(&mut self, snapshot: &str, lots: &[Description]) -> Run<Vec<Token>> {
        if self.snapshots.contains(snapshot) {
            return Err(data("A snapshot's inventory is issued once.")
                .context("snapshot", snapshot)
                .context("world", self.world));
        }
        let mut seen = BTreeSet::new();
        let mut tokens = Vec::with_capacity(lots.len());
        for lot in lots {
            let refused = |message| {
                data(message)
                    .context("snapshot", snapshot)
                    .context("ledger", &lot.ledger)
                    .context("asset", &lot.asset)
                    .context("lot", &lot.lot)
            };
            let id = LotId {
                ledger: lot.ledger.clone(),
                asset: lot.asset.clone(),
                lot: lot.lot.clone(),
                path: Vec::new(),
            };
            if self.lots.contains(&id) || !seen.insert(id.clone()) {
                return Err(refused("A lot is issued once."));
            }
            if lot.quantity <= 0 || lot.basis < 0 {
                return Err(refused("A lot has a positive quantity and a nonnegative basis."));
            }
            let mut attributes = lot.attributes.clone();
            attributes.sort_by(|a, b| a.0.cmp(&b.0));
            if attributes.windows(2).any(|w| w[0].0 == w[1].0) {
                return Err(refused("A lot names an attribute twice."));
            }
            let origins = vec![lot.lot.clone()];
            let metadata =
                Metadata { id, quantity: lot.quantity, basis: lot.basis, attributes, origins };
            tokens.push(self.token(metadata));
        }
        self.snapshots.insert(snapshot.into());
        self.lots.append(&mut seen);
        for token in &tokens {
            self.account(&token.data.id).issued.add(token.data.quantity, token.data.basis);
        }
        Ok(tokens)
    }

    fn token(&self, data: Metadata) -> Token {
        Token { owner: self.brand.clone(), data }
    }

    fn account(&mut self, id: &LotId) -> &mut Account {
        self.accounts.entry((id.ledger.clone(), id.asset.clone())).or_default()
    }

    fn own(&self, token: &Token) -> Run<()> {
        if Arc::ptr_eq(&self.brand, &token.owner) {
            Ok(())
        } else {
            Err(linear("A lot belongs to another execution.")
                .context("lot", &token.data.id.lot)
                .context("world", self.world))
        }
    }

    pub fn peek(&self, token: &Token) -> Metadata {
        token.data.clone()
    }

    /// Parts of `first` units and the rest. The first takes the floor of its
    /// share of the basis.
    pub fn split(&mut self, token: Token, first: i64) -> Run<(Token, Token)> {
        self.own(&token)?;
        let whole = token.data;
        if first <= 0 || first >= whole.quantity {
            return Err(Fault::numeric("A split takes some units and leaves some.")
                .context("predicate", "0 < first < quantity")
                .context("first", first)
                .context("quantity", whole.quantity));
        }
        // At most `basis`, so it fits.
        let share = i128::from(whole.basis) * i128::from(first) / i128::from(whole.quantity);
        let part = |step, quantity, basis| {
            let id = whole.id.child(step);
            self.token(Metadata { id, quantity, basis, ..whole.clone() })
        };
        let share = share as i64;
        Ok((part(0, first, share), part(1, whole.quantity - first, whole.basis - share)))
    }

    /// One lot holding both, named as a child of the first.
    pub fn merge(&mut self, a: Token, b: Token) -> Run<Token> {
        self.own(&a)?;
        self.own(&b)?;
        let (a, b) = (a.data, b.data);
        if (&a.id.ledger, &a.id.asset) != (&b.id.ledger, &b.id.asset)
            || a.attributes != b.attributes
        {
            return Err(linear("Only lots of one asset with equal attributes merge.")
                .context("first", &a.id.lot)
                .context("second", &b.id.lot));
        }
        let sum = |x: i64, y: i64| {
            x.checked_add(y).ok_or_else(|| {
                Fault::numeric("A merged lot left the signed 64-bit range.")
                    .context("operation", "merge")
            })
        };
        let mut origins = a.origins;
        origins.extend(b.origins);
        origins.sort();
        origins.dedup();
        Ok(self.token(Metadata {
            // `a` is consumed, so it has no other child.
            id: a.id.child(2),
            quantity: sum(a.quantity, b.quantity)?,
            basis: sum(a.basis, b.basis)?,
            attributes: a.attributes,
            origins,
        }))
    }

    /// The same lots in ascending order of `key`, ties broken by lot ID.
    pub fn sort_by(
        &mut self,
        tokens: Vec<Token>,
        key: impl Fn(&Metadata) -> Run<Val>,
    ) -> Run<Vec<Token>> {
        let mut keyed = Vec::with_capacity(tokens.len());
        for token in tokens {
            self.own(&token)?;
            keyed.push((key(&token.data)?, token));
        }
        let first = keyed.first().and_then(|(k, _)| kind(k));
        if keyed.iter().any(|(k, _)| kind(k).is_none() || kind(k) != first) {
            return Err(Fault::internal("sort keys are numbers, dates or strings of one kind"));
        }
        keyed.sort_by(|(a, x), (b, y)| order(a, b).then_with(|| x.data.id.cmp(&y.data.id)));
        Ok(keyed.into_iter().map(|(_, token)| token).collect())
    }

    /// The chosen lot and the remainder in order, or everything on a miss.
    pub fn take(&mut self, mut tokens: Vec<Token>, id: &LotId) -> (Option<Token>, Vec<Token>) {
        let found = tokens.iter().position(|t| t.data.id == *id);
        (found.map(|index| tokens.remove(index)), tokens)
    }

    /// Ends a lot and records it. Returns its quantity and basis.
    pub fn dispose(&mut self, token: Token) -> Run<(i64, i64)> {
        self.own(&token)?;
        let data = token.data;
        self.account(&data.id).disposed.add(data.quantity, data.basis);
        Ok((data.quantity, data.basis))
    }

    /// Ends the execution. Per asset, what was issued must equal what was
    /// disposed of plus what remains.
    pub fn close(self, remaining: Vec<Token>) -> Run<()> {
        let mut closing: BTreeMap<Book, Amount> = BTreeMap::new();
        for token in remaining {
            self.own(&token)?;
            let data = token.data;
            let book = (data.id.ledger, data.id.asset);
            closing.entry(book).or_default().add(data.quantity, data.basis);
        }
        for (book, account) in &self.accounts {
            let held = closing.get(book).copied().unwrap_or_default();
            let accounted = Amount {
                quantity: account.disposed.quantity + held.quantity,
                basis: account.disposed.basis + held.basis,
            };
            if accounted != account.issued {
                return Err(linear("Issued units are unaccounted for.")
                    .context("ledger", &book.0)
                    .context("asset", &book.1)
                    .context("issued", account.issued.quantity)
                    .context("accounted", accounted.quantity)
                    .context("world", self.world));
            }
        }
        Ok(())
    }
}
