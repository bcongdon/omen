//! Two-coordinate epochs over partially ordered dates.

use crate::constant::show_date;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Base {
    /// 1970-01-01, so that literal dates are offsets.
    Zero,
    /// The run date.
    Now,
    /// An index into [`Clock::symbols`].
    Sym(u32),
}

/// A date: a base and a number of days.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Term {
    pub base: Base,
    pub days: i64,
}

impl Term {
    pub const NOW: Term = Term { base: Base::Now, days: 0 };

    pub fn date(days: i64) -> Term {
        Term { base: Base::Zero, days }
    }

    pub fn shift(self, days: i64) -> Option<Term> {
        Some(Term { days: self.days.checked_add(days)?, ..self })
    }
}

/// Least time by which something is settled: the join of its atoms. No atoms
/// means always. `hidden` means never.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Time {
    pub hidden: bool,
    pub atoms: BTreeSet<Term>,
}

impl Time {
    pub fn hidden() -> Time {
        Time { hidden: true, atoms: BTreeSet::new() }
    }

    pub fn at(term: Term) -> Time {
        Time { hidden: false, atoms: BTreeSet::from([term]) }
    }

    pub fn join(&mut self, other: &Time) {
        self.hidden |= other.hidden;
        self.atoms.extend(&other.atoms);
        // Only the last literal date matters.
        let literal: Vec<Term> =
            self.atoms.iter().filter(|t| t.base == Base::Zero).copied().collect();
        for earlier in literal.iter().rev().skip(1) {
            self.atoms.remove(earlier);
        }
    }

