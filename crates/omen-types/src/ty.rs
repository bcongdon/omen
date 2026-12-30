//! Base types and normalized units.

use omen_hir::Builtin;
use omen_hir::hir::{Program, SymbolId};
use std::collections::BTreeMap;

/// Scalar domain of a number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dom {
    /// Follows the query: exact in `check exact`, binary64 in simulation.
    Any,
    Rat,
    Real,
}

impl Dom {
    /// `None` when exact and binary64 values would mix.
    pub fn join(self, other: Dom) -> Option<Dom> {
        match (self, other) {
            (Dom::Any, d) | (d, Dom::Any) => Some(d),
            (a, b) => (a == b).then_some(a),
        }
    }
}

/// Nominal unit atoms. Tax and price bases never convert implicitly. Units of
/// one dimension, such as `Days` and `Weeks`, are different atoms related by
/// [`crate::env::Env::base`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Unit {
    Usd,
    PreTax(Money),
    AfterTax(Money),
    RealUsd(u32),
    Seconds,
    Minutes,
    Hours,
    Days,
    Weeks,
    Month,
    Year,
    /// A base or scaled unit that the program declares.
    Declared(SymbolId),
}

/// What a tax basis is about: a unit that stands alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Money {
    Usd,
    Declared(SymbolId),
}

impl Money {
    pub fn unit(self) -> Unit {
        match self {
            Money::Usd => Unit::Usd,
            Money::Declared(id) => Unit::Declared(id),
        }
    }
}

impl Unit {
    pub fn name(self, program: &Program) -> String {
        match self {
            Unit::Usd => "USD".into(),
            Unit::PreTax(money) => format!("PreTax<{}>", money.unit().name(program)),
            Unit::AfterTax(money) => format!("AfterTax<{}>", money.unit().name(program)),
            Unit::RealUsd(year) => format!("RealUSD<{year}>"),
            Unit::Seconds => "Seconds".into(),
            Unit::Minutes => "Minutes".into(),
            Unit::Hours => "Hours".into(),
            Unit::Days => "Days".into(),
            Unit::Weeks => "Weeks".into(),
            Unit::Month => "Month".into(),
            Unit::Year => "Year".into(),
            Unit::Declared(id) => program.unit_name(id).into(),
        }
    }

    pub fn of(builtin: Builtin) -> Option<Unit> {
        Some(match builtin.name() {
            "USD" => Unit::Usd,
            "Seconds" => Unit::Seconds,
            "Minutes" => Unit::Minutes,
            "Hours" => Unit::Hours,
            "Days" | "Duration" => Unit::Days,
            "Weeks" => Unit::Weeks,
            "Month" => Unit::Month,
            "Year" => Unit::Year,
            _ => return None,
        })
    }
}

/// Integer exponents of each atom. Zero exponents are never stored.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Dim(BTreeMap<Unit, i32>);

impl Dim {
    pub fn of(unit: Unit) -> Dim {
        Dim(BTreeMap::from([(unit, 1)]))
    }

    pub fn is_none(&self) -> bool {
        self.0.is_empty()
    }

    /// `self * other^power`.
    pub fn times(&self, other: &Dim, power: i32) -> Dim {
        let mut result = self.0.clone();
        for (unit, exponent) in &other.0 {
            let entry = result.entry(*unit).or_insert(0);
            *entry = entry.saturating_add(exponent.saturating_mul(power));
            if *entry == 0 {
                result.remove(unit);
            }
        }
        Dim(result)
    }

