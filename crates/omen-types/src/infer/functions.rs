//! Types of the library functions of the prelude.

use super::Body;
use crate::constant::{Bound, Const, Interval, civil_from_days};
use crate::env::Info;
use crate::rational::Rational;
use crate::sources::written_integer;
use crate::ty::{Dim, Dom, Ty};
use omen_diag::{Code, Span};
use omen_hir::hir::{Expr, Usage};

/// Powers beyond this are not bounded statically.
const BOUNDED_POWER: i64 = 8;

/// The value of an exponent written in place.
fn literal_exponent(expr: &Expr, info: &Info) -> Option<i64> {
    let value = info.konst.as_ref().and_then(Const::number)?;
    written_integer(expr).then(|| value.to_i64())?
}

fn nonnegative() -> Interval {
    Interval { lo: Some(Bound { value: Rational::ZERO, closed: true }), hi: None }
}

/// The one integer an interval holds.
fn exactly(bounds: Interval) -> Option<i64> {
    bounds.lo.filter(|_| bounds.lo == bounds.hi)?.value.to_i64()
}

/// Number of first days of months from `from` to `to` inclusive.
fn firsts(from: i64, to: i64) -> i64 {
    // Months that began before a day, counted from year zero.
    let begun = |day: i64| {
        let (year, month, _) = civil_from_days(day);
        year * 12 + month
    };
    (begun(to) - begun(from - 1)).max(0)
}

fn halved(dim: &Dim) -> Option<Dim> {
    dim.exponents().try_fold(Dim::default(), |half, (unit, power)| {
        (power % 2 == 0).then(|| half.times(&Dim::of(unit), power / 2))
    })
}

impl Body<'_, '_> {
    /// A library function whose arity is already checked. `None` for other names.
    pub(super) fn library(
        &mut self,
        name: &str,
        args: &[Expr],
        span: Span,
        hint: Option<&Ty>,
    ) -> Option<Info> {
        Some(match name {
            "exp" | "ln" | "normal_cdf" | "normal_icdf" => self.transcendental(name, &args[0]),
            "sqrt" => self.square_root(&args[0]),
            "pow" => self.power(args, span),
            "abs" | "floor" | "ceil" | "round" => self.whole(name, &args[0]),
            "sum" => self.sum(&args[0], hint),
            "len" => {
                if self.items(&args[0], None).is_none() {
                    return Some(self.env.info(Ty::Error));
                }
                Info { iv: self.length(&args[0]), ..self.env.info(Ty::Int) }
            }
            "get" => {
                let want = match hint {
                    Some(Ty::Option(item)) => Some(Ty::list((**item).clone())),
                    _ => None,
                };
                let item = self.items(&args[0], want.as_ref());
                self.check(&args[1], &Ty::Int);
                self.env.info(item.map_or(Ty::Error, Ty::option))
            }
            "concat" => self.concat(args, hint),
            "window" => self.window(args, hint),
            "year" | "month" | "day" => self.calendar(name, &args[0]),
            "weekday" => {
                self.check(&args[0], &Ty::Date);
                self.env.info(Ty::Weekday)
            }
            "months" => {
                let from = self.check(&args[0], &Ty::Date);
                let to = self.check(&args[1], &Ty::Date);
                let len = match (from.konst, to.konst) {
                    (Some(Const::Date(from)), Some(Const::Date(to))) => {
                        Interval::exactly(Rational::int(firsts(from, to)))
                    }
                    _ => nonnegative(),
                };
                Info { len, ..self.env.info(Ty::list(Ty::Date)) }
            }
            "variance" | "stddev" => self.spread(name, &args[0]),
            _ => return None,
        })
    }

    /// A plain number of either domain, or `None` once reported.
    fn dimensionless(&mut self, expr: &Expr) -> Option<Info> {
        let info = self.infer(expr, None);
        match info.ty.number() {
            Some((_, dim)) if dim.is_none() => Some(info),
            _ if info.ty.is_error() => None,
            _ => {
                self.mismatch(&Ty::plain(Dom::Any), &info.ty, expr.span);
                None
            }
        }
    }

    fn undefined(&mut self, name: &str, what: &str, info: &Info, span: Span) -> Info {
        let known = info.iv.show();
        let message = format!("`{name}` needs {what}. This lies in {known}.");
        self.report(Code::ENumeric, span, message, "outside the domain", |d| {
            d.context("operation", name).context("interval", known.clone())
        })
    }