    /// Replaces the atoms that `map` answers for.
    pub fn substitute(&mut self, map: impl Fn(Term) -> Option<Term>) {
        for atom in std::mem::take(&mut self.atoms) {
            self.join(&Time::at(map(atom).unwrap_or(atom)));
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Origin {
    /// A formal parameter in a definition checked on its own. Callers settle it.
    Param,
    Loop,
    /// A date this analysis cannot follow.
    Opaque,
    /// When the hole with this index has happened, or is public.
    Hole {
        index: u32,
        public: bool,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct Symbol {
    pub name: String,
    pub origin: Origin,
    pub lo: Option<Term>,
    pub hi: Option<Term>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Order {
    Proved,
    /// Depends on a caller's argument.
    Deferred,
    Unproved,
}

#[derive(Clone, Default)]
pub(crate) struct Clock {
    pub symbols: Vec<Symbol>,
    /// Bounds on the run date from `require`.
    pub now_lo: Option<i64>,
    pub now_hi: Option<i64>,
    /// Orders implied by enclosing branches: the first is no later.
    pub facts: Vec<(Term, Term)>,
}

impl Clock {
    pub fn symbol(&mut self, symbol: Symbol) -> Term {
        self.symbols.push(symbol);
        Term { base: Base::Sym(self.symbols.len() as u32 - 1), days: 0 }
    }

    pub fn opaque(&mut self) -> Term {
        self.symbol(Symbol {
            name: "a computed date".into(),
            origin: Origin::Opaque,
            lo: None,
            hi: None,
        })
    }

    /// The hole a date belongs to, and whether it is about being public.
    pub fn hole(&self, term: Term) -> Option<(u32, bool)> {
        let Base::Sym(id) = term.base else { return None };
        match self.symbols[id as usize].origin {
            Origin::Hole { index, public } => Some((index, public)),
            _ => None,
        }
    }

    fn bounds(&self, base: Base) -> (Option<Term>, Option<Term>) {
        match base {
            Base::Zero => (None, None),
            Base::Now => (self.now_lo.map(Term::date), self.now_hi.map(Term::date)),
            Base::Sym(id) => {
                let symbol = &self.symbols[id as usize];
                (symbol.lo, symbol.hi)
            }
        }
    }

    /// Proves `a <= b` from equal bases, declared bounds and branch facts.
    pub fn no_later(&self, a: Term, b: Term) -> bool {
        self.prove(a, b, 6)
    }

    fn prove(&self, a: Term, b: Term, fuel: u32) -> bool {
        if a.base == b.base {
            return a.days <= b.days;
        }
        let Some(fuel) = fuel.checked_sub(1) else { return false };
        let above = self.bounds(a.base).1.and_then(|hi| hi.shift(a.days));
        if above.is_some_and(|hi| self.prove(hi, b, fuel)) {
            return true;
        }
        let below = self.bounds(b.base).0.and_then(|lo| lo.shift(b.days));
        if below.is_some_and(|lo| self.prove(a, lo, fuel)) {
            return true;
        }
        self.facts.iter().any(|(x, y)| {
            // a <= x + k and x <= y give a <= y + k.
            x.base == a.base
                && y.base != a.base
                && y.shift(a.days - x.days).is_some_and(|y| self.prove(y, b, fuel))
        })
    }

    pub fn by(&self, time: &Time, limit: Term) -> Order {
        if time.hidden {
            return Order::Unproved;
        }
        let is_param = |t: Term| match t.base {
            Base::Sym(id) => {
                matches!(self.symbols[id as usize].origin, Origin::Param | Origin::Hole { .. })
            }
            _ => false,
        };
        let mut result = Order::Proved;
        for atom in &time.atoms {
            if self.no_later(*atom, limit) {
                continue;
            }
            if is_param(*atom) || is_param(limit) {
                result = Order::Deferred;
            } else {
                return Order::Unproved;
            }
        }
        result
    }

    pub fn show_term(&self, term: Term) -> String {
        let name = match term.base {
            Base::Zero => return show_date(term.days),
            Base::Now => "now",
            Base::Sym(id) => &self.symbols[id as usize].name,
        };
        match term.days {
            0 => name.to_string(),
            n if n > 0 => format!("{name} + {n} days"),
            n => format!("{name} - {} days", -n),
        }
    }

    pub fn show(&self, time: &Time) -> String {
        if time.hidden {
            return "hidden".into();
        }
        // A date that is provably no later than another adds nothing.
        let mut last: Vec<Term> = Vec::new();
        for atom in &time.atoms {
            if !last.iter().any(|t| self.no_later(*atom, *t)) {
                last.retain(|t| !self.no_later(*t, *atom));
                last.push(*atom);
            }
        }
        // Dates the analysis cannot follow all have the same name.
        let mut atoms: Vec<String> = Vec::new();
        for shown in last.into_iter().map(|t| self.show_term(t)) {
            if !atoms.contains(&shown) {
                atoms.push(shown);
            }
        }
        match atoms.len() {
            0 => "undated".into(),
            1 => atoms[0].clone(),
            _ => format!("the latest of {}", atoms.join(", ")),
        }
    }

    /// One date when both coordinates agree, otherwise both.
    pub fn show_epoch(&self, phys: &Time, public: &Time) -> String {
        let (phys, public) = (self.show(phys), self.show(public));
        match (phys.as_str(), public.as_str()) {
            ("undated", "undated") => "static".into(),
            ("undated", "hidden") => "undated; hidden".into(),
            ("undated", _) => format!("undated; public {public}"),
            _ if phys == public => phys,
            (_, "hidden") => format!("occurs {phys}; hidden"),
            _ => format!("occurs {phys}; public {public}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_needs_a_proof() {
        let mut clock = Clock::default();
        let (jan, jun) = (Term::date(21_915), Term::date(22_065));
        assert!(clock.no_later(jan, jun) && !clock.no_later(jun, jan));
        assert!(!clock.no_later(Term::NOW, jun) && !clock.no_later(jun, Term::NOW));
        clock.now_hi = Some(21_915);
        assert!(clock.no_later(Term::NOW, jan) && clock.no_later(Term::NOW, jun));
        let day = clock.symbol(Symbol {
            name: "day".into(),
            origin: Origin::Loop,
            lo: Some(jan),
            hi: Some(jun),
        });
        assert!(clock.no_later(Term::NOW, day) && clock.no_later(day, jun));
        assert!(!clock.no_later(day.shift(1).unwrap(), jun) && !clock.no_later(day, jan));
        let other = clock.opaque();
        assert!(!clock.no_later(other, jun));
        clock.facts.push((other, day));
        assert!(clock.no_later(other, jun));
    }

    #[test]
    fn hidden_is_never_public() {
        let clock = Clock::default();
        let mut time = Time::at(Term::date(3));
        time.join(&Time::at(Term::date(5)));
        assert_eq!(time, Time::at(Term::date(5)));
        assert_eq!(clock.by(&time, Term::date(5)), Order::Proved);
        time.join(&Time::hidden());
        assert_eq!(clock.by(&time, Term::date(9)), Order::Unproved);
    }
}