    pub fn exponents(&self) -> impl Iterator<Item = (Unit, i32)> + '_ {
        self.0.iter().map(|(u, e)| (*u, *e))
    }

    pub fn power(&self, unit: Unit) -> i32 {
        self.0.get(&unit).copied().unwrap_or(0)
    }

    /// Canonical text such as `USD/Share`. A plain number is `1`. Declared units
    /// follow the prelude's in the order of their names, not of declaration.
    pub fn show(&self, program: &Program) -> String {
        let declared = |unit: &Unit| match unit {
            Unit::Declared(_) => unit.name(program),
            _ => String::new(),
        };
        let mut all: Vec<(Unit, i32)> = self.exponents().collect();
        all.sort_by_cached_key(|(unit, _)| declared(unit));
        let repeat = |unit: Unit, n: i32| vec![unit.name(program); n.unsigned_abs() as usize];
        let (above, below): (Vec<_>, Vec<_>) = all.into_iter().partition(|(_, e)| *e > 0);
        let above: Vec<String> = above.into_iter().flat_map(|(u, e)| repeat(u, e)).collect();
        let below: Vec<String> = below.into_iter().flat_map(|(u, e)| repeat(u, e)).collect();
        let mut text = if above.is_empty() { "1".to_string() } else { above.join("*") };
        for unit in below {
            text.push('/');
            text += &unit;
        }
        text
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    /// Already reported.
    Error,
    /// Not determined yet, as in the element type of `[]`.
    Hole,
    Unit,
    Bool,
    Int,
    Str,
    Date,
    Weekday,
    /// When a draw happens and becomes public.
    Event,
    Num(Dom, Dim),
    Prob(Dom),
    /// A `where` type, by its declaration, over its base.
    Refined(SymbolId, Box<Ty>),
    List(Box<Ty>),
    Map(Box<Ty>, Box<Ty>),
    Vec(Box<Ty>, u32),
    Simplex(u32),
    Option(Box<Ty>),
    By(Box<Ty>, Box<Ty>),
    Dist(Box<Ty>),
    Series(Box<Ty>),
    Record(Box<Ty>),
    Tuple(Vec<Ty>),
    /// A struct or enum.
    Nominal(SymbolId),
    /// The readable fields of a linear struct, as an unrestricted record.
    Peek(SymbolId),
    /// One value per member of a scenario enum.
    Strata(SymbolId, Box<Ty>),
    /// A comparison of candidate policies.
    Study(Study),
    /// One result per candidate of a policy.
    ByPolicy(SymbolId, Box<Ty>),
    /// One candidate table of a policy whose view is not `Unit`.
    Table(SymbolId),
    /// Terminal assertions have no value.
    Assertion,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Study {
    pub policy: SymbolId,
    pub rule: Builtin,
    pub outcome: Dim,
    pub dom: Dom,
}

impl Ty {
    pub fn plain(dom: Dom) -> Ty {
        Ty::Num(dom, Dim::default())
    }

    pub fn quantity(unit: Unit) -> Ty {
        Ty::Num(Dom::Any, Dim::of(unit))
    }

    pub fn list(item: Ty) -> Ty {
        Ty::List(Box::new(item))
    }

    pub fn option(item: Ty) -> Ty {
        Ty::Option(Box::new(item))
    }

    pub fn dist(item: Ty) -> Ty {
        Ty::Dist(Box::new(item))
    }

    pub fn is_error(&self) -> bool {
        *self == Ty::Error
    }

    /// Removes refinements at the top: `Prob` is a plain number.
    pub fn base(&self) -> Ty {
        match self {
            Ty::Prob(dom) => Ty::plain(*dom),
            Ty::Refined(_, base) => base.base(),
            other => other.clone(),
        }
    }

    /// Domain and unit of a number, including `Int` and refined numbers.
    pub fn number(&self) -> Option<(Dom, Dim)> {
        match self.base() {
            Ty::Int => Some((Dom::Any, Dim::default())),
            Ty::Num(dom, dim) => Some((dom, dim)),
            _ => None,
        }
    }

    fn children(&self) -> Vec<&Ty> {
        match self {
            Ty::Refined(_, a)
            | Ty::List(a)
            | Ty::Vec(a, _)
            | Ty::Option(a)
            | Ty::Dist(a)
            | Ty::Series(a)
            | Ty::Record(a)
            | Ty::Strata(_, a)
            | Ty::ByPolicy(_, a) => vec![a],
            Ty::Map(a, b) | Ty::By(a, b) => vec![a, b],
            Ty::Tuple(items) => items.iter().collect(),
            _ => Vec::new(),
        }
    }

    pub fn has(&self, test: &impl Fn(&Ty) -> bool) -> bool {
        test(self) || self.children().into_iter().any(|t| t.has(test))
    }

    pub fn show(&self, program: &Program) -> String {
        let name = |id: &SymbolId| {
            let symbol = program.symbol(*id);
            if symbol.module == program.entry { symbol.name.clone() } else { symbol.id.clone() }
        };
        self.print(program, &name)
    }

    /// Canonical schema text with nominal names qualified.
    pub fn schema(&self, program: &Program) -> String {
        self.print(program, &|id| program.symbol(*id).id.clone())
    }

    fn print(&self, program: &Program, name: &dyn Fn(&SymbolId) -> String) -> String {
        let p = |t: &Ty| t.print(program, name);
        match self {
            Ty::Error | Ty::Hole => "_".into(),
            Ty::Unit => "Unit".into(),
            Ty::Bool => "Bool".into(),
            Ty::Int => "Int".into(),
            Ty::Str => "String".into(),
            Ty::Date => "Date".into(),
            Ty::Weekday => "Weekday".into(),
            Ty::Event => "Event".into(),
            Ty::Num(dom, dim) => {
                let scalar = match dom {
                    Dom::Any => "Number",
                    Dom::Rat => "Rat",
                    Dom::Real => "Real",
                };
                match (dim.is_none(), dom) {
                    (true, _) => scalar.into(),
                    (false, Dom::Any) => dim.show(program),
                    (false, _) => format!("{scalar}*{}", dim.show(program)),
                }
            }
            Ty::Prob(_) => "Prob".into(),
            Ty::Refined(id, _) | Ty::Nominal(id) => name(id),
            Ty::List(a) => format!("List<{}>", p(a)),
            Ty::Map(a, b) => format!("Map<{}, {}>", p(a), p(b)),
            Ty::Vec(a, n) => format!("Vec<{}, {n}>", p(a)),
            Ty::Simplex(n) => format!("Simplex<{n}>"),
            Ty::Option(a) => format!("Option<{}>", p(a)),
            Ty::By(a, b) => format!("By<{}, {}>", p(a), p(b)),
            Ty::Dist(a) => format!("Dist<{}>", p(a)),
            Ty::Series(a) => format!("Series<{}>", p(a)),
            Ty::Record(a) => format!("Record<{}>", p(a)),
            Ty::Tuple(items) => {
                format!("({})", items.iter().map(p).collect::<Vec<_>>().join(", "))
            }
            Ty::Peek(id) => format!("readable fields of {}", name(id)),
            Ty::Strata(id, a) => format!("one {} per {}", p(a), name(id)),
            Ty::Study(study) => format!("comparison of {} policies", name(&study.policy)),
            Ty::ByPolicy(id, a) => format!("one {} per action of {}", p(a), name(id)),
            Ty::Table(id) => format!("{} table", name(id)),
            Ty::Assertion => "an assertion".into(),
        }
    }
}