    fn transcendental(&mut self, name: &str, arg: &Expr) -> Info {
        let Some(x) = self.dimensionless(arg) else { return self.env.info(Ty::Error) };
        let zero = Interval::exactly(Rational::ZERO);
        let one = Interval::exactly(Rational::ONE);
        match name {
            "ln" if x.iv.below(zero, true) == Some(true) => {
                return self.undefined(name, "a positive number", &x, arg.span);
            }
            "normal_icdf"
                if x.iv.below(zero, true) == Some(true) || one.below(x.iv, true) == Some(true) =>
            {
                return self.undefined(name, "a probability inside (0, 1)", &x, arg.span);
            }
            _ => {}
        }
        let iv = match name {
            "exp" => {
                let lo = Some(Bound { value: Rational::ZERO, closed: false });
                Interval { lo, hi: None }
            }
            "normal_cdf" => Interval::unit(),
            _ => Interval::default(),
        };
        Info { iv, ..self.env.info(Ty::plain(Dom::Real)) }
    }

    fn square_root(&mut self, arg: &Expr) -> Info {
        let x = self.numeric(arg);
        let Some((_, dim)) = x.ty.number() else { return self.env.info(Ty::Error) };
        let Some(half) = halved(&dim) else {
            let shown = dim.show(self.env.hir);
            let message = format!("The square root of `{shown}` has no unit.");
            return self.report(Code::EUnit, arg.span, message, "an odd power", |d| {
                d.context("found", shown.clone())
                    .help("Every unit must appear an even number of times, as in `USD * USD`.")
            });
        };
        if x.iv.below(Interval::exactly(Rational::ZERO), false) == Some(true) {
            return self.undefined("sqrt", "a nonnegative number", &x, arg.span);
        }
        Info { iv: nonnegative(), ..self.env.info(Ty::Num(Dom::Real, half)) }
    }

    fn power(&mut self, args: &[Expr], span: Span) -> Info {
        let (Some(x), Some(y)) = (self.dimensionless(&args[0]), self.dimensionless(&args[1]))
        else {
            return self.env.info(Ty::Error);
        };
        match literal_exponent(&args[1], &y) {
            Some(n) => self.integer_power(x, n, args, span),
            None => self.real_power(&x, &y, args[0].span),
        }
    }

    /// Exact values stay exact.
    fn integer_power(&mut self, x: Info, n: i64, args: &[Expr], span: Span) -> Info {
        let zero = Interval::exactly(Rational::ZERO);
        if n < 0 && x.iv == zero {
            return self.undefined("pow", "a nonzero base here", &x, args[0].span);
        }
        let ty = match x.ty.base() {
            Ty::Int if n >= 0 => Ty::Int,
            Ty::Num(dom, _) => Ty::Num(dom, Dim::default()),
            _ => Ty::plain(Dom::Any),
        };
        let value = x.konst.as_ref().and_then(Const::number).map(|v| v.powi(n));
        let overflow = matches!(value, Some(None))
            || ty == Ty::Int && matches!(value, Some(Some(v)) if v.to_i64().is_none());
        if overflow {
            let message = "This constant arithmetic overflows.";
            return self.fail(Code::ENumeric, span, message, "out of range");
        }
        let mut iv = Interval::default();
        if n.unsigned_abs() <= BOUNDED_POWER as u64 {
            let one = Interval::exactly(Rational::ONE);
            iv = (0..n.unsigned_abs()).fold(one, |all, _| all.mul(x.iv));
            if n % 2 == 0 {
                iv = iv.meet(nonnegative());
            }
            if n < 0 {
                iv = Interval::exactly(Rational::ONE).div(iv);
            }
        }
        let konst = value.flatten().map(Const::Num);
        Info { konst, iv, integral: x.integral && n >= 0, ..self.env.info(ty) }
    }

    fn real_power(&mut self, x: &Info, y: &Info, span: Span) -> Info {
        let zero = Interval::exactly(Rational::ZERO);
        let exponent = y.konst.as_ref().and_then(Const::number);
        let negative = x.iv.below(zero, false) == Some(true);
        if negative && exponent.is_some_and(|e| !e.is_integer()) {
            return self.undefined("pow", "a nonnegative base for this exponent", x, span);
        }
        if x.iv == zero && y.iv.below(zero, false) == Some(true) {
            return self.undefined("pow", "a nonzero base here", x, span);
        }
        let positive = zero.below(x.iv, false) == Some(true);
        let iv = if positive { nonnegative() } else { Interval::default() };
        Info { iv, ..self.env.info(Ty::plain(Dom::Real)) }
    }

    /// `abs` keeps the type. The others give `Int` for a plain number and keep
    /// the unit otherwise.
    fn whole(&mut self, name: &str, arg: &Expr) -> Info {
        let x = self.numeric(arg);
        let Some((dom, dim)) = x.ty.number() else { return self.env.info(Ty::Error) };
        let apply: fn(Rational) -> Rational = match name {
            "abs" => Rational::abs,
            "floor" => Rational::floor,
            "ceil" => Rational::ceil,
            _ => Rational::round,
        };
        let konst = x.konst.as_ref().and_then(Const::number).map(|v| Const::Num(apply(v)));
        if name == "abs" {
            let ty = x.ty.base();
            return Info { konst, iv: x.iv.abs(), integral: x.integral, ..self.env.info(ty) };
        }
        let ty = if dim.is_none() { Ty::Int } else { Ty::Num(dom, dim) };
        Info { konst, iv: x.iv.step(apply), integral: true, ..self.env.info(ty) }
    }

    /// The element type of a list of unrestricted values.
    fn items(&mut self, arg: &Expr, hint: Option<&Ty>) -> Option<Ty> {
        let info = self.infer(arg, hint);
        match &info.ty {
            Ty::List(item) => self.unrestricted(item, arg.span).then(|| (**item).clone()),
            Ty::Error => None,
            Ty::Series(_) => {
                let message = "A `Series` is read as of a date, so later revisions stay unseen.";
                self.report(Code::EType, arg.span, message, "not a list yet", |d| {
                    d.help("Cut it first: `as_of_cut(Log, now)` gives a list of records.")
                });
                None
            }
            other => {
                self.mismatch(&Ty::list(Ty::Hole), other, arg.span);
                None
            }
        }
    }

    pub(super) fn unrestricted(&mut self, item: &Ty, span: Span) -> bool {
        if self.env.usage(item) == Usage::Unrestricted {
            return true;
        }
        let shown = self.show(item);
        let message = format!("A list of `{shown}` is used only by `fold`.");
        self.fail(Code::ELinear, span, message, "holds resources");
        false
    }

    /// Bounds on the number of items of a list already inferred.
    fn length(&self, list: &Expr) -> Interval {
        let info = self.infos[list.site.0 as usize].as_ref();
        nonnegative().meet(info.map_or(Interval::default(), |i| i.len))
    }

    /// Positions of a list with these many items.
    fn within_length(length: Interval) -> Interval {
        let last = length.add(Interval::exactly(Rational::int(-1)));
        Interval { hi: last.hi, ..nonnegative() }
    }

    /// `list[index]`, which needs a proof that the index is inside.
    pub(super) fn index(&mut self, args: &[Expr]) -> Info {
        let item = self.items(&args[0], None);
        let index = self.check(&args[1], &Ty::Int);
        let Some(item) = item.filter(|_| !index.ty.is_error()) else {
            return self.env.info(Ty::Error);
        };
        let list = self.infos[args[0].site.0 as usize].clone().expect("just inferred");
        let length = self.length(&args[0]);
        let zero = Interval::exactly(Rational::ZERO);
        let named = list.list.is_some() && list.list == index.within;
        let inside = match (zero.below(index.iv, true), index.iv.below(length, false)) {
            _ if named => Some(true),
            (Some(true), Some(true)) => Some(true),
            (Some(false), _) | (_, Some(false)) => Some(false),
            _ => None,
        };
        if inside == Some(true) {
            let mut info = self.env.info(item);
            if let Some(Const::List(items)) = &list.konst {
                let at = index.konst.as_ref().and_then(Const::number).and_then(Rational::to_i64);
                info.konst = at.and_then(|at| items.get(at as usize)).cloned();
                // Bounds of the rows the index can reach.
                let reached = items.iter().enumerate().filter(|(i, _)| {
                    let at = Interval::exactly(Rational::int(*i as i64));
                    at.below(index.iv, false) != Some(true)
                        && index.iv.below(at, false) != Some(true)
                });
                let bounds = reached.map(|(_, v)| v.number().map(Interval::exactly));
                let bounds: Option<Vec<Interval>> = bounds.collect();
                if let Some(bounds) = bounds.and_then(|b| b.into_iter().reduce(Interval::hull)) {
                    info.iv = info.iv.meet(bounds);
                }
            }
            return info;
        }
        let known = index.iv.show();
        let size = match exactly(length) {
            Some(1) => "1 item".to_string(),
            Some(n) => format!("{n} items"),
            None => "a length known only when it runs".to_string(),
        };
        let start = match inside {
            Some(false) => "This index is outside the list.",
            _ => "Cannot prove that this index is inside the list.",
        };
        let message = format!("{start} It lies in {known}, and the list has {size}.");
        self.report(Code::ERefinement, args[1].span, message, "not proved in bounds", |d| {
            d.context("interval", known.clone())
                .context("length", size.clone())
                .context("predicate", "0 <= self && self < len(list)")
                .help("Use `get(xs, i)`, which gives `None` outside the list.")
                .help("A draw from `UniformIndex(xs)` or `WeightedIndex(xs, w)` is always inside `xs`.")
        })
    }

    /// `UniformIndex(xs)` and `WeightedIndex(xs, w)`: laws over positions.
    pub(super) fn positions(&mut self, args: &[Expr]) -> Info {
        let item = self.items(&args[0], None);
        let length = self.length(&args[0]);
        let exact = exactly(length);
        let mut fine = item.is_some();
        if let Some(weights) = args.get(1) {
            let found = match exact {
                Some(n) if n > 0 => self.check(weights, &Ty::Simplex(n as u32)),
                _ => self.infer(weights, None),
            };
            if !matches!(found.ty, Ty::Simplex(_) | Ty::Error) {
                self.mismatch(&Ty::Simplex(1), &found.ty, weights.span);
            }
            fine &= matches!(found.ty, Ty::Simplex(_));
        }
        if fine && exact == Some(0) {
            let message = "An empty list has no position to draw.";
            return self.report(Code::ERefinement, args[0].span, message, "empty", |d| {
                d.context("predicate", "len(self) > 0")
            });
        }
        if !fine {
            return self.env.info(Ty::Error);
        }
        let within = self.infos[args[0].site.0 as usize].as_ref().and_then(|i| i.list.clone());
        let iv = Self::within_length(length);
        Info { iv, within, ..self.env.info(Ty::dist(Ty::Int)) }
    }

    /// Refuses a window that cannot fit. What is not known here is checked when
    /// it runs.
    fn fitting(&mut self, count: &Info, at: &Expr, length: Interval, least: i64) -> bool {
        let least = Interval::exactly(Rational::int(least));
        let known = count.iv.show();
        let message = if count.iv.below(least, false) == Some(true) {
            format!("A window needs a larger count. This lies in {known}.")
        } else if length.below(count.iv, false) == Some(true) {
            let length = length.show();
            format!(
                "This window is longer than its list. The count lies in {known}, and the length in {length}."
            )
        } else {
            return true;
        };
        self.report(Code::ERefinement, at.span, message, "does not fit", |d| {
            d.context("interval", known.clone())
                .context("predicate", "0 < count && count <= len(list)")
        });
        false
    }

    /// `window(xs, start, count)`.
    fn window(&mut self, args: &[Expr], hint: Option<&Ty>) -> Info {
        let item = self.items(&args[0], hint);
        let start = self.check(&args[1], &Ty::Int);
        let count = self.check(&args[2], &Ty::Int);
        let Some(item) = item.filter(|_| !start.ty.is_error() && !count.ty.is_error()) else {
            return self.env.info(Ty::Error);
        };
        let length = self.length(&args[0]);
        if !self.fitting(&count, &args[2], length, 0) {
            return self.env.info(Ty::Error);
        }
        let last = length.add(count.iv.neg());
        let zero = Interval::exactly(Rational::ZERO);
        if start.iv.below(zero, false) == Some(true) || last.below(start.iv, false) == Some(true) {
            let (known, last) = (start.iv.show(), last.show());
            let message = format!(
                "This window leaves its list. It starts in {known}, and the last start lies in {last}."
            );
            return self.report(Code::ERefinement, args[1].span, message, "out of bounds", |d| {
                d.context("interval", known.clone())
                    .context("predicate", "0 <= start && start + count <= len(list)")
            });
        }
        Info { len: nonnegative().meet(count.iv), ..self.env.info(Ty::list(item)) }
    }

    /// `WindowStart(xs, count)`: where a window of `count` items may begin.
    pub(super) fn starts(&mut self, args: &[Expr]) -> Info {
        let item = self.items(&args[0], None);
        let count = self.check(&args[1], &Ty::Int);
        let length = self.length(&args[0]);
        if item.is_none() || count.ty.is_error() || !self.fitting(&count, &args[1], length, 1) {
            return self.env.info(Ty::Error);
        }
        let last = length.add(count.iv.neg());
        let iv = Interval { hi: last.hi, ..nonnegative() };
        Info { iv, ..self.env.info(Ty::dist(Ty::Int)) }
    }

    /// The blocks of `bootstrap_blocks`, from its count and their size.
    pub(super) fn blocks(&mut self, args: &[Expr]) -> Info {
        let count = self.check(&args[0], &Ty::Int);
        let size = self.check(&args[1], &Ty::Int);
        if count.ty.is_error() || size.ty.is_error() {
            return self.env.info(Ty::Error);
        }
        if count.iv.below(size.iv, false) == Some(true) {
            let (block, count) = (size.iv.show(), count.iv.show());
            let message = format!(
                "These blocks are longer than the resample. They hold {block} items, and it holds {count}."
            );
            return self.report(Code::ERefinement, args[1].span, message, "does not fit", |d| {
                d.context("predicate", "0 < block && block <= count")
            });
        }
        let ends = exactly(count.iv).zip(exactly(size.iv).filter(|n| *n > 0));
        let len = match ends {
            Some((count, size)) => Interval::exactly(Rational::int((count - 1) / size + 1)),
            None => nonnegative(),
        };
        Info { len, ..self.env.info(Ty::list(Ty::Int)) }
    }

    pub(super) fn joined(&mut self, args: &[Expr]) -> Info {
        let lists = self.items(&args[0], None);
        let count = self.check(&args[1], &Ty::Int);
        match lists {
            Some(Ty::List(item)) if !count.ty.is_error() => {
                Info { len: nonnegative().meet(count.iv), ..self.env.info(Ty::list(*item)) }
            }
            _ => self.env.info(Ty::Error),
        }
    }

    fn sum(&mut self, arg: &Expr, hint: Option<&Ty>) -> Info {
        let want = hint.filter(|t| t.number().is_some()).map(|t| Ty::list(t.base()));
        let Some(item) = self.items(arg, want.as_ref()) else { return self.env.info(Ty::Error) };
        let ty = match item.base() {
            Ty::Hole => hint.map_or(Ty::Int, Ty::base),
            ty @ (Ty::Int | Ty::Num(..)) => ty,
            Ty::Error => Ty::Error,
            _ => return self.mismatch(&Ty::list(Ty::plain(Dom::Any)), &Ty::list(item), arg.span),
        };
        self.env.info(ty)
    }

    fn concat(&mut self, args: &[Expr], hint: Option<&Ty>) -> Info {
        let a = self.infer(&args[0], hint);
        let b = self.infer(&args[1], hint);
        let ty = self.join_exprs((&a.ty, &args[0]), (&b.ty, &args[1]));
        let len = self.length(&args[0]).add(self.length(&args[1]));
        match &ty {
            Ty::List(item) if self.unrestricted(item, args[0].span) => {
                Info { len, ..self.env.info(ty) }
            }
            Ty::List(_) | Ty::Error => self.env.info(Ty::Error),
            other => self.mismatch(&Ty::list(Ty::Hole), other, args[0].span),
        }
    }

    fn calendar(&mut self, name: &str, arg: &Expr) -> Info {
        let date = self.check(arg, &Ty::Date);
        let pick = |day: i64| {
            let (year, month, of_month) = civil_from_days(day);
            match name {
                "year" => year,
                "month" => month,
                _ => of_month,
            }
        };
        let konst = match date.konst {
            Some(Const::Date(day)) => Some(Const::Num(Rational::int(pick(day)))),
            _ => None,
        };
        let range = |hi| Interval::closed(Rational::ONE, Rational::int(hi));
        let iv = match name {
            "month" => range(12),
            "day" => range(31),
            _ => Interval::default(),
        };
        Info { konst, iv, ..self.env.info(Ty::Int) }
    }

    /// Weighted population moments over all worlds.
    fn spread(&mut self, name: &str, arg: &Expr) -> Info {
        let info = self.reduced(arg);
        let Some((dom, dim)) = info.ty.number() else { return self.env.info(Ty::Error) };
        let ty = match name {
            "variance" => Ty::Num(dom, dim.times(&dim, 1)),
            _ => Ty::Num(Dom::Real, dim),
        };
        Info { iv: nonnegative(), ..self.env.info(ty) }
    }
}
