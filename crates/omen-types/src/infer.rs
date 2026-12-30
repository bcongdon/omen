//! Bidirectional inference of base types, units and refinements.
//!
//! One [`Body`] checks one declaration or root. It records the type of every
//! site and local, which later passes read instead of a second tree.

mod functions;

use crate::constant::{Const, Interval};
use crate::cover::{Cover, Shape, shape};
use crate::env::{Env, Info, ListId, Scales, Sig, against, compared};
use crate::rational::Rational;
use crate::ty::{Dim, Dom, Money, Ty, Unit};
use omen_diag::{Code, Diagnostic, Span, closest};
use omen_hir::Builtin;
use omen_hir::hir::{
    self, Arm, CaseOrigin, Definition, Expr, ExprKind, LocalId, ModuleId, Pattern, PatternKind,
    Prim, Scope, SiteId, SymbolId, TypeHead, Usage,
};
use std::collections::{BTreeMap, BTreeSet};

/// Types of every expression site and local in one scope.
#[derive(Clone, Debug, Default)]
pub struct Table {
    pub exprs: Vec<Option<Ty>>,
    pub locals: Vec<Option<Ty>>,
    /// Compile-time values of closed expressions.
    pub consts: Vec<Option<Const>>,
    /// Updates whose posterior has no closed form.
    pub sampled: BTreeSet<SiteId>,
    /// Holes, with the type their place asks for.
    pub holes: BTreeMap<SiteId, Option<Ty>>,
    /// Marked numbers and constants used where a probability belongs.
    pub shares: BTreeSet<Share>,
    /// Where the uses of such a number allow it to lie.
    pub limits: BTreeMap<Share, Interval>,
    /// Exact factors that operands take before their operator, by its site.
    pub scales: BTreeMap<SiteId, [Rational; 2]>,
}

/// A number written in this scope, or a constant that it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Share {
    Site(SiteId),
    Constant(SymbolId),
}

impl Table {
    pub fn ty(&self, expr: &Expr) -> &Ty {
        self.exprs.get(expr.site.0 as usize).and_then(Option::as_ref).unwrap_or(&Ty::Error)
    }

    pub fn local(&self, id: LocalId) -> &Ty {
        self.locals.get(id.0 as usize).and_then(Option::as_ref).unwrap_or(&Ty::Error)
    }

    pub fn constant(&self, expr: &Expr) -> Option<&Const> {
        self.consts.get(expr.site.0 as usize)?.as_ref()
    }
}

type Place = (LocalId, Vec<String>);

pub(crate) struct Body<'e, 'a> {
    pub env: &'e Env<'a>,
    pub module: ModuleId,
    infos: Vec<Option<Info>>,
    locals: Vec<Option<Info>>,
    /// Bounds implied by the branches around the current expression.
    facts: Vec<(Place, Interval)>,
    sampled: BTreeSet<SiteId>,
    holes: BTreeMap<SiteId, Option<Ty>>,
    shares: BTreeSet<Share>,
    limits: BTreeMap<Share, Interval>,
    scales: Scales,
    pub diagnostics: Vec<Diagnostic>,
}

fn nonnegative() -> Interval {
    let zero = crate::constant::Bound { value: Rational::ZERO, closed: true };
    Interval { lo: Some(zero), hi: None }
}

/// A literal `0` fits any unit.
fn is_zero(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Number { text, unit: None } => {
            Rational::parse(text).is_some_and(|v| v == Rational::ZERO)
        }
        ExprKind::Block { result, .. } => is_zero(result),
        ExprKind::Case { arms, .. } => arms.iter().all(|a| is_zero(&a.body)),
        _ => false,
    }
}

fn place(expr: &Expr) -> Option<Place> {
    match &expr.kind {
        ExprKind::Local(id) => Some((*id, Vec::new())),
        ExprKind::Field { base, name } => {
            let mut found = place(base)?;
            found.1.push(name.clone());
            Some(found)
        }
        _ => None,
    }
}

/// The marked numbers and constants whose value an expression hands on.
fn shares(expr: &Expr) -> Vec<Share> {
    match &expr.kind {
        ExprKind::Symbol(id) => vec![Share::Constant(*id)],
        ExprKind::Block { result, .. } => shares(result),
        ExprKind::Case { arms, .. } => arms.iter().flat_map(|arm| shares(&arm.body)).collect(),
        _ if crate::sources::marker(expr).is_some() => vec![Share::Site(expr.site)],
        _ => Vec::new(),
    }
}

/// Whether a value of type `from` can be used as `to` without a proof.
pub(crate) fn fits(from: &Ty, to: &Ty) -> bool {
    match (from, to) {
        (Ty::Error | Ty::Hole, _) | (_, Ty::Error | Ty::Hole) => true,
        (a, b) if a == b => true,
        (Ty::Date, Ty::Event) => true,
        (Ty::Prob(a), Ty::Prob(b)) => a.join(*b).is_some(),
        (_, Ty::Prob(_) | Ty::Refined(..) | Ty::Int) => false,
        (_, Ty::Num(b, dim)) => {
            from.number().is_some_and(|(a, d)| d == *dim && a.join(*b).is_some())
        }
        (Ty::List(a), Ty::List(b))
        | (Ty::Option(a), Ty::Option(b))
        | (Ty::Dist(a), Ty::Dist(b))
        | (Ty::Record(a), Ty::Record(b)) => fits(a, b),
        (Ty::Vec(a, n), Ty::Vec(b, m)) => n == m && fits(a, b),
        (Ty::By(a, b), Ty::By(c, d)) | (Ty::Map(a, b), Ty::Map(c, d)) => fits(a, c) && fits(b, d),
        (Ty::Tuple(a), Ty::Tuple(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| fits(a, b))
        }
        _ => false,
    }
}

/// Whether an expression is a closed constant payload: literals, arithmetic
/// and constructors. The error is the first part that is not.
pub(crate) fn closed(expr: &Expr) -> Result<(), &Expr> {
    match &expr.kind {
        ExprKind::Unit | ExprKind::Bool(_) | ExprKind::Number { .. } | ExprKind::Str(_) => Ok(()),
        ExprKind::Error | ExprKind::Hole => Ok(()),
        ExprKind::Builtin(b) if matches!(b.kind(), omen_hir::BuiltinKind::Constructor { .. }) => {
            Ok(())
        }
        // Inference rejects symbols that are not constructors by returning no constant.
        ExprKind::Prim { op, args } if !matches!(op, Prim::Lt | Prim::Le | Prim::Gt | Prim::Ge) => {
            args.iter().try_for_each(closed)
        }
        ExprKind::Tuple(items) | ExprKind::List(items) => items.iter().try_for_each(closed),
        ExprKind::Record { fields, .. } => fields.iter().try_for_each(|(_, e)| closed(e)),
        ExprKind::Call { callee, args } => {
            let constructor = match &callee.kind {
                ExprKind::Symbol(_) => true,
                ExprKind::Builtin(b) => {
                    use omen_hir::BuiltinKind::{Constructor, Distribution};
                    matches!(b.kind(), Constructor { .. } | Distribution)
                        || matches!(b.name(), "simplex" | "date" | "uniform" | "lognormal90")
                }
                _ => false,
            };
            if constructor { args.iter().try_for_each(closed) } else { Err(expr) }
        }
        _ => Err(expr),
    }
}

impl<'e, 'a> Body<'e, 'a> {
    pub fn new(env: &'e Env<'a>, module: ModuleId, scope: &Scope) -> Self {
        Body {
            env,
            module,
            infos: vec![None; scope.sites.len()],
            locals: vec![None; scope.locals.len()],
            facts: Vec::new(),
            sampled: BTreeSet::new(),
            holes: BTreeMap::new(),
            shares: BTreeSet::new(),
            limits: BTreeMap::new(),
            scales: Scales::new(),
            diagnostics: Vec::new(),
        }
    }

    pub fn finish(self) -> (Table, Vec<Diagnostic>) {
        let consts = self.infos.iter().map(|i| i.as_ref().and_then(|i| i.konst.clone())).collect();
        let types = |infos: Vec<Option<Info>>| infos.into_iter().map(|i| i.map(|i| i.ty)).collect();
        let mut exprs: Vec<Option<Ty>> = types(self.infos);
        let locals = types(self.locals);
        for (site, want) in &self.holes {
            exprs[site.0 as usize] = want.clone().or(Some(Ty::Error));
        }
        let table = Table {
            exprs,
            locals,
            consts,
            sampled: self.sampled,
            holes: self.holes,
            shares: self.shares,
            limits: self.limits,
            scales: self.scales,
        };
        (table, self.diagnostics)
    }

    // ---- diagnostics --------------------------------------------------

    fn show(&self, ty: &Ty) -> String {
        self.env.show(ty)
    }

    fn report(
        &mut self,
        code: Code,
        span: Span,
        message: impl Into<String>,
        label: impl Into<String>,
        extend: impl FnOnce(Diagnostic) -> Diagnostic,
    ) -> Info {
        let d = self.env.error(self.module, code, span, message, label);
        self.diagnostics.push(extend(d));
        self.env.info(Ty::Error)
    }

    fn fail(&mut self, code: Code, span: Span, message: impl Into<String>, label: &str) -> Info {
        self.report(code, span, message, label, |d| d)
    }

    fn mismatch(&mut self, expected: &Ty, found: &Ty, span: Span) -> Info {
        let (want, have) = (self.show(expected), self.show(found));
        let units = expected.number().zip(found.number());
        let code = match (&units, expected, found) {
            (_, expected, Ty::By(..)) if !matches!(expected, Ty::By(..)) => Code::EHorizon,
            (Some(((_, a), (_, b))), ..) if a != b => Code::EUnit,
            _ => Code::EType,
        };
        let unit = expected.number().map_or(String::new(), |(_, dim)| dim.show(self.env.hir));
        let same = format!(
            "Both measure the same thing. Operators convert, but arguments, results and annotations do not: write `convert(..., {unit})`."
        );
        let help = match (code, expected, found) {
            (Code::EHorizon, ..) => {
                "The event may not have happened by the bound. Use `match` with `Reached(x)` and `Pending`."
            }
            (Code::EUnit, _, Ty::Int) => "Attach the unit to the number, as in `5.USD`.",
            (Code::EUnit, ..) if self.commensurable(expected, found) => &same,
            (Code::EUnit, ..) => {
                "Multiply or divide by a rate, or use a named conversion such as `after_tax(...)`."
            }
            (_, _, Ty::Option(_)) => "Use `match` with `Some(x)` and `None`.",
            (_, Ty::Int, Ty::Num(..) | Ty::Prob(_)) => {
                "`Int` never takes a fraction. Declare the target as a number such as `Rat`."
            }
            (_, Ty::Num(Dom::Rat, _), _) if units.is_some() => {
                "Exact and binary64 numbers do not mix, and nothing converts one to the other. Declare both as `Rat`, or leave a domain open by naming only a unit or `Prob`."
            }
            (_, Ty::Num(Dom::Real, _), _) if units.is_some() => {
                "Exact and binary64 numbers do not mix, and nothing converts one to the other. Declare both as `Real`, or leave a domain open by naming only a unit or `Prob`."
            }
            _ => "",
        };
        let message = format!("Expected {}, found {}.", tick(&want), tick(&have));
        self.report(code, span, message, format!("this is {}", tick(&have)), |d| {
            let d = d.context("expected", want).context("found", have);
            if help.is_empty() { d } else { d.help(help.to_string()) }
        })
    }

    /// Exact and binary64 numbers met where any units may. Asks for `found` in
    /// the domain of `a`, since its unit is not what is wrong.
    fn domains(&mut self, a: &Ty, found: &Ty, span: Span) -> Info {
        let want = match a.number().zip(found.number()) {
            Some(((dom, _), (_, dim))) => Ty::Num(dom, dim),
            None => a.clone(),
        };
        self.mismatch(&want, found, span)
    }

    // ---- scales -------------------------------------------------------

    fn commensurable(&self, a: &Ty, b: &Ty) -> bool {
        let dims = a.number().zip(b.number());
        dims.is_some_and(|((_, a), (_, b))| a != b && self.env.ratio(&a, &b).is_some())
    }

    /// The factors that the operator at `site` applies. An expression may be
    /// inferred twice, and the last time counts.
    fn scale(&mut self, site: SiteId, factors: [Rational; 2]) {
        if factors == [Rational::ONE; 2] {
            self.scales.remove(&site);
        } else {
            self.scales.insert(site, factors);
        }
    }

    /// What is known about a quantity times an exact factor.
    fn times(&mut self, info: Info, factor: Rational, dim: &Dim, span: Span) -> Info {
        let Some((dom, _)) = info.ty.number() else { return info };
        let ty = Ty::Num(dom, dim.clone());
        if factor == Rational::ONE {
            return Info { ty, ..info };
        }
        let value = info.konst.as_ref().and_then(Const::number);
        let konst = value.and_then(|v| v.mul(factor)).map(Const::Num);
        if value.is_some() && konst.is_none() {
            let message = "This number is out of range in the other unit.";
            return self.fail(Code::ENumeric, span, message, "too large");
        }
        let integral = info.integral && factor.is_integer();
        Info { ty, konst, iv: info.iv.mul(Interval::exactly(factor)), integral, ..info }
    }

    /// Infers the operand to the right of `a`. A number may come in another
    /// scale, so it is not held to the hint, even inside its branches.
    fn beside(&mut self, a: &Info, expr: &Expr, hint: Option<&Ty>) -> Info {
        if a.ty.number().is_none() {
            return self.infer(expr, hint);
        }
        let b = self.infer(expr, None);
        self.wanted(expr, &a.ty.base());
        b
    }

    /// Brings `b` to the unit of `a` when both measure the same thing.
    fn align(&mut self, site: SiteId, a: &Info, b: Info, span: Span) -> Info {
        self.scale(site, [Rational::ONE; 2]);
        let Some(((_, to), (_, from))) = a.ty.number().zip(b.ty.number()) else { return b };
        if to == from {
            return b;
        }
        let Some(factor) = self.env.ratio(&from, &to) else { return b };
        self.scale(site, [Rational::ONE, factor]);
        self.times(b, factor, &to, span)
    }

    /// `convert(x, U)`.
    fn convert(&mut self, parts: &[hir::UnitPart], args: &[Expr], expr: &Expr) -> Info {
        let info = self.infer(&args[0], None);
        let to = self.env.unit_value(self.module, parts, false, &mut self.diagnostics);
        let Some((_, to)) = to else { return self.env.info(Ty::Error) };
        if info.ty.is_error() {
            return info;
        }
        let want = Ty::Num(Dom::Any, to.clone());
        let factor = info.ty.number().and_then(|(_, from)| self.env.ratio(&from, &to));
        let Some(factor) = factor else { return self.mismatch(&want, &info.ty, args[0].span) };
        self.scale(expr.site, [factor, Rational::ONE]);
        self.times(info, factor, &to, args[0].span)
    }

    // ---- coercion -----------------------------------------------------

    /// Checks `expr` against a known type.
    pub fn check(&mut self, expr: &Expr, want: &Ty) -> Info {
        let info = self.infer(expr, Some(want));
        self.coerce(info, want, expr)
    }

    fn coerce(&mut self, info: Info, want: &Ty, expr: &Expr) -> Info {
        if info.ty.is_error() || want.is_error() {
            return Info { ty: want.clone(), ..info };
        }
        let result = match want {
            Ty::Prob(dom) => {
                let info = self.coerce_base(info, &Ty::plain(*dom), expr);
                if info.ty.is_error() {
                    return info;
                }
                let zero = Interval::exactly(Rational::ZERO);
                let one = Interval::exactly(Rational::ONE);
                let iv = info.iv;
                let inside = match (zero.below(iv, true), iv.below(one, true)) {
                    (Some(true), Some(true)) => Some(true),
                    (Some(false), _) | (_, Some(false)) => Some(false),
                    _ => None,
                };
                for share in shares(expr) {
                    self.shares.insert(share);
                }
                self.limit(expr, Interval::unit());
                self.refine(info, inside, "Prob", "0 <= self && self <= 1", expr)
            }
            Ty::Refined(id, base) if info.ty != *want => {
                let info = self.coerce(info, base, expr);
                if info.ty.is_error() {
                    return info;
                }
                self.limit(expr, self.env.interval(want));
                let truth = self.env.satisfies(*id, &info);
                let name = self.env.hir.symbol(*id).name.clone();
                self.refine(info, truth, &name, "its `where` clause", expr)
            }
            // A law whose values are all probabilities is a law over `Prob`.
            Ty::Dist(item) if matches!(**item, Ty::Prob(_)) && self.probabilities(&info) => info,
            _ => self.coerce_base(info, want, expr),
        };
        if result.ty.is_error() { result } else { Info { ty: want.clone(), ..result } }
    }

    /// Notes where the numbers that an expression hands on have to stay.
    fn limit(&mut self, expr: &Expr, to: Interval) {
        for share in shares(expr) {
            let known = self.limits.entry(share).or_default();
            *known = known.meet(to);
        }
    }

    fn probabilities(&self, law: &Info) -> bool {
        let Ty::Dist(item) = &law.ty else { return false };
        let plain = item.number().is_some_and(|(_, dim)| dim.is_none());
        plain && self.support(law, "Bernoulli").is_some()
    }

    fn refine(
        &mut self,
        info: Info,
        truth: Option<bool>,
        name: &str,
        rule: &str,
        expr: &Expr,
    ) -> Info {
        if truth == Some(true) {
            return info;
        }
        let known = info.iv.show();
        let message = if truth == Some(false) {
            format!("This value can never be a `{name}`: it lies in {known}.")
        } else {
            format!("Cannot prove this is a `{name}`. It lies in {known}.")
        };
        let help = if truth == Some(false) {
            format!("`{name}` requires {rule}.")
        } else {
            format!(
                "Check it at run time: `match {name}.check(x) {{ Some(p) => ..., None => ... }}`, or test the bounds in an `if` first."
            )
        };
        self.report(Code::ERefinement, expr.span, message, format!("not a `{name}`"), |d| {
            d.context("interval", known).context("predicate", rule).help(help)
        })
    }

    fn coerce_base(&mut self, info: Info, want: &Ty, expr: &Expr) -> Info {
        let dimension = want.number().map(|(_, dim)| dim);
        // A literal zero takes any unit.
        if let (Some(dim), Ty::Int) = (&dimension, &info.ty)
            && !dim.is_none()
            && is_zero(expr)
        {
            return Info { ty: want.clone(), ..info };
        }
        if fits(&info.ty, want) {
            return info;
        }
        self.mismatch(want, &info.ty, expr.span)
    }

    /// The least type both sides fit, if any.
    fn join(&self, a: &Ty, b: &Ty) -> Option<Ty> {
        Some(match (a, b) {
            (Ty::Error | Ty::Hole, other) | (other, Ty::Error | Ty::Hole) => other.clone(),
            (a, b) if a == b => a.clone(),
            (Ty::Prob(a), Ty::Prob(b)) => Ty::Prob(a.join(*b)?),
            (Ty::List(a), Ty::List(b)) => Ty::list(self.join(a, b)?),
            (Ty::Option(a), Ty::Option(b)) => Ty::option(self.join(a, b)?),
            (Ty::Dist(a), Ty::Dist(b)) => Ty::dist(self.join(a, b)?),
            (Ty::Record(a), Ty::Record(b)) => Ty::Record(Box::new(self.join(a, b)?)),
            (Ty::By(a, b), Ty::By(c, d)) => {
                Ty::By(Box::new(self.join(a, c)?), Box::new(self.join(b, d)?))
            }
            (Ty::Tuple(a), Ty::Tuple(b)) if a.len() == b.len() => {
                Ty::Tuple(a.iter().zip(b).map(|(a, b)| self.join(a, b)).collect::<Option<_>>()?)
            }
            (Ty::Refined(..), _) | (_, Ty::Refined(..)) => self.join(&a.base(), &b.base())?,
            _ => {
                let ((a, dim), (b, other)) = (a.number()?, b.number()?);
                if dim != other {
                    return None;
                }
                Ty::Num(a.join(b)?, dim)
            }
        })
    }

    /// Tells a hole, or a branch that ends in one, what its place asks for.
    fn wanted(&mut self, expr: &Expr, want: &Ty) {
        match &expr.kind {
            ExprKind::Hole if !want.is_error() && !want.has(&|t| *t == Ty::Hole) => {
                self.holes.entry(expr.site).or_default().get_or_insert_with(|| want.clone());
            }
            ExprKind::Block { result, .. } => self.wanted(result, want),
            ExprKind::Case { arms, .. } => arms.iter().for_each(|a| self.wanted(&a.body, want)),
            _ => {}
        }
    }

    /// Joins the types of two alternatives, letting a literal zero take a unit.
    fn join_exprs(&mut self, a: (&Ty, &Expr), b: (&Ty, &Expr)) -> Ty {
        if let Some(ty) = self.join(a.0, b.0) {
            return ty;
        }
        if is_zero(a.1) && b.0.number().is_some() {
            return b.0.base();
        }
        if is_zero(b.1) && a.0.number().is_some() {
            return a.0.base();
        }
        // Of a censored value and a plain one, the censored one needs attention.
        let (want, have) =
            if matches!(a.0, Ty::By(..)) && !matches!(b.0, Ty::By(..)) { (b, a) } else { (a, b) };
        self.mismatch(want.0, have.0, have.1.span);
        Ty::Error
    }

    // ---- expressions --------------------------------------------------

    pub fn infer(&mut self, expr: &Expr, hint: Option<&Ty>) -> Info {
        let mut info = self.infer_inner(expr, hint);
        if let Some(place) = place(expr) {
            for (known, bounds) in &self.facts {
                if *known == place {
                    info.iv = info.iv.meet(*bounds);
                }
            }
        }
        if let Some(value) = info.konst.as_ref().and_then(Const::number) {
            info.iv = Interval::exactly(value);
            info.integral = value.is_integer();
        }
        if let Some(Const::List(items)) = &info.konst {
            info.len = Interval::exactly(Rational::int(items.len() as i64));
        }
        if info.list.is_none() && matches!(info.ty, Ty::List(_)) {
            info.list = match &expr.kind {
                ExprKind::ReadData(id) => Some(ListId::Symbol(*id)),
                _ => place(expr).map(|(local, path)| ListId::Place(local, path)),
            };
        }
        self.infos[expr.site.0 as usize] = Some(info.clone());
        info
    }

    fn constant(&self, ty: Ty, value: Const) -> Info {
        Info { konst: Some(value), ..self.env.info(ty) }
    }

    fn all_const(infos: &[Info]) -> Option<Vec<Const>> {
        infos.iter().map(|i| i.konst.clone()).collect()
    }

    fn infer_inner(&mut self, expr: &Expr, hint: Option<&Ty>) -> Info {
        let span = expr.span;
        match &expr.kind {
            ExprKind::Hole => {
                self.holes.entry(expr.site).or_insert(None);
                hint.into_iter().for_each(|want| self.wanted(expr, want));
                self.env.info(Ty::Error)
            }
            ExprKind::Error => self.env.info(Ty::Error),
            ExprKind::Unit => self.constant(Ty::Unit, Const::Unit),
            ExprKind::Bool(value) => self.constant(Ty::Bool, Const::Bool(*value)),
            ExprKind::Str(text) => self.constant(Ty::Str, Const::Str(text.clone())),
            ExprKind::Number { text, unit } => self.number(text, unit.as_ref(), span),
            ExprKind::Local(id) => {
                self.locals[id.0 as usize].clone().unwrap_or_else(|| self.env.info(Ty::Error))
            }
            ExprKind::Symbol(id) => self.symbol(*id, span),
            ExprKind::Builtin(builtin) => self.builtin_value(*builtin, span),
            ExprKind::ReadData(id) => match self.env.sig(*id) {
                Sig::Data(ty) => self.env.info(ty.clone()),
                _ => self.env.info(Ty::Error),
            },
            ExprKind::Convert(_) => self.env.info(Ty::Error),
            ExprKind::CheckedNarrow(_) => self.fail(
                Code::EType,
                span,
                "A checked constructor is called: `Prob.check(x)`.",
                "missing argument",
            ),
            ExprKind::Field { base, name } => self.field(base, name, span),
            ExprKind::Call { callee, args } => self.call(callee, args, expr, hint),
            ExprKind::Perform { op, args } => self.builtin_call(*op, args, expr, hint),
            ExprKind::Handle { handler, args } => self.builtin_call(*handler, args, expr, hint),
            ExprKind::Decide { epoch, policy, view } => {
                self.check(epoch, &Ty::Date);
                self.cell(*policy, view)
            }
            ExprKind::Update { prior, log, likelihood, variance } => {
                self.update(prior, log, likelihood, variance.as_deref(), expr)
            }
            ExprKind::Belief { value, epoch } => {
                let value = self.infer(value, None);
                self.check(epoch, &Ty::Date);
                self.env.info(Ty::dist(value.ty))
            }
            ExprKind::Prim { op, args } => self.prim(*op, args, expr),
            ExprKind::Case { scrutinee, arms, origin } => {
                self.case(scrutinee, arms, *origin, span, hint)
            }
            ExprKind::Block { lets, result } => {
                for statement in lets {
                    let info = match &statement.ty {
                        Some(ty) => {
                            let ty = self.written(ty);
                            self.check(&statement.value, &ty)
                        }
                        None => {
                            let info = self.infer(&statement.value, None);
                            self.solved(info, statement.value.span)
                        }
                    };
                    self.irrefutable(&statement.pattern, &info.ty);
                    self.bind(&statement.pattern, info);
                }
                self.infer(result, hint)
            }
            ExprKind::Lambda { .. } => self.report(
                Code::EType,
                span,
                "Nothing here gives this lambda its parameter types.",
                "unsolved parameters",
                |d| d.help("Pass it directly to `fold`, `scan` or `map`, or declare a function."),
            ),
            ExprKind::Tuple(items) => {
                let hints = match hint {
                    Some(Ty::Tuple(types)) if types.len() == items.len() => types.clone(),
                    _ => Vec::new(),
                };
                let infos: Vec<Info> = items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| match hints.get(i) {
                        Some(want) => self.check(item, want),
                        None => self.infer(item, None),
                    })
                    .collect();
                let konst = Self::all_const(&infos).map(Const::Tuple);
                let ty = Ty::Tuple(infos.into_iter().map(|i| i.ty).collect());
                Info { konst, ..self.env.info(ty) }
            }
            ExprKind::List(items) => {
                let want = match hint {
                    Some(Ty::List(item)) => Some((**item).clone()),
                    _ => None,
                };
                let mut joined = want.clone().unwrap_or(Ty::Hole);
                let mut infos = Vec::new();
                for (i, item) in items.iter().enumerate() {
                    let info = match &want {
                        Some(want) => self.check(item, want),
                        None => self.infer(item, Some(&joined.clone()).filter(|t| **t != Ty::Hole)),
                    };
                    if want.is_none() {
                        let earlier = &items[i.saturating_sub(1)];
                        joined = self.join_exprs((&joined, earlier), (&info.ty, item));
                    }
                    infos.push(info);
                }
                let konst = Self::all_const(&infos).map(Const::List);
                let len = Interval::exactly(Rational::int(items.len() as i64));
                Info { konst, len, ..self.env.info(Ty::list(joined)) }
            }
            ExprKind::Record { ty, fields, .. } => self.record(*ty, fields, span),
        }
    }

    /// Resolves a type written in this body and checks its epoch expression.
    pub fn written(&mut self, ty: &hir::Type) -> Ty {
        let resolved = self.env.resolve(self.module, ty, true, &mut self.diagnostics);
        if let Some(epoch) = &ty.epoch {
            self.check(epoch, &Ty::Event);
        }
        resolved
    }

    pub fn solved(&mut self, info: Info, span: Span) -> Info {
        if !info.ty.has(&|t| *t == Ty::Hole) {
            return info;
        }
        self.report(
            Code::EType,
            span,
            "The type of this value is not determined.",
            "unknown element type",
            |d| d.help("Annotate it: `let x: Option<Date> = None;`."),
        )
    }

    fn number(&mut self, text: &str, unit: Option<&TypeHead>, span: Span) -> Info {
        let Some(value) = Rational::parse(text) else {
            return self.fail(Code::ENumeric, span, "This number is out of range.", "too large");
        };
        let ty = match unit {
            Some(TypeHead::Builtin(b)) => Unit::of(*b).map_or(Ty::Error, Ty::quantity),
            Some(TypeHead::Symbol(id)) => {
                let written = hir::Type {
                    head: TypeHead::Symbol(*id),
                    args: Vec::new(),
                    units: Vec::new(),
                    epoch: None,
                    standing: None,
                    span,
                };
                match self.env.resolve(self.module, &written, true, &mut self.diagnostics) {
                    ty @ (Ty::Num(..) | Ty::Error) => ty,
                    other => {
                        let shown = self.show(&other);
                        let message = format!("`{shown}` is not a unit.");
                        return self.fail(Code::EUnit, span, message, "not a unit");
                    }
                }
            }
            Some(_) => Ty::Error,
            None if text.contains('.') => Ty::plain(Dom::Any),
            None if value.to_i64().is_none() => {
                let message = "This integer does not fit in 64 bits.";
                return self.fail(Code::ENumeric, span, message, "too large");
            }
            None => Ty::Int,
        };
        self.constant(ty, Const::Num(value))
    }

    fn symbol(&mut self, id: SymbolId, span: Span) -> Info {
        let symbol = self.env.hir.symbol(id);
        match self.env.sig(id) {
            // Places name locals of the constant's own body.
            Sig::Const { info, .. } => Info {
                list: matches!(info.ty, Ty::List(_)).then_some(ListId::Symbol(id)),
                within: info.within.clone().filter(|w| matches!(w, ListId::Symbol(_))),
                ..(**info).clone()
            },
            Sig::Variant { parent, args } if args.is_empty() => {
                self.constant(Ty::Nominal(*parent), Const::Variant(id, Vec::new()))
            }
            Sig::Unknown => self.env.info(Ty::Error),
            _ => {
                let kind = symbol.def.kind();
                let message = format!("`{}` is {}, not a value.", symbol.name, kind.describe());
                self.report(Code::EType, span, message, "not a value", |d| match kind {
                    hir::SymbolKind::Fn | hir::SymbolKind::Variant => {
                        d.help(format!("Call it: `{}(...)`.", symbol.name))
                    }
                    hir::SymbolKind::Policy => d.help(format!(
                        "Choose with `decide @ now {0}(view)` or query it with `shadow({0}, view)`.",
                        symbol.name
                    )),
                    hir::SymbolKind::Credal => {
                        d.help(format!("Rank with it: `EAdmissible({})`.", symbol.name))
                    }
                    hir::SymbolKind::Unit => {
                        d.help(format!("Attach it to a number: `1.{}`.", symbol.name))
                    }
                    hir::SymbolKind::Sensor => d.help(format!(
                        "Use it in `measure({}, key, value, release)`.",
                        symbol.name
                    )),
                    _ => d,
                })
            }
        }
    }

    fn builtin_value(&mut self, builtin: Builtin, span: Span) -> Info {
        use omen_hir::BuiltinKind;
        match (builtin.name(), builtin.kind()) {
            ("now", _) => self.env.info(Ty::Date),
            ("hidden" | "latent", _) => self.env.info(Ty::Event),
            ("pi" | "EULER", _) => {
                let hundredths = if builtin.name() == "pi" { 314 } else { 271 };
                let at = |n| Rational::new(n, 100).expect("small");
                Info {
                    iv: Interval::closed(at(hundredths), at(hundredths + 1)),
                    ..self.env.info(Ty::plain(Dom::Real))
                }
            }
            (_, BuiltinKind::Constructor { parent, arity: 0, .. }) => {
                let ty = match parent {
                    "Weekday" => Ty::Weekday,
                    "Option" => Ty::option(Ty::Hole),
                    _ => Ty::By(Box::new(Ty::Hole), Box::new(Ty::Hole)),
                };
                self.constant(ty, Const::BuiltinVariant(builtin, Vec::new()))
            }
            (name, _) => {
                let message = format!("`{name}` is {}, not a value.", builtin.describe());
                self.report(Code::EType, span, message, "not a value", |d| {
                    d.context("name", name).help("`omen guide std` shows how it is used.")
                })
            }
        }
    }

    /// Fields of a value that can be read without taking it apart.
    pub fn fields_of(&self, ty: &Ty) -> Option<Vec<(String, Ty)>> {
        Some(match ty {
            Ty::Nominal(id) | Ty::Peek(id) => match self.env.sig(*id) {
                Sig::Struct { fields, .. } => {
                    let readable = |t: &Ty| {
                        *ty == Ty::Nominal(*id) || self.env.usage(t) == Usage::Unrestricted
                    };
                    fields.iter().filter(|(_, t)| readable(t)).cloned().collect()
                }
                _ => return None,
            },
            Ty::Record(value) => vec![
                ("id".into(), Ty::Str),
                ("event".into(), Ty::Date),
                ("available".into(), Ty::Date),
                ("value".into(), (**value).clone()),
            ],
            _ => return None,
        })
    }

    fn field(&mut self, base: &Expr, name: &str, span: Span) -> Info {
        let info = self.infer(base, None);
        if info.ty.is_error() {
            return info;
        }
        let shown = self.show(&info.ty);
        let Some(fields) = self.fields_of(&info.ty) else {
            let code = if matches!(info.ty, Ty::By(..)) { Code::EHorizon } else { Code::EType };
            let message = format!("{} has no fields.", capital(&tick(&shown)));
            return self.report(code, span, message, "not a record", |d| match info.ty {
                Ty::Tuple(_) => d.help("Take a tuple apart with a pattern: `let (a, b) = pair;`."),
                Ty::Option(_) => d.help("Use `match` with `Some(x)` and `None`."),
                Ty::By(..) => d.help("Use `match` with `Reached(x)` and `Pending`."),
                _ => d,
            });
        };
        let Some(index) = fields.iter().position(|(n, _)| n == name) else {
            let near = closest(name, fields.iter().map(|(n, _)| n.as_str()));
            let near = near.first().map(|n| n.to_string());
            let all = fields.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", ");
            let message = format!("{} has no field `{name}`.", capital(&tick(&shown)));
            return self.report(Code::EType, span, message, "no such field", |d| {
                let d = d.context("fields", all);
                match near {
                    Some(near) => d.help(format!("Did you mean `{near}`?")),
                    None => d,
                }
            });
        };
        let mut result = self.env.info(fields[index].1.clone());
        if let Some(Const::Record(_, values)) = &info.konst {
            result.konst = values.get(index).cloned();
        }
        result
    }

    fn record(&mut self, id: SymbolId, given: &[(String, Expr)], span: Span) -> Info {
        let Sig::Struct { fields, .. } = self.env.sig(id) else {
            given.iter().for_each(|(_, e)| drop(self.infer(e, None)));
            return self.env.info(Ty::Error);
        };
        let fields = fields.clone();
        let name = self.env.hir.symbol(id).name.clone();
        let mut values = vec![None; fields.len()];
        for (field, value) in given {
            match fields.iter().position(|(n, _)| n == field) {
                Some(i) => values[i] = Some(self.check(value, &fields[i].1)),
                None => {
                    self.infer(value, None);
                    let near = closest(field, fields.iter().map(|(n, _)| n.as_str()));
                    let near = near.first().map(|n| n.to_string());
                    let message = format!("`{name}` has no field `{field}`.");
                    self.report(
                        Code::EType,
                        value.span,
                        message,
                        "unknown field",
                        |d| match near {
                            Some(near) => d.help(format!("Did you mean `{near}`?")),
                            None => d,
                        },
                    );
                }
            }
        }
        let missing: Vec<&str> = fields
            .iter()
            .zip(&values)
            .filter(|(_, v)| v.is_none())
            .map(|((n, _), _)| n.as_str())
            .collect();
        if !missing.is_empty() && given.iter().all(|(n, _)| fields.iter().any(|(f, _)| f == n)) {
            let missing = missing.join("`, `");
            let message = format!("This `{name}` lacks `{missing}`.");
            return self.fail(Code::EType, span, message, "missing fields");
        }
        let konst = values
            .into_iter()
            .map(|v| v.and_then(|i| i.konst))
            .collect::<Option<Vec<_>>>()
            .map(|values| Const::Record(id, values));
        Info { konst, ..self.env.info(Ty::Nominal(id)) }
    }

    // ---- operators ----------------------------------------------------

    fn prim(&mut self, op: Prim, args: &[Expr], expr: &Expr) -> Info {
        match op {
            Prim::Not => {
                let info = self.check(&args[0], &Ty::Bool);
                let konst = match info.konst {
                    Some(Const::Bool(value)) => Some(Const::Bool(!value)),
                    _ => None,
                };
                Info { konst, ..self.env.info(Ty::Bool) }
            }
            Prim::Neg => {
                let info = self.infer(&args[0], None);
                let Some((dom, dim)) = info.ty.number() else {
                    if info.ty.is_error() {
                        return info;
                    }
                    return self.mismatch(&Ty::plain(Dom::Any), &info.ty, args[0].span);
                };
                let ty = if info.ty.base() == Ty::Int { Ty::Int } else { Ty::Num(dom, dim) };
                let konst =
                    info.konst.as_ref().and_then(Const::number).map(|v| Const::Num(v.neg()));
                Info { konst, iv: info.iv.neg(), integral: info.integral, ..self.env.info(ty) }
            }
            Prim::Add | Prim::Sub | Prim::Mul | Prim::Div => self.arithmetic(op, args, expr),
            Prim::Index => self.index(args),
            Prim::Blocks => self.blocks(args),
            Prim::Joined => self.joined(args),
            _ => self.compare(op, args, expr.site),
        }
    }

    fn arithmetic(&mut self, op: Prim, args: &[Expr], expr: &Expr) -> Info {
        let mut a = self.infer(&args[0], None);
        let mut b = self.infer(&args[1], None);
        if matches!(op, Prim::Add | Prim::Sub) {
            // A date moves by days. Everything else adds to its own kind.
            let days = Ty::quantity(Unit::Days);
            let other = |ty: &Ty| if ty.base() == Ty::Date { days.clone() } else { ty.base() };
            self.wanted(&args[0], &if op == Prim::Sub { b.ty.base() } else { other(&b.ty) });
            self.wanted(&args[1], &other(&a.ty));
        }
        if a.ty.is_error() || b.ty.is_error() {
            return self.env.info(Ty::Error);
        }
        let days = Ty::quantity(Unit::Days);
        match (op, a.ty.base(), b.ty.base()) {
            (Prim::Sub, Ty::Date, Ty::Date) => {
                let konst = match (&a.konst, &b.konst) {
                    (Some(Const::Date(a)), Some(Const::Date(b))) => {
                        Some(Const::Num(Rational::int(a - b)))
                    }
                    _ => None,
                };
                return Info { konst, integral: true, ..self.env.info(days) };
            }
            (Prim::Add | Prim::Sub, Ty::Date, other) => {
                if matches!(&other, Ty::Num(_, dim) if *dim == Dim::of(Unit::Days))
                    || is_zero(&args[1])
                {
                    return self.shift_date(op, &a, &b, &args[1]);
                }
                return self.mismatch(&days, &b.ty, args[1].span);
            }
            (Prim::Add, Ty::Num(_, dim), Ty::Date) if dim == Dim::of(Unit::Days) => {
                return self.shift_date(op, &b, &a, &args[0]);
            }
            _ => {}
        }
        for (info, arg) in [(&a, &args[0]), (&b, &args[1])] {
            if info.ty.number().is_none() {
                return self.mismatch(&Ty::plain(Dom::Any), &info.ty, arg.span);
            }
        }
        let power = if op == Prim::Mul { 1 } else { -1 };
        let mut dim = Dim::default();
        if matches!(op, Prim::Add | Prim::Sub) {
            b = self.align(expr.site, &a, b, args[1].span);
        } else {
            let ((_, ua), (_, ub)) = (a.ty.number().unwrap(), b.ty.number().unwrap());
            let Some(product) = self.env.product(&ua, &ub, power) else {
                let message = "The units of this product are out of range.";
                return self.fail(Code::ENumeric, expr.span, message, "too large");
            };
            let [left, right] = product.factors;
            self.scale(expr.site, product.factors);
            if left != Rational::ONE {
                a = self.times(a, left, &ua, args[0].span);
            }
            if right != Rational::ONE {
                b = self.times(b, right, &ub, args[1].span);
            }
            dim = product.dim;
        }
        if a.ty.is_error() || b.ty.is_error() {
            return self.env.info(Ty::Error);
        }
        let ((da, _), (db, _)) = (a.ty.number().unwrap(), b.ty.number().unwrap());
        let ints = a.ty.base() == Ty::Int && b.ty.base() == Ty::Int;
        let ty = match op {
            Prim::Add | Prim::Sub => {
                match self.join_exprs((&a.ty.base(), &args[0]), (&b.ty.base(), &args[1])) {
                    Ty::Error => return self.env.info(Ty::Error),
                    ty => ty,
                }
            }
            _ => match da.join(db) {
                _ if ints && op == Prim::Mul => Ty::Int,
                Some(dom) => Ty::Num(dom, dim),
                None => return self.domains(&a.ty, &b.ty, args[1].span),
            },
        };
        let number = |i: &Info| i.konst.as_ref().and_then(Const::number);
        let (x, y) = (number(&a), number(&b));
        if op == Prim::Div && y == Some(Rational::ZERO) {
            let message = "This divides by zero.";
            return self.fail(Code::ENumeric, args[1].span, message, "zero");
        }
        let apply = match op {
            Prim::Add => Rational::add,
            Prim::Sub => Rational::sub,
            Prim::Mul => Rational::mul,
            _ => Rational::div,
        };
        let value = x.zip(y).map(|(x, y)| apply(x, y));
        let overflow = matches!(value, Some(None))
            || ty == Ty::Int && matches!(value, Some(Some(v)) if v.to_i64().is_none());
        if overflow {
            let message = "This constant arithmetic overflows.";
            return self.fail(Code::ENumeric, expr.span, message, "out of range");
        }
        let iv = match op {
            Prim::Add => a.iv.add(b.iv),
            Prim::Sub => a.iv.add(b.iv.neg()),
            Prim::Mul => a.iv.mul(b.iv),
            _ => a.iv.div(b.iv),
        };
        let integral = a.integral && b.integral && op != Prim::Div;
        Info { konst: value.flatten().map(Const::Num), iv, integral, ..self.env.info(ty) }
    }

    fn shift_date(&mut self, op: Prim, date: &Info, by: &Info, by_expr: &Expr) -> Info {
        let shift = by.konst.as_ref().and_then(Const::number);
        if shift.is_some_and(|v| !v.is_integer()) {
            let message = "A date moves by whole days.";
            return self.fail(Code::ERefinement, by_expr.span, message, "not a whole number");
        }
        let konst = match (&date.konst, shift.and_then(Rational::to_i64)) {
            (Some(Const::Date(day)), Some(shift)) => {
                let shift = if op == Prim::Sub { -shift } else { shift };
                day.checked_add(shift).map(Const::Date)
            }
            _ => None,
        };
        Info { konst, ..self.env.info(Ty::Date) }
    }

    fn compare(&mut self, op: Prim, args: &[Expr], site: SiteId) -> Info {
        let a = self.infer(&args[0], None);
        let b = self.beside(&a, &args[1], Some(&a.ty.base()));
        let b = self.align(site, &a, b, args[1].span);
        self.wanted(&args[0], &b.ty.base());
        if a.ty.is_error() || b.ty.is_error() {
            return self.env.info(Ty::Error);
        }
        let joined = self.join_exprs((&a.ty, &args[0]), (&b.ty, &args[1]));
        if joined.is_error() {
            return self.env.info(Ty::Error);
        }
        let equality = matches!(op, Prim::Eq | Prim::Ne);
        let ordered = joined.number().is_some() || joined.base() == Ty::Date;
        let opaque = joined.has(&|t| {
            matches!(
                t,
                Ty::Study(_)
                    | Ty::Strata(..)
                    | Ty::ByPolicy(..)
                    | Ty::Series(_)
                    | Ty::Event
                    | Ty::Assertion
            )
        });
        if !ordered && !equality || opaque {
            let code = if matches!(joined, Ty::By(..)) { Code::EHorizon } else { Code::EType };
            let shown = self.show(&joined);
            let message = if equality {
                format!("{} cannot be compared.", capital(&tick(&shown)))
            } else {
                format!("{} has no order.", capital(&tick(&shown)))
            };
            return self.report(code, args[0].span, message, "not comparable", |d| match joined {
                Ty::By(..) => d.help("Use `match` with `Reached(x)` and `Pending` first."),
                Ty::Study(_) => d.help("Compare `best(study)` or `value(study)`."),
                _ => d,
            });
        }
        let order = match (&a.konst, &b.konst) {
            (Some(Const::Num(a)), Some(Const::Num(b))) => Some(a.cmp(b)),
            (Some(Const::Date(a)), Some(Const::Date(b))) => Some(a.cmp(b)),
            (Some(a), Some(b)) if equality => {
                Some(if a == b { std::cmp::Ordering::Equal } else { std::cmp::Ordering::Less })
            }
            _ => None,
        };
        let konst = order.map(|order| {
            Const::Bool(match op {
                Prim::Lt => order.is_lt(),
                Prim::Le => order.is_le(),
                Prim::Gt => order.is_gt(),
                Prim::Ge => order.is_ge(),
                Prim::Eq => order.is_eq(),
                _ => order.is_ne(),
            })
        });
        Info { konst, ..self.env.info(Ty::Bool) }
    }

    // ---- branches and patterns ----------------------------------------

    fn case(
        &mut self,
        scrutinee: &Expr,
        arms: &[Arm],
        origin: CaseOrigin,
        span: Span,
        hint: Option<&Ty>,
    ) -> Info {
        let on = match origin {
            CaseOrigin::Match => self.infer(scrutinee, None),
            _ => self.check(scrutinee, &Ty::Bool),
        };
        if origin == CaseOrigin::Match && !on.ty.is_error() {
            self.exhaustive(&on.ty, arms, scrutinee.span);
        }
        let hint = if origin == CaseOrigin::Match || origin == CaseOrigin::If {
            // An incomplete type is still to be found from the arms.
            hint.filter(|want| !want.has(&|t| *t == Ty::Hole))
        } else {
            Some(&Ty::Bool)
        };
        let mut joined: Option<(Ty, &Expr)> = None;
        let mut infos: Vec<Info> = Vec::new();
        for arm in arms {
            let mark = self.facts.len();
            if let PatternKind::Bool(truth) = arm.pattern.kind {
                self.assume(scrutinee, truth);
            }
            self.bind(&arm.pattern, on.clone());
            // A number is no hint: the arms may meet in a wider type, and `fold`
            // would hold its start to `Int` because an arm before it is 0.
            let open = |ty: &Ty| ty.has(&|t| *t == Ty::Hole || t.number().is_some());
            let earlier = joined.as_ref().map(|(ty, _)| ty.clone()).filter(|ty| !open(ty));
            let info = match hint {
                Some(want) => self.check(&arm.body, want),
                None => self.infer(&arm.body, earlier.as_ref()),
            };
            self.facts.truncate(mark);
            joined = Some(match joined {
                None => (info.ty.clone(), &arm.body),
                Some((ty, body)) => {
                    (self.join_exprs((&ty, body), (&info.ty, &arm.body)), &arm.body)
                }
            });
            infos.push(info);
        }
        let Some((ty, _)) = joined else {
            return self.fail(Code::EType, span, "This `match` has no arms.", "no result");
        };
        if let Some(known) = infos.iter().map(|i| &i.ty).find(|ty| !ty.is_error()) {
            let known = known.base();
            arms.iter().for_each(|a| self.wanted(&a.body, &known));
        }
        let iv = infos.iter().map(|i| i.iv).reduce(Interval::hull).unwrap_or_default();
        let konst = match (&on.konst, origin) {
            // Constant conditions keep refinements provable, for example `if 1 > 0`.
            (Some(Const::Bool(_)), CaseOrigin::And | CaseOrigin::Or) => Self::all_const(&infos)
                .filter(|c| c.windows(2).all(|w| w[0] == w[1]))
                .map(|mut c| c.remove(0)),
            _ => None,
        };
        let integral = infos.iter().all(|i| i.integral);
        let len = infos.iter().map(|i| i.len).reduce(Interval::hull).unwrap_or_default();
        let within = infos[0].within.clone().filter(|w| {
            let same = |i: &Info| i.within.as_ref() == Some(w);
            infos.iter().all(same)
        });
        Info { iv, konst, integral, len, within, ..self.env.info(ty) }
    }

    /// Records the bounds a condition implies.
    fn assume(&mut self, cond: &Expr, truth: bool) {
        match &cond.kind {
            ExprKind::Prim { op: Prim::Not, args } => self.assume(&args[0], !truth),
            ExprKind::Case { scrutinee, arms, origin: CaseOrigin::And } if truth => {
                self.assume(scrutinee, true);
                self.assume(&arms[0].body, true);
            }
            ExprKind::Case { scrutinee, arms, origin: CaseOrigin::Or } if !truth => {
                self.assume(scrutinee, false);
                self.assume(&arms[1].body, false);
            }
            ExprKind::Prim { op, args } if args.len() == 2 => {
                let op = match (op, truth) {
                    (op, true) => *op,
                    (Prim::Lt, false) => Prim::Ge,
                    (Prim::Le, false) => Prim::Gt,
                    (Prim::Gt, false) => Prim::Le,
                    (Prim::Ge, false) => Prim::Lt,
                    _ => return,
                };
                let bounds = |i: usize| {
                    self.infos[args[i].site.0 as usize]
                        .as_ref()
                        .map_or(Interval::default(), |i| i.iv)
                };
                let (left, right) = (bounds(0), bounds(1));
                let right = against(right, &self.scales, cond, false);
                let left = against(left, &self.scales, cond, true);
                if let Some(place) = place(&args[0]) {
                    self.facts.push((place, compared(op, false, right)));
                }
                if let Some(place) = place(&args[1]) {
                    self.facts.push((place, compared(op, true, left)));
                }
            }
            _ => {}
        }
    }

    fn cover_payload(env: &Env<'_>, id: SymbolId) -> Vec<Ty> {
        env.payload(id)
    }

    fn exhaustive(&mut self, ty: &Ty, arms: &[Arm], span: Span) {
        let env = self.env;
        let payload = |id| Self::cover_payload(env, id);
        let cover = Cover { program: env.hir, payload: &payload };
        let types = [ty.clone()];
        let mut rows: Vec<Vec<Shape>> = Vec::new();
        for arm in arms {
            let row = vec![shape(&arm.pattern)];
            if cover.witness(&rows, &row, &types).is_none() && self.pattern_fits(&arm.pattern, ty) {
                self.fail(
                    Code::EType,
                    arm.pattern.span,
                    "This arm can never match. Earlier arms cover it.",
                    "unreachable arm",
                );
            }
            rows.push(row);
        }
        if let Some(missing) = cover.witness(&rows, &[Shape::Any], &types) {
            if arms.iter().any(|a| !self.pattern_fits(&a.pattern, ty)) {
                return; // The mismatched pattern is reported instead.
            }
            let missing = missing.join(", ");
            self.report(
                Code::EType,
                span,
                format!("This `match` does not handle `{missing}`."),
                "not every case is covered",
                |d| {
                    d.context("missing", missing.clone())
                        .help(format!("Add an arm: `{missing} => ...`."))
                },
            );
        }
    }

    fn irrefutable(&mut self, pattern: &Pattern, ty: &Ty) {
        if ty.is_error() || !self.pattern_fits(pattern, ty) {
            return;
        }
        let env = self.env;
        let payload = |id| Self::cover_payload(env, id);
        let cover = Cover { program: env.hir, payload: &payload };
        let rows = [vec![shape(pattern)]];
        if let Some(missing) = cover.witness(&rows, &[Shape::Any], std::slice::from_ref(ty)) {
            let missing = missing.join(", ");
            self.report(
                Code::EType,
                pattern.span,
                format!("This pattern does not match `{missing}`."),
                "may fail",
                |d| d.help("`let` needs a pattern that always matches. Use `match`."),
            );
        }
    }

    /// Whether a pattern's constructors belong to `ty`.
    fn pattern_fits(&self, pattern: &Pattern, ty: &Ty) -> bool {
        match (&pattern.kind, ty) {
            (_, Ty::Error | Ty::Hole) => true,
            (PatternKind::Wildcard | PatternKind::Bind(_), _) => true,
            (PatternKind::Error, _) => false,
            (PatternKind::Bool(_), Ty::Bool) | (PatternKind::Unit, Ty::Unit) => true,
            (PatternKind::Tuple(items), Ty::Tuple(types)) => {
                items.len() == types.len()
                    && items.iter().zip(types).all(|(p, t)| self.pattern_fits(p, t))
            }
            (PatternKind::Record { ty: id, fields }, Ty::Nominal(found)) => {
                id == found
                    && self.fields_of(ty).is_some_and(|known| {
                        fields.iter().all(|(n, _)| known.iter().any(|(k, _)| k == n))
                    })
            }
            (PatternKind::Variant { variant, args }, Ty::Nominal(found)) => {
                match self.env.sig(*variant) {
                    Sig::Variant { parent, args: types } => {
                        parent == found
                            && args.len() == types.len()
                            && args.iter().zip(types).all(|(p, t)| self.pattern_fits(p, t))
                    }
                    _ => false,
                }
            }
            (PatternKind::BuiltinVariant { variant, args }, _) => {
                match (variant.name(), ty, args.as_slice()) {
                    ("Some", Ty::Option(item), [p]) | ("Reached", Ty::By(_, item), [p]) => {
                        self.pattern_fits(p, item)
                    }
                    ("None", Ty::Option(_), []) | ("Pending", Ty::By(..), []) => true,
                    (_, Ty::Weekday, []) => !matches!(variant.name(), "None" | "Pending"),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    fn bind(&mut self, pattern: &Pattern, info: Info) {
        let ty = info.ty.clone();
        match &pattern.kind {
            PatternKind::Wildcard | PatternKind::Error => {}
            PatternKind::Bind(id) => self.locals[id.0 as usize] = Some(info),
            _ if !self.pattern_fits(pattern, &ty) || ty.is_error() => {
                self.poison(pattern);
                if !ty.is_error() {
                    self.pattern_mismatch(pattern, &ty);
                }
            }
            PatternKind::Bool(_) | PatternKind::Unit => {}
            PatternKind::Tuple(items) => {
                let Ty::Tuple(types) = &ty else { return };
                let values = match info.konst {
                    Some(Const::Tuple(values)) => values.into_iter().map(Some).collect(),
                    _ => vec![None; items.len()],
                };
                for ((item, ty), konst) in items.iter().zip(types).zip(values) {
                    let info = Info { konst, ..self.env.info(ty.clone()) };
                    self.bind(item, info);
                }
            }
            PatternKind::Record { fields, .. } => {
                let known = self.fields_of(&ty).unwrap_or_default();
                for (name, local) in fields {
                    let ty = known.iter().find(|(n, _)| n == name).map(|(_, t)| t.clone());
                    self.locals[local.0 as usize] = Some(self.env.info(ty.unwrap_or(Ty::Error)));
                }
            }
            PatternKind::Variant { variant, args } => {
                for (pattern, ty) in args.iter().zip(self.env.payload(*variant)) {
                    let info = self.env.info(ty);
                    self.bind(pattern, info);
                }
            }
            PatternKind::BuiltinVariant { args, .. } => {
                let (Ty::Option(item) | Ty::By(_, item)) = &ty else { return };
                for pattern in args {
                    let info = self.env.info((**item).clone());
                    self.bind(pattern, info);
                }
            }
        }
    }

    fn poison(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Bind(id) => self.locals[id.0 as usize] = Some(self.env.info(Ty::Error)),
            PatternKind::Record { fields, .. } => {
                for (_, id) in fields {
                    self.locals[id.0 as usize] = Some(self.env.info(Ty::Error));
                }
            }
            PatternKind::Tuple(args)
            | PatternKind::Variant { args, .. }
            | PatternKind::BuiltinVariant { args, .. } => args.iter().for_each(|p| self.poison(p)),
            _ => {}
        }
    }

    fn pattern_mismatch(&mut self, pattern: &Pattern, ty: &Ty) {
        let shown = self.show(ty);
        let message = format!("This pattern does not fit {}.", tick(&shown));
        self.report(Code::EType, pattern.span, message, "wrong shape", |d| {
            let d = d.context("found", shown);
            match (&pattern.kind, ty) {
                (PatternKind::Tuple(items), Ty::Tuple(types)) => d.help(format!(
                    "The tuple has {} elements and the pattern names {}.",
                    types.len(),
                    items.len()
                )),
                _ => d,
            }
        });
    }

    // ---- calls --------------------------------------------------------

    fn arity(&mut self, name: &str, args: &[Expr], want: usize, span: Span) -> bool {
        if args.len() == want {
            return true;
        }
        for arg in args {
            if !matches!(arg.kind, ExprKind::Lambda { .. }) {
                self.infer(arg, None);
            }
        }
        let plural = if want == 1 { "" } else { "s" };
        let message = format!("`{name}` takes {want} argument{plural}, found {}.", args.len());
        self.report(Code::EType, span, message, "wrong number of arguments", |d| {
            d.context("expected", want.to_string()).context("found", args.len().to_string())
        });
        false
    }

    fn call(&mut self, callee: &Expr, args: &[Expr], expr: &Expr, hint: Option<&Ty>) -> Info {
        let span = expr.span;
        match &callee.kind {
            ExprKind::Symbol(id) => {
                let name = self.env.hir.symbol(*id).name.clone();
                match self.env.sig(*id).clone() {
                    Sig::Fn { params, ret } => {
                        if self.arity(&name, args, params.len(), span) {
                            for (arg, want) in args.iter().zip(&params) {
                                self.check(arg, want);
                            }
                        }
                        self.env.info(ret)
                    }
                    Sig::Variant { parent, args: types } => {
                        if !self.arity(&name, args, types.len(), span) {
                            return self.env.info(Ty::Nominal(parent));
                        }
                        let infos: Vec<Info> =
                            args.iter().zip(&types).map(|(a, t)| self.check(a, t)).collect();
                        let konst = Self::all_const(&infos).map(|c| Const::Variant(*id, c));
                        Info { konst, ..self.env.info(Ty::Nominal(parent)) }
                    }
                    Sig::Unknown => {
                        args.iter().for_each(|a| drop(self.infer(a, None)));
                        self.env.info(Ty::Error)
                    }
                    _ => {
                        args.iter().for_each(|a| drop(self.infer(a, None)));
                        let kind = self.env.hir.symbol(*id).def.kind().describe();
                        let message = format!("`{name}` is {kind} and cannot be called.");
                        self.report(Code::EType, callee.span, message, "not a function", |d| {
                            match self.env.hir.symbol(*id).def {
                                Definition::Policy(_) => {
                                    d.help(format!("Choose with `decide @ now {name}(view)`."))
                                }
                                _ => d,
                            }
                        })
                    }
                }
            }
            ExprKind::Builtin(builtin) => self.builtin_call(*builtin, args, expr, hint),
            ExprKind::CheckedNarrow(head) => self.narrow(*head, args, span),
            ExprKind::Convert(parts) => self.convert(parts, args, expr),
            ExprKind::Lambda { params, body } => {
                if !self.arity("this lambda", args, params.len(), span) {
                    return self.env.info(Ty::Error);
                }
                for (param, arg) in params.iter().zip(args) {
                    let info = self.infer(arg, None);
                    let info = self.solved(info, arg.span);
                    self.locals[param.0 as usize] = Some(info);
                }
                self.infer(body, hint)
            }
            _ => {
                args.iter().for_each(|a| drop(self.infer(a, None)));
                let info = self.infer(callee, None);
                if info.ty.is_error() {
                    return info;
                }
                let shown = self.show(&info.ty);
                let message = format!("{} cannot be called.", capital(&tick(&shown)));
                self.report(Code::EType, callee.span, message, "not a function", |d| {
                    d.help("Write `*` to multiply.")
                })
            }
        }
    }

    fn narrow(&mut self, head: TypeHead, args: &[Expr], span: Span) -> Info {
        let target = match head {
            TypeHead::Builtin(b) if b.name() == "Prob" => Ty::Prob(Dom::Any),
            TypeHead::Symbol(id) => {
                let ty = hir::Type {
                    head: TypeHead::Symbol(id),
                    args: Vec::new(),
                    units: Vec::new(),
                    epoch: None,
                    standing: None,
                    span,
                };
                self.env.resolve(self.module, &ty, true, &mut self.diagnostics)
            }
            _ => Ty::Hole,
        };
        if !matches!(target, Ty::Prob(_) | Ty::Refined(..) | Ty::Error) {
            let message = "Only types with a `where` clause have a checked constructor.";
            return self.fail(Code::EType, span, message, "nothing to check");
        }
        if self.arity("check", args, 1, span) {
            self.check(&args[0], &target.base());
        }
        self.env.info(Ty::option(target))
    }

    /// A policy or sensor applied to its input.
    fn cell(&mut self, id: SymbolId, input: &Expr) -> Info {
        match self.env.sig(id).clone() {
            Sig::Cell { param, ret } => {
                self.check(input, &param);
                self.env.info(ret)
            }
            _ => {
                self.infer(input, None);
                self.env.info(Ty::Error)
            }
        }
    }

    /// Resolves an argument that must name a declaration of one kind.
    fn named(&mut self, expr: &Expr, kind: hir::SymbolKind) -> Option<SymbolId> {
        if let ExprKind::Symbol(id) = expr.kind
            && self.env.hir.symbol(id).def.kind() == kind
        {
            return Some(id);
        }
        if !matches!(expr.kind, ExprKind::Error | ExprKind::Hole) {
            let what = kind.describe();
            let message = format!("This must name {what} directly.");
            self.fail(Code::EType, expr.span, message, &format!("expected {what}"));
        }
        None
    }

    fn axis(&mut self, expr: &Expr) -> Option<SymbolId> {
        let id = self.named(expr, hir::SymbolKind::Enum)?;
        if self.env.is_plain_enum(id) {
            return Some(id);
        }
        let message = "A scenario enum's members carry no data.";
        self.fail(Code::EType, expr.span, message, "has payloads");
        None
    }

    fn key(&mut self, expr: &Expr) {
        let info = self.infer(expr, None);
        fn ok(env: &Env<'_>, ty: &Ty) -> bool {
            match ty {
                Ty::Str | Ty::Int | Ty::Date | Ty::Weekday | Ty::Error => true,
                Ty::Nominal(id) => env.is_plain_enum(*id),
                Ty::Tuple(items) => items.iter().all(|t| ok(env, t)),
                _ => false,
            }
        }
        if !ok(self.env, &info.ty) {
            let shown = self.show(&info.ty);
            self.report(
                Code::EKey,
                expr.span,
                format!("{} cannot name a draw.", capital(&tick(&shown))),
                "unstable key",
                |d| {
                    d.context("found", shown.clone()).help(
                        "Use strings, integers, dates, plain enum members, or tuples of them.",
                    )
                },
            );
        }
    }

    fn law(&mut self, expr: &Expr) -> Ty {
        let info = self.infer(expr, None);
        match info.ty {
            Ty::Dist(item) => *item,
            Ty::Error => Ty::Error,
            other => self.mismatch(&Ty::dist(Ty::Hole), &other, expr.span).ty,
        }
    }

    /// What is known about one draw from a law.
    fn drawn(&mut self, law: &Expr) -> Info {
        let ty = self.law(law);
        let mut info = self.env.info(ty);
        if let Some(law) = &self.infos[law.site.0 as usize]
            && !info.ty.is_error()
        {
            info.iv = info.iv.meet(law.iv);
            info.within = law.within.clone();
        }
        info
    }

    fn positive(&mut self, info: &Info, expr: &Expr, what: &str) {
        let zero = Interval::exactly(Rational::ZERO);
        if info.ty.is_error() || zero.below(info.iv, false) == Some(true) {
            return;
        }
        let known = info.iv.show();
        self.report(
            Code::ERefinement,
            expr.span,
            format!("{what} must be positive. This lies in {known}."),
            "not proved positive",
            |d| {
                d.context("interval", known.clone())
                    .context("predicate", "self > 0")
                    .help("Declare it as `type Positive = Real where self > 0;`, or test it in an `if` first.")
            },
        );
    }

    fn numeric(&mut self, expr: &Expr) -> Info {
        let info = self.infer(expr, None);
        if info.ty.is_error() || info.ty.number().is_some() {
            return info;
        }
        self.mismatch(&Ty::plain(Dom::Any), &info.ty, expr.span)
    }

    /// Numeric result of a reducer over a suspended model.
    fn reduced(&mut self, expr: &Expr) -> Info {
        let info = self.infer(expr, None);
        match &info.ty {
            Ty::Error => info,
            Ty::By(..) => {
                let shown = self.show(&info.ty);
                self.report(
                    Code::EHorizon,
                    expr.span,
                    "A censored result has no average: some worlds are still pending.",
                    format!("this is {}", tick(&shown)),
                    |d| {
                        d.context("found", shown.clone()).help(
                            "Report `probability(reached(x))`, or `match` and choose a value for `Pending`.",
                        )
                    },
                )
            }
            ty => match ty.number() {
                Some((dom, dim)) => {
                    let plain = Ty::Num(dom, dim);
                    Info { iv: info.iv, ..self.env.info(plain) }
                }
                None => self.mismatch(&Ty::plain(Dom::Any), &info.ty, expr.span),
            },
        }
    }

    fn metadata(&mut self, expr: &Expr, what: &str) {
        if let ExprKind::Str(text) = &expr.kind {
            self.infer(expr, None);
            if text.trim().is_empty() {
                let message = format!("The {what} is blank.");
                self.fail(Code::EProvenance, expr.span, message, "say where this comes from");
            }
            return;
        }
        let info = self.infer(expr, None);
        if !info.ty.is_error() {
            let message = format!("The {what} is a string written in place.");
            self.fail(Code::EProvenance, expr.span, message, "expected a string literal");
        }
    }

    fn update(
        &mut self,
        prior: &Expr,
        log: &Expr,
        likelihood: &Expr,
        variance: Option<&Expr>,
        expr: &Expr,
    ) -> Info {
        let (span, site) = (expr.span, expr.site);
        let prior_info = self.infer(prior, None);
        let log_info = self.infer(log, None);
        let name = match &likelihood.kind {
            ExprKind::Builtin(b) => b.name(),
            _ => "",
        };
        let mut observed = match (name, variance) {
            ("Bernoulli", None) => Ty::Bool,
            ("Poisson", None) => Ty::Int,
            ("Normal", Some(_)) => Ty::plain(Dom::Any),
            ("Normal", None) => {
                return self.report(
                    Code::EType,
                    likelihood.span,
                    "`Normal` needs the known variance of one observation.",
                    "missing variance",
                    |d| {
                        d.help("Write `using Normal(variance)`. It is a variance, not a deviation.")
                    },
                );
            }
            _ => {
                return self.report(
                    Code::EType,
                    likelihood.span,
                    "This is not a supported likelihood.",
                    "unknown likelihood",
                    |d| d.help("Use `Bernoulli`, `Poisson` or `Normal(variance)`."),
                );
            }
        };
        if prior_info.ty.is_error() || log_info.ty.is_error() {
            return self.env.info(prior_info.ty);
        }
        let Some(support) = self.support(&prior_info, name) else {
            return self.unfit(&prior_info.ty, name, prior.span);
        };
        // A mean in units `U` learns from a log in `U` with a variance in `U*U`.
        if let Some(variance) = variance {
            let unit = match &prior_info.ty {
                Ty::Dist(item) => item.number().map_or_else(Dim::default, |(_, dim)| dim),
                _ => Dim::default(),
            };
            observed = Ty::Num(Dom::Any, unit.clone());
            let info = self.numeric(variance);
            self.positive(&info, variance, "A variance");
            let squared = unit.times(&unit, 1);
            if info.ty.number().is_some_and(|(_, dim)| dim != squared) {
                self.mismatch(&Ty::Num(Dom::Any, squared), &info.ty, variance.span);
            }
        }
        let item = match &log_info.ty {
            Ty::List(item) => match &**item {
                Ty::Record(value) => (**value).clone(),
                item => item.clone(),
            },
            other => {
                let help = if matches!(other, Ty::Series(_)) {
                    "Take a dated cut first: `let visible = as_of_cut(Log, day);`."
                } else {
                    "A log is a `List` of observations."
                };
                let shown = self.show(other);
                let message = format!("Expected a list of observations, found {}.", tick(&shown));
                return self.report(Code::EType, log.span, message, "not a log", |d| d.help(help));
            }
        };
        if !fits(&item, &observed) {
            return self.mismatch(&Ty::list(observed), &log_info.ty, log.span);
        }
        let dom = item.number().map_or(Dom::Any, |(dom, _)| dom);
        let ty = match prior_info.ty {
            Ty::Dist(inner) => match (*inner, name) {
                (Ty::Num(prior, dim), "Normal") => match prior.join(dom) {
                    Some(dom) => Ty::dist(Ty::Num(dom, dim)),
                    None => return self.mismatch(&Ty::plain(prior), &item, span),
                },
                (inner, _) => Ty::dist(inner),
            },
            other => other,
        };
        if prior_info.family.is_some_and(|f| !closed_form(f.name(), name)) {
            self.sampled.insert(site);
        }
        Info { family: prior_info.family, iv: support, ..self.env.info(ty) }
    }

    /// Where a prior's values lie, if they can all be the parameter of this likelihood.
    fn support(&self, prior: &Info, likelihood: &str) -> Option<Interval> {
        let Ty::Dist(item) = &prior.ty else { return None };
        let (_, dim) = item.number()?;
        let support = prior.iv.meet(self.env.interval(item));
        let zero = Interval::exactly(Rational::ZERO);
        let one = Interval::exactly(Rational::ONE);
        let nonnegative = zero.below(support, true) == Some(true);
        let fits = match likelihood {
            "Bernoulli" => dim.is_none() && nonnegative && support.below(one, true) == Some(true),
            "Poisson" => dim.is_none() && nonnegative,
            _ => true,
        };
        fits.then_some(support)
    }

    fn unfit(&mut self, prior: &Ty, likelihood: &str, span: Span) -> Info {
        let (wanted, help) = match likelihood {
            "Bernoulli" => (
                "probabilities",
                "Use `Beta`, `Uniform01()`, a `Categorical` of probabilities or a `Dist<Prob>`.",
            ),
            "Poisson" => (
                "nonnegative numbers",
                "Use `Gamma`, `uniform` from zero up or a `Categorical` of nonnegative constants.",
            ),
            _ => ("numbers", "A `Normal` likelihood learns a mean."),
        };
        let shown = self.show(prior);
        let message = format!("`{likelihood}` data updates a law over {wanted}.");
        self.report(Code::EType, span, message, format!("this is {}", tick(&shown)), |d| {
            d.context("expected", wanted).context("found", shown.clone()).help(help)
        })
    }

    fn builtin_call(
        &mut self,
        builtin: Builtin,
        args: &[Expr],
        expr: &Expr,
        hint: Option<&Ty>,
    ) -> Info {
        let (name, span) = (builtin.name(), expr.span);
        let arity = match name {
            "latent" | "hidden" | "now" | "pi" | "EULER" | "None" | "Pending" => {
                args.iter().for_each(|a| drop(self.infer(a, None)));
                let message = format!("`{name}` is not a function.");
                return self.fail(Code::EType, span, message, "delete the parentheses");
            }
            "CDT" | "EDT" | "FDT" | "EU" | "Maximin" | "MinimaxRegret" | "EAdmissible" | "CVaR"
            | "Grid" => {
                let message = format!("`{name}` belongs in a call to `under`.");
                return self.report(Code::EType, span, message, "not a value", |d| {
                    d.help("Compare policies with `under(CDT, EU, Policy, outcome())`.")
                });
            }
            "assert_eq" => {
                return self.report(
                    Code::EProvenance,
                    span,
                    "`assert_eq` is only the last step of a `check exact` or `check always`.",
                    "no assertion here",
                    |d| {
                        d.help("Elsewhere compare with `==`, and mark any expected number with its source.")
                    },
                );
            }
            "when" => {
                return self.report(
                    Code::EType,
                    span,
                    "`when` is only the last step of a `check always`.",
                    "not allowed here",
                    |d| d.help("Elsewhere write `!guard || assertion`."),
                );
            }
            "Uniform01" => 0,
            "date" | "hidden_at" | "days" | "weeks" | "peek" | "simplex" | "reached" | "mean"
            | "best" | "value" | "Bernoulli" | "Poisson" | "scenario" | "observe" | "expected"
            | "probability" | "never" | "oracle" | "Some" | "Reached" | "variance" | "stddev"
            | "exp" | "ln" | "sqrt" | "normal_cdf" | "normal_icdf" | "abs" | "floor" | "ceil"
            | "round" | "sum" | "len" | "year" | "month" | "day" | "weekday" | "UniformIndex" => 1,
            "window" | "weekdays" | "fold" | "scan" | "sample" | "calibrated" | "assume_prior"
            | "within" | "compare_actions" => 3,
            "ar1" | "bootstrap_window" | "measure" | "under" => 4,
            "bootstrap_blocks" => 5,
            _ => 2,
        };
        if !self.arity(name, args, arity, span) {
            return self.env.info(Ty::Error);
        }
        let plain = Ty::plain(Dom::Any);
        match name {
            "Some" => {
                let want = match hint {
                    Some(Ty::Option(item)) => Some((**item).clone()),
                    _ => None,
                };
                let info = match &want {
                    Some(want) => self.check(&args[0], want),
                    None => self.infer(&args[0], None),
                };
                let konst = info.konst.map(|c| Const::BuiltinVariant(builtin, vec![c]));
                Info { konst, ..self.env.info(Ty::option(info.ty)) }
            }
            "Reached" => self.report(
                Code::EHorizon,
                span,
                "`Reached` is made only by comparing with a bound.",
                "no bound",
                |d| d.help("Write `by(horizon, Some(x))`."),
            ),
            "date" => {
                let ExprKind::Str(text) = &args[0].kind else {
                    self.infer(&args[0], None);
                    let message = "`date` takes a literal such as \"2030-01-31\".";
                    return self.fail(Code::EType, args[0].span, message, "not a literal");
                };
                self.infer(&args[0], None);
                match crate::constant::parse_date(text) {
                    Some(day) => self.constant(Ty::Date, Const::Date(day)),
                    None => {
                        let message = format!("\"{text}\" is not a calendar date.");
                        self.report(
                            Code::ERefinement,
                            args[0].span,
                            message,
                            "expected YYYY-MM-DD",
                            |d| d.context("predicate", "YYYY-MM-DD"),
                        )
                    }
                }
            }
            "hidden_at" => {
                self.check(&args[0], &Ty::Date);
                self.env.info(Ty::Event)
            }
            "convert" => unreachable!("lowering names its unit"),
            // `convert(x, Days)` and `convert(x, Weeks)` by their older names.
            "days" | "weeks" => {
                let to = if name == "days" { Unit::Days } else { Unit::Weeks };
                let other = if name == "days" { Unit::Weeks } else { Unit::Days };
                let other = Ty::quantity(other);
                let mut info = self.infer(&args[0], Some(&other));
                let dim = Dim::of(to);
                let known = |info: &Info| {
                    let (_, from) = info.ty.number()?;
                    self.env.ratio(&from, &dim)
                };
                let mut factor = known(&info);
                if factor.is_none() {
                    // Reports the mismatch, or gives a literal zero its unit.
                    info = self.coerce(info, &other, &args[0]);
                    factor = self
                        .env
                        .ratio(&info.ty.number().unwrap_or((Dom::Any, Dim::default())).1, &dim);
                }
                let Some(factor) = factor.filter(|_| !info.ty.is_error()) else {
                    return self.env.info(Ty::Error);
                };
                self.scale(expr.site, [factor, Rational::ONE]);
                self.times(info, factor, &dim, args[0].span)
            }
            "after_tax" => {
                let usd = Ty::quantity(Unit::PreTax(Money::Usd));
                let mut gross = self.infer(&args[0], Some(&usd));
                let rate = self.check(&args[1], &Ty::Prob(Dom::Any));
                let money = gross.ty.number().and_then(|(_, dim)| {
                    let mut units = dim.exponents();
                    match (units.next()?, units.next()) {
                        ((Unit::PreTax(money), 1), None) => Some(money),
                        _ => None,
                    }
                });
                if money.is_none() {
                    gross = self.coerce(gross, &usd, &args[0]);
                }
                let money = money.unwrap_or(Money::Usd);
                let keep = Interval::exactly(Rational::ONE).add(rate.iv.neg());
                let net = Ty::quantity(Unit::AfterTax(money));
                Info { iv: gross.iv.mul(keep), ..self.env.info(net) }
            }
            "as_of_cut" => {
                let info = self.infer(&args[0], None);
                self.check(&args[1], &Ty::Date);
                match (&args[0].kind, info.ty) {
                    (_, Ty::Error) => self.env.info(Ty::Error),
                    (ExprKind::ReadData(_), Ty::Series(item)) => {
                        self.env.info(Ty::list(Ty::Record(item)))
                    }
                    (_, other) => {
                        let shown = self.show(&other);
                        self.report(
                            Code::EType,
                            args[0].span,
                            "`as_of_cut` reads one named `Series` hook.",
                            format!("this is {}", tick(&shown)),
                            |d| d.help("Declare `data Log: Series<Bool>;` and pass `Log` itself."),
                        )
                    }
                }
            }
            "peek" => {
                let info = self.infer(&args[0], None);
                let readable = |ty: &Ty| match ty {
                    Ty::Nominal(id) if matches!(self.env.sig(*id), Sig::Struct { .. }) => {
                        Some(Ty::Peek(*id))
                    }
                    _ => None,
                };
                let ty = match &info.ty {
                    Ty::Error => return info,
                    Ty::List(item) => readable(item).map(Ty::list),
                    ty => readable(ty),
                };
                match ty {
                    Some(ty) => self.env.info(ty),
                    None => {
                        let shown = self.show(&info.ty);
                        let message = format!(
                            "`peek` reads a struct or a list of them, not {}.",
                            tick(&shown)
                        );
                        self.fail(Code::EType, args[0].span, message, "nothing to read")
                    }
                }
            }
            "weekdays" => {
                self.check(&args[0], &Ty::Date);
                self.check(&args[1], &Ty::Date);
                self.check(&args[2], &Ty::list(Ty::Weekday));
                self.env.info(Ty::list(Ty::Date))
            }
            "by" => {
                let bound = self.infer(&args[0], None);
                let value = self.check(&args[1], &Ty::option(bound.ty.base()));
                if bound.ty.base() != Ty::Date && bound.ty.number().is_none() {
                    if bound.ty.is_error() {
                        return bound;
                    }
                    let message = "A bound is a date or a number.";
                    return self.fail(Code::EType, args[0].span, message, "has no order");
                }
                match value.ty {
                    Ty::Option(item) => self.env.info(Ty::By(Box::new(bound.ty.base()), item)),
                    _ => self.env.info(Ty::Error),
                }
            }
            "reached" => {
                let info = self.infer(&args[0], None);
                if !matches!(info.ty, Ty::By(..) | Ty::Error) {
                    let shown = self.show(&info.ty);
                    let message =
                        format!("`reached` tests a bounded result, not {}.", tick(&shown));
                    return self.fail(Code::EType, args[0].span, message, "not a `By`");
                }
                self.env.info(Ty::Bool)
            }
            "fold" => self.fold(args, hint),
            "scan" => self.scan(args, hint),
            "map" => self.map(args, hint),
            "max" | "min" => {
                let a = self.infer(&args[0], hint);
                let b = self.beside(&a, &args[1], hint);
                let b = self.align(expr.site, &a, b, args[1].span);
                let ty = self.join_exprs((&a.ty, &args[0]), (&b.ty, &args[1]));
                if ty.is_error() {
                    return self.env.info(ty);
                }
                if ty.number().is_none() && ty.base() != Ty::Date {
                    let shown = self.show(&ty);
                    let message = format!("{} has no order.", capital(&tick(&shown)));
                    return self.fail(Code::EType, span, message, "not comparable");
                }
                let larger = name == "max";
                let konst = match (&a.konst, &b.konst) {
                    (Some(Const::Num(a)), Some(Const::Num(b))) => {
                        Some(Const::Num(if larger { *a.max(b) } else { *a.min(b) }))
                    }
                    (Some(Const::Date(a)), Some(Const::Date(b))) => {
                        Some(Const::Date(if larger { *a.max(b) } else { *a.min(b) }))
                    }
                    _ => None,
                };
                let iv = if larger { a.iv.max(b.iv) } else { a.iv.min(b.iv) };
                let integral = a.integral && b.integral;
                Info { konst, iv, integral, ..self.env.info(ty) }
            }
            "mean" => {
                let ty = self.law(&args[0]);
                match ty.number() {
                    Some((dom, dim)) => {
                        Info { iv: self.env.interval(&ty), ..self.env.info(Ty::Num(dom, dim)) }
                    }
                    None if ty.is_error() => self.env.info(ty),
                    None => {
                        let shown = self.show(&ty);
                        let message = format!("A law over {} has no mean.", tick(&shown));
                        self.fail(Code::EType, args[0].span, message, "not numeric")
                    }
                }
            }
            "best" | "value" => self.study_result(name, &args[0]),
            "value_of_waiting" => {
                let a = self.study_result("value", &args[0]);
                let b = self.study_result("value", &args[1]);
                for arg in args {
                    if let Some(Ty::Study(s)) =
                        self.infos[arg.site.0 as usize].as_ref().map(|i| &i.ty)
                        && s.rule.name() != "EU"
                    {
                        let message = "Waiting is valued only under `EU`.";
                        self.fail(Code::EType, arg.span, message, "another ranking rule");
                    }
                }
                let ty = self.join_exprs((&a.ty, &args[0]), (&b.ty, &args[1]));
                self.env.info(ty)
            }
            "uniform" | "lognormal90" => {
                let a = self.numeric(&args[0]);
                let b = self.numeric(&args[1]);
                if a.ty.is_error() || b.ty.is_error() {
                    return self.env.info(Ty::Error);
                }
                let ty = self.join_exprs((&a.ty.base(), &args[0]), (&b.ty.base(), &args[1]));
                let Some((_, dim)) = ty.number() else { return self.env.info(Ty::Error) };
                if name == "lognormal90" {
                    self.positive(&a, &args[0], "The lower end of a lognormal range");
                }
                if a.iv.below(b.iv, false) != Some(true) {
                    self.report(
                        Code::ERefinement,
                        span,
                        "The lower bound must be below the upper bound.",
                        "not an increasing range",
                        |d| d.context("predicate", "low < high"),
                    );
                }
                let konst = a.konst.zip(b.konst).map(|(a, b)| Const::Law(builtin, vec![a, b]));
                let support = if name == "uniform" { a.iv.hull(b.iv) } else { nonnegative() };
                Info { konst, iv: support, ..self.env.info(Ty::dist(Ty::Num(Dom::Real, dim))) }
            }
            "simplex" => self.simplex(&args[0]),
            "Bernoulli" | "Beta" | "Uniform01" | "UniformInt" | "Normal" | "Gamma" | "Poisson"
            | "Categorical" => self.distribution(builtin, args, span, hint),
            "UniformIndex" | "WeightedIndex" => self.positions(args),
            "WindowStart" => self.starts(args),
            "GaussianCopula" => self.copula(builtin, args),
            "fact" | "guess" | "preference" | "calibrated" => {
                let what =
                    if name == "fact" || name == "calibrated" { "citation" } else { "rationale" };
                let source = args.len() - 1;
                self.metadata(&args[source], what);
                let info = self.infer(&args[0], hint);
                if name == "calibrated" {
                    let n = self.check(&args[1], &Ty::Int);
                    let count = n.konst.as_ref().and_then(Const::number);
                    if !n.ty.is_error() && count.is_none_or(|n| n < Rational::ONE) {
                        let message = "The sample size is a positive number written in place.";
                        self.fail(Code::EProvenance, args[1].span, message, "missing evidence");
                    }
                }
                if name == "fact" && !info.ty.is_error() && info.konst.is_none() {
                    return self.report(
                        Code::EProvenance,
                        args[0].span,
                        "A fact is a constant with a citation. This value is computed.",
                        "not a constant",
                        |d| {
                            d.help("Mark the constants it is computed from. Their sources carry through.")
                        },
                    );
                }
                info
            }
            "sample" => {
                self.key(&args[0]);
                let drawn = self.drawn(&args[1]);
                self.check(&args[2], &Ty::Event);
                drawn
            }
            "believe" => {
                self.key(&args[0]);
                self.drawn(&args[1])
            }
            "ar1" => {
                self.key(&args[0]);
                self.check(&args[1], &Ty::Date);
                self.check(&args[2], &Ty::Date);
                let rho = self.check(&args[3], &plain);
                let one = Interval::exactly(Rational::ONE);
                self.limit(&args[3], Interval::open(Rational::ONE.neg(), Rational::ONE));
                let inside = rho.iv.below(one, false) == Some(true)
                    && one.neg().below(rho.iv, false) == Some(true);
                if !inside && !rho.ty.is_error() {
                    let known = rho.iv.show();
                    self.report(
                        Code::ERefinement,
                        args[3].span,
                        format!(
                            "A persistence lies strictly between -1 and 1. This is in {known}."
                        ),
                        "not a valid persistence",
                        |d| {
                            d.context("interval", known.clone())
                                .context("predicate", "-1 < self && self < 1")
                        },
                    );
                }
                self.env.info(Ty::plain(Dom::Real))
            }
            "scenario" => {
                let axis = self.axis(&args[0]);
                self.env.info(axis.map_or(Ty::Error, Ty::Nominal))
            }
            "observe" => {
                let info = self.infer(&args[0], None);
                if let Some((_, dim)) = info.ty.number() {
                    let zero = Interval::exactly(Rational::ZERO);
                    if !dim.is_none() {
                        self.mismatch(&plain, &info.ty, args[0].span);
                    } else if zero.below(info.iv, true) != Some(true) {
                        let message = "A likelihood weight cannot be negative.";
                        self.report(
                            Code::ERefinement,
                            args[0].span,
                            message,
                            "not proved nonnegative",
                            |d| d.context("interval", info.iv.show()),
                        );
                    }
                } else if !matches!(info.ty, Ty::Bool | Ty::Error) {
                    self.mismatch(&Ty::Bool, &info.ty, args[0].span);
                }
                self.constant(Ty::Unit, Const::Unit)
            }
            "shadow" => match self.named(&args[0], hir::SymbolKind::Policy) {
                Some(policy) => self.cell(policy, &args[1]),
                None => {
                    self.infer(&args[1], None);
                    self.env.info(Ty::Error)
                }
            },
            "measure" => {
                let sensor = self.named(&args[0], hir::SymbolKind::Sensor);
                self.key(&args[1]);
                self.check(&args[3], &Ty::Date);
                match sensor {
                    Some(sensor) => self.cell(sensor, &args[2]),
                    None => {
                        self.infer(&args[2], None);
                        self.env.info(Ty::Error)
                    }
                }
            }
            "expected" => self.reduced(&args[0]),
            "probability" => {
                let info = self.infer(&args[0], None);
                if !matches!(info.ty, Ty::Bool | Ty::Error) {
                    self.mismatch(&Ty::Bool, &info.ty, args[0].span);
                }
                self.env.info(Ty::Prob(Dom::Any))
            }
            "never" => {
                let info = self.infer(&args[0], None);
                if !matches!(info.ty, Ty::By(..) | Ty::Error) {
                    let hole = || Box::new(Ty::Hole);
                    self.mismatch(&Ty::By(hole(), hole()), &info.ty, args[0].span);
                }
                self.env.info(Ty::Prob(Dom::Any))
            }
            "by_scenario" => {
                let axis = self.axis(&args[0]);
                let info = self.infer(&args[1], None);
                match axis {
                    Some(axis) if !info.ty.is_error() => {
                        self.env.info(Ty::Strata(axis, Box::new(info.ty)))
                    }
                    _ => self.env.info(Ty::Error),
                }
            }
            "assume_prior" => {
                if let Some(axis) = self.axis(&args[0]) {
                    let members = self.env.cardinality(&Ty::Nominal(axis)).unwrap_or(0);
                    self.check(&args[1], &Ty::Simplex(members as u32));
                } else {
                    self.infer(&args[1], None);
                }
                self.infer(&args[2], hint)
            }
            "natural" => {
                self.named(&args[0], hir::SymbolKind::Policy);
                self.infer(&args[1], hint)
            }
            "oracle" => {
                let info = self.infer(&args[0], hint);
                Info { konst: None, ..info }
            }
            "under" => {
                let theory = self.theory(&args[0]);
                let info = self.under(&args[1..]);
                if theory { info } else { self.env.info(Ty::Error) }
            }
            // The theory is CDT.
            "compare_actions" => self.under(args),
            "by_policy" => self.by_policy(args),
            "within" => {
                let a = self.numeric(&args[0]);
                let b = self.numeric(&args[1]);
                let c = self.numeric(&args[2]);
                self.join_exprs((&a.ty, &args[0]), (&b.ty, &args[1]));
                self.join_exprs((&a.ty, &args[0]), (&c.ty, &args[2]));
                let zero = Interval::exactly(Rational::ZERO);
                if zero.below(c.iv, true) != Some(true) && !c.ty.is_error() {
                    let message = "A tolerance cannot be negative.";
                    self.fail(Code::ERefinement, args[2].span, message, "not proved nonnegative");
                }
                self.env.info(Ty::Bool)
            }
            "correlation" => {
                self.reduced(&args[0]);
                self.reduced(&args[1]);
                self.env.info(plain)
            }
            "monotone_increasing" => self.monotone(args),
            _ => match self.library(name, args, span, hint) {
                Some(info) => info,
                None => {
                    let message = format!("`{name}` cannot be called.");
                    self.fail(Code::EType, span, message, "not a function")
                }
            },
        }
    }

    fn study_result(&mut self, name: &str, arg: &Expr) -> Info {
        let info = self.infer(arg, None);
        let study = match info.ty {
            Ty::Study(study) => study,
            Ty::Error => return self.env.info(Ty::Error),
            other => {
                let shown = self.show(&other);
                let message = format!("`{name}` reads a comparison made by `under`.");
                return self.fail(
                    Code::EType,
                    arg.span,
                    message,
                    &format!("this is {}", tick(&shown)),
                );
            }
        };
        if name == "value" {
            if study.rule.name() == "EAdmissible" {
                let message = "E-admissibility keeps a set of policies and gives them no score.";
                return self.report(Code::EType, arg.span, message, "no scalar value", |d| {
                    d.help("Use `best(...)`.")
                });
            }
            return self.env.info(Ty::Num(study.dom, study.outcome));
        }
        let item = match self.env.sig(study.policy) {
            Sig::Cell { param: Ty::Unit, ret } => ret.clone(),
            _ => Ty::Table(study.policy),
        };
        self.env.info(Ty::list(item))
    }

    fn theory(&mut self, expr: &Expr) -> bool {
        let found =
            matches!(&expr.kind, ExprKind::Builtin(b) if b.kind() == omen_hir::BuiltinKind::Theory);
        if !found {
            let message = "The first argument is a decision theory.";
            self.report(Code::EType, expr.span, message, "not a theory", |d| {
                d.help("Use `CDT`, `EDT` or `FDT`.")
            });
        }
        found
    }

    /// The rule, policy and model of a comparison.
    fn under(&mut self, args: &[Expr]) -> Info {
        use omen_hir::BuiltinKind;
        let rule = match &args[0].kind {
            ExprKind::Builtin(b) if b.kind() == BuiltinKind::Rule && b.name() != "CVaR" => Some(*b),
            ExprKind::Call { callee, args: level } => match &callee.kind {
                ExprKind::Builtin(b) if b.name() == "CVaR" && level.len() == 1 => {
                    let info = self.check(&level[0], &Ty::plain(Dom::Any));
                    self.positive(&info, &level[0], "The tail share of `CVaR`");
                    let one = Interval::exactly(Rational::ONE);
                    if info.iv.below(one, true) != Some(true) && !info.ty.is_error() {
                        let message = "The tail share of `CVaR` is at most 1.";
                        self.fail(Code::ERefinement, level[0].span, message, "not proved");
                    }
                    Some(*b)
                }
                ExprKind::Builtin(b) if b.name() == "EAdmissible" && level.len() == 1 => {
                    self.named(&level[0], hir::SymbolKind::Credal);
                    Some(*b)
                }
                _ => None,
            },
            _ => None,
        };
        if rule.is_none() {
            let message = "This is not a ranking rule.";
            self.report(Code::EType, args[0].span, message, "not a rule", |d| {
                d.help("Use `EU`, `CVaR(share)`, `Maximin`, `MinimaxRegret` or `EAdmissible`.")
            });
        }
        let policy = self.searched(&args[1]);
        let outcome = self.reduced(&args[2]);
        match (rule, policy, outcome.ty.number()) {
            (Some(rule), Some(policy), Some((dom, dim))) => {
                self.env.info(Ty::Study(crate::ty::Study { policy, rule, outcome: dim, dom }))
            }
            _ => self.env.info(Ty::Error),
        }
    }

    /// A policy, or a `Grid` of candidates for one.
    fn searched(&mut self, arg: &Expr) -> Option<SymbolId> {
        match &arg.kind {
            ExprKind::Call { callee, args: grid } if matches!(&callee.kind, ExprKind::Builtin(b) if b.name() == "Grid") => {
                self.grid(grid, arg.span)
            }
            _ => self.named(arg, hir::SymbolKind::Policy).inspect(|p| self.tables(*p, arg)),
        }
    }

    /// `by_policy(P, e)`: a result that a report could show by itself.
    fn by_policy(&mut self, args: &[Expr]) -> Info {
        let policy = self.searched(&args[0]);
        let info = self.infer(&args[1], None);
        let table = |t: &Ty| {
            matches!(
                t,
                Ty::Strata(..) | Ty::Study(_) | Ty::ByPolicy(..) | Ty::Dist(_) | Ty::Assertion
            )
        };
        if info.ty.has(&table) {
            let shown = tick(&self.show(&info.ty));
            let message = format!("`by_policy` keeps one result per action, not {shown}.");
            return self.report(Code::EType, args[1].span, message, "already a table", |d| {
                d.help("Put `by_scenario` around it: `by_scenario(S, by_policy(P, ...))`.")
            });
        }
        match policy {
            Some(policy) if !info.ty.is_error() => {
                self.env.info(Ty::ByPolicy(policy, Box::new(info.ty)))
            }
            _ => self.env.info(Ty::Error),
        }
    }

    /// The default search lists every table, so the view must be finite and small.
    fn tables(&mut self, policy: SymbolId, at: &Expr) {
        const LIMIT: u64 = 4096;
        let Sig::Cell { param, ret } = self.env.sig(policy).clone() else { return };
        let name = self.env.hir.symbol(policy).name.clone();
        for (ty, what) in [(&param, "view"), (&ret, "action")] {
            if self.env.cardinality(ty).is_none() && !ty.is_error() {
                let shown = self.show(ty);
                self.report(
                    Code::EPolicy,
                    at.span,
                    format!("`{name}` has {} {what} of type `{shown}`, which has no finite list of values.", if what == "view" { "a" } else { "an" }),
                    "cannot list every table",
                    |d| {
                        d.context("policy", name.clone()).help(
                            "Bucket the values into an enum, or compare chosen rules with `Grid(Policy, params, candidate)`.",
                        )
                    },
                );
                return;
            }
        }
        let (Some(views), Some(actions)) =
            (self.env.cardinality(&param), self.env.cardinality(&ret))
        else {
            return;
        };
        let count =
            (0..views).try_fold(1u64, |n, _| n.checked_mul(actions).filter(|n| *n <= LIMIT));
        if count.is_none() {
            self.report(
                Code::EBudget,
                at.span,
                format!("`{name}` has {actions}^{views} candidate tables. The limit is {LIMIT}."),
                "too many tables",
                |d| {
                    d.context("limit", LIMIT.to_string())
                        .context("usage", format!("{actions}^{views}"))
                        .help("Coarsen the view, or compare chosen rules with `Grid(Policy, params, candidate)`.")
                },
            );
        }
    }

    /// `Grid(Policy, [theta...], candidate)` with `candidate: (theta, view) -> action`.
    fn grid(&mut self, args: &[Expr], span: Span) -> Option<SymbolId> {
        if !self.arity("Grid", args, 3, span) {
            return None;
        }
        let policy = self.named(&args[0], hir::SymbolKind::Policy);
        let candidate = self.named(&args[2], hir::SymbolKind::Fn);
        let params = match candidate.map(|c| self.env.sig(c).clone()) {
            Some(Sig::Fn { params, ret }) if params.len() == 2 => Some((params, ret)),
            Some(Sig::Fn { .. }) => {
                let message = "A candidate takes its parameter and the policy's view.";
                self.fail(Code::EType, args[2].span, message, "wrong number of parameters");
                None
            }
            _ => None,
        };
        let Some((params, ret)) = params else {
            self.infer(&args[1], None);
            return policy;
        };
        let grid = self.check(&args[1], &Ty::list(params[0].clone()));
        match &args[1].kind {
            ExprKind::List(items) if !items.is_empty() => {
                // Parameters known here are compared here. The engine compares
                // the rest once it has their values.
                let known = |e: &Expr| self.infos[e.site.0 as usize].as_ref()?.konst.clone();
                let values: Vec<Option<Const>> = items.iter().map(known).collect();
                let repeated = (1..values.len())
                    .find(|i| values[*i].is_some() && values[..*i].contains(&values[*i]));
                if let Some(i) = repeated.filter(|_| !grid.ty.is_error()) {
                    let message = "This parameter appears twice in the grid.";
                    self.fail(Code::EPolicy, items[i].span, message, "repeated candidate");
                }
            }
            _ => {
                let message = "A grid is a nonempty list written in place.";
                self.fail(Code::EPolicy, args[1].span, message, "candidates must be fixed");
            }
        }
        if let Some(Sig::Cell { param, ret: action }) = policy.map(|p| self.env.sig(p).clone()) {
            if !fits(&param, &params[1]) {
                self.mismatch(&param, &params[1], args[2].span);
            } else if !fits(&ret, &action) {
                self.mismatch(&action, &ret, args[2].span);
            }
        }
        policy
    }

    /// `scan(items, start, |state, item| next)`: every state after the start.
    fn scan(&mut self, args: &[Expr], hint: Option<&Ty>) -> Info {
        let want = match hint {
            Some(Ty::List(state)) => Some((**state).clone()),
            _ => None,
        };
        let state = self.fold(args, want.as_ref()).ty;
        self.per_item(&args[0], state, &args[2])
    }

    /// `map(items, |item| result)`.
    fn map(&mut self, args: &[Expr], hint: Option<&Ty>) -> Info {
        let items = self.infer(&args[0], None);
        let item = match &items.ty {
            Ty::List(item) => (**item).clone(),
            Ty::Error => Ty::Error,
            other => self.mismatch(&Ty::list(Ty::Hole), &other.clone(), args[0].span).ty,
        };
        let ExprKind::Lambda { params, body } = &args[1].kind else {
            let message = "`map` takes a lambda written in place.";
            return self.report(Code::EType, args[1].span, message, "expected a lambda", |d| {
                d.help("Write `map(items, |item| result)`.")
            });
        };
        let [param] = params.as_slice() else {
            let message = "The lambda of a `map` takes one item.";
            return self.fail(Code::EType, args[1].span, message, "expected one parameter");
        };
        self.locals[param.0 as usize] = Some(self.env.info(item));
        let result = match hint {
            Some(Ty::List(want)) if !want.has(&|t| *t == Ty::Hole) => self.check(body, want),
            _ => self.infer(body, None),
        };
        self.infos[args[1].site.0 as usize] = Some(self.env.info(result.ty.clone()));
        self.per_item(&args[0], result.ty, &args[1])
    }

    /// A list with one result for each item of `items`.
    fn per_item(&mut self, items: &Expr, result: Ty, step: &Expr) -> Info {
        let known = self.infos[items.site.0 as usize].clone();
        let source = known.as_ref().and_then(|i| match &i.ty {
            Ty::List(item) | Ty::Vec(item, _) => Some((**item).clone()),
            _ => None,
        });
        let Some(source) = source.filter(|_| !result.is_error()) else {
            return self.env.info(Ty::Error);
        };
        if !self.unrestricted(&source, items.span) || !self.unrestricted(&result, step.span) {
            return self.env.info(Ty::Error);
        }
        let len = known.map(|i| i.len).unwrap_or_default();
        Info { len, ..self.env.info(Ty::list(result)) }
    }

    fn fold(&mut self, args: &[Expr], hint: Option<&Ty>) -> Info {
        let items = self.infer(&args[0], None);
        let item = match &items.ty {
            Ty::List(item) => (**item).clone(),
            Ty::Vec(item, _) => (**item).clone(),
            Ty::Error => Ty::Error,
            other => self.mismatch(&Ty::list(Ty::Hole), &other.clone(), args[0].span).ty,
        };
        let ExprKind::Lambda { params, body } = &args[2].kind else {
            self.infer(&args[1], None);
            let message = "The step is a lambda written in place.";
            return self.report(Code::EType, args[2].span, message, "expected a lambda", |d| {
                d.help("Write `fold(items, start, |acc, item| next)`.")
            });
        };
        if params.len() != 2 {
            self.infer(&args[1], None);
            let message = "The step takes the accumulator and the item.";
            return self.fail(Code::EType, args[2].span, message, "expected two parameters");
        }
        let start = match hint {
            Some(want) if want.base() != Ty::Hole => self.check(&args[1], want),
            _ => self.infer(&args[1], None),
        };
        // The accumulator may need to be wider than its start, as in a sum of
        // quantities from 0. Each candidate is tried without reporting.
        let mut candidates = vec![start.ty.base()];
        if hint.is_some() {
            candidates[0] = start.ty.clone();
        } else if is_zero(&args[1]) && item.number().is_some() {
            candidates.push(item.base());
        }
        let mut index = 0;
        while index < candidates.len() && index < 4 {
            let acc = candidates[index].clone();
            index += 1;
            let mark = self.diagnostics.len();
            let result = self.fold_step(params, body, &acc, &item);
            if self.diagnostics.len() == mark {
                // A start such as `None` takes its element type from the step.
                let open = acc.has(&|t| *t == Ty::Hole)
                    && self.join(&acc, &result.ty).is_some_and(|joined| joined.base() != acc);
                if start.ty.is_error() || !open && fits(&result.ty, &acc) {
                    self.infos[args[2].site.0 as usize] = Some(self.env.info(acc.clone()));
                    return self.env.info(acc);
                }
                if let Some(joined) = self.join(&acc, &result.ty) {
                    let joined = joined.base();
                    if !candidates.contains(&joined) {
                        candidates.push(joined);
                    }
                }
            }
            self.diagnostics.truncate(mark);
        }
        let acc = candidates[0].clone();
        self.fold_step(params, body, &acc, &item);
        self.check(body, &acc);
        self.infos[args[2].site.0 as usize] = Some(self.env.info(acc.clone()));
        // The failed attempt above may repeat itself.
        self.diagnostics.dedup();
        self.env.info(acc)
    }

    fn fold_step(&mut self, params: &[LocalId], body: &Expr, acc: &Ty, item: &Ty) -> Info {
        self.locals[params[0].0 as usize] = Some(self.env.info(acc.clone()));
        self.locals[params[1].0 as usize] = Some(self.env.info(item.clone()));
        self.infer(
            body,
            Some(acc).filter(|a| !a.has(&|t| *t == Ty::Hole)).filter(|_| {
                // Hints would report a mismatch where a wider accumulator might fit.
                matches!(acc, Ty::Nominal(_) | Ty::Option(_) | Ty::List(_) | Ty::Tuple(_))
            }),
        )
    }

    fn monotone(&mut self, args: &[Expr]) -> Info {
        let grid = self.infer(&args[0], None);
        let item = match &grid.ty {
            Ty::List(item) => (**item).clone(),
            Ty::Error => Ty::Error,
            other => self.mismatch(&Ty::list(Ty::Hole), &other.clone(), args[0].span).ty,
        };
        if let Some(Const::List(values)) = &grid.konst {
            let numbers: Option<Vec<_>> = values.iter().map(Const::number).collect();
            if numbers.is_none_or(|v| v.len() < 2 || v.windows(2).any(|w| w[0] >= w[1])) {
                let message = "The grid needs at least two increasing numbers.";
                self.fail(Code::ERefinement, args[0].span, message, "not increasing");
            }
        }
        match &args[1].kind {
            ExprKind::Lambda { params, body } if params.len() == 1 => {
                self.locals[params[0].0 as usize] = Some(self.env.info(item));
                self.numeric(body);
                self.infos[args[1].site.0 as usize] = Some(self.env.info(Ty::Unit));
            }
            _ => {
                let message = "The second argument is a lambda of one parameter.";
                self.fail(Code::EType, args[1].span, message, "expected `|x| ...`");
            }
        }
        self.env.info(Ty::Bool)
    }

    fn simplex(&mut self, arg: &Expr) -> Info {
        let ExprKind::List(items) = &arg.kind else {
            self.infer(arg, None);
            let message = "`simplex` takes a list written in place.";
            return self.fail(Code::EType, arg.span, message, "its length must be known");
        };
        if items.is_empty() {
            let message = "A simplex has at least one weight.";
            return self.fail(Code::ERefinement, arg.span, message, "empty");
        }
        let info = self.check(arg, &Ty::list(Ty::Prob(Dom::Any)));
        if items
            .iter()
            .any(|i| self.infos[i.site.0 as usize].as_ref().is_none_or(|i| i.ty.is_error()))
        {
            return self.env.info(Ty::Error);
        }
        let mut total = Some(Linear::default());
        for item in items {
            total = total.zip(self.linear(item)).and_then(|(a, b)| a.add(&b, Rational::ONE));
        }
        let ty = Ty::Simplex(items.len() as u32);
        match total {
            Some(sum) if sum.terms.is_empty() && sum.constant == Rational::ONE => {
                Info { konst: info.konst, ..self.env.info(ty) }
            }
            Some(sum) if sum.terms.is_empty() => {
                let shown = sum.constant.to_string();
                self.report(
                    Code::ERefinement,
                    arg.span,
                    format!("Weights must sum to 1. These sum to {shown}."),
                    "not a distribution",
                    |d| d.context("sum", shown.clone()).context("predicate", "sum == 1"),
                )
            }
            _ => self.report(
                Code::ERefinement,
                arg.span,
                "Cannot prove that these weights sum to 1.",
                "sum unknown",
                |d| {
                    d.context("predicate", "sum == 1")
                        .help("Write the last weight as `1 - ...` over the others.")
                },
            ),
        }
    }

    /// Reads an expression as a linear form over constants and places.
    fn linear(&self, expr: &Expr) -> Option<Linear> {
        let info = self.infos[expr.site.0 as usize].as_ref()?;
        if let Some(value) = info.konst.as_ref().and_then(Const::number) {
            return Some(Linear { constant: value, terms: Vec::new() });
        }
        if let Some(place) = place(expr) {
            return Some(Linear { constant: Rational::ZERO, terms: vec![(place, Rational::ONE)] });
        }
        match &expr.kind {
            ExprKind::Prim { op, args } => {
                let zero = Linear::default();
                match op {
                    Prim::Neg => zero.add(&self.linear(&args[0])?, Rational::int(-1)),
                    Prim::Add => self.linear(&args[0])?.add(&self.linear(&args[1])?, Rational::ONE),
                    Prim::Sub => {
                        self.linear(&args[0])?.add(&self.linear(&args[1])?, Rational::int(-1))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// A law's `iv` bounds the values it can produce.
    fn distribution(
        &mut self,
        builtin: Builtin,
        args: &[Expr],
        span: Span,
        hint: Option<&Ty>,
    ) -> Info {
        let name = builtin.name();
        let any = Ty::plain(Dom::Any);
        let mut infos = Vec::new();
        let mut support = Interval::default();
        let item = match name {
            "Bernoulli" => {
                infos.push(self.check(&args[0], &Ty::Prob(Dom::Any)));
                Ty::Bool
            }
            "Uniform01" => Ty::Prob(Dom::Real),
            "UniformInt" => {
                let a = self.check(&args[0], &Ty::Int);
                let b = self.check(&args[1], &Ty::Int);
                if a.iv.below(b.iv, true) != Some(true) && !a.ty.is_error() && !b.ty.is_error() {
                    self.report(
                        Code::ERefinement,
                        span,
                        "The lower end must not exceed the upper end.",
                        "not proved an ordered range",
                        |d| d.context("predicate", "low <= high"),
                    );
                }
                support = a.iv.hull(b.iv);
                infos.extend([a, b]);
                Ty::Int
            }
            "Beta" | "Gamma" => {
                for (arg, what) in args.iter().zip(["The first shape", "The second parameter"]) {
                    let info = self.check(arg, &any);
                    self.positive(&info, arg, what);
                    infos.push(info);
                }
                support = nonnegative();
                if name == "Beta" { Ty::Prob(Dom::Any) } else { any }
            }
            "Poisson" => {
                let info = self.check(&args[0], &any);
                self.positive(&info, &args[0], "A rate");
                infos.push(info);
                support = nonnegative();
                Ty::Int
            }
            "Normal" => {
                let mean = self.numeric(&args[0]);
                let variance = self.numeric(&args[1]);
                self.positive(&variance, &args[1], "A variance");
                let (Some((a, dim)), Some((b, squared))) = (mean.ty.number(), variance.ty.number())
                else {
                    return self.env.info(Ty::Error);
                };
                let want = Ty::Num(b, dim.times(&dim, 1));
                if squared != dim.times(&dim, 1) {
                    return self.mismatch(&want, &variance.ty, args[1].span);
                }
                let Some(dom) = a.join(b) else {
                    return self.domains(&mean.ty, &variance.ty, args[1].span);
                };
                infos.extend([mean, variance]);
                Ty::Num(dom, dim)
            }
            _ => {
                let ExprKind::List(items) = &args[0].kind else {
                    self.infer(&args[0], None);
                    self.infer(&args[1], None);
                    let message = "`Categorical` takes its outcomes as a list written in place.";
                    return self.report(
                        Code::EType,
                        args[0].span,
                        message,
                        "its length must be known",
                        |d| {
                            d.help("To draw a row of a table, draw its position: `rows[sample(key, WeightedIndex(rows, w), release)]`.")
                        },
                    );
                };
                let wanted = match hint {
                    Some(Ty::Dist(item)) => Some(Ty::list((**item).clone())),
                    _ => None,
                };
                let outcomes = match &wanted {
                    Some(wanted) => self.check(&args[0], wanted),
                    None => self.infer(&args[0], None),
                };
                if items.is_empty() {
                    let message = "`Categorical` needs at least one outcome.";
                    return self.fail(Code::ERefinement, args[0].span, message, "empty");
                }
                if let Some(Const::List(values)) = &outcomes.konst
                    && let Some(i) = (1..values.len()).find(|i| values[..*i].contains(&values[*i]))
                {
                    let message = "Each outcome appears once.";
                    self.fail(Code::ERefinement, items[i].span, message, "repeated outcome");
                }
                let weights = self.check(&args[1], &Ty::Simplex(items.len() as u32));
                let Ty::List(item) = outcomes.ty.clone() else {
                    return self.env.info(Ty::Error);
                };
                let known = |e: &Expr| self.infos[e.site.0 as usize].as_ref().map(|i| i.iv);
                support = items
                    .iter()
                    .map(|e| known(e).unwrap_or_default())
                    .reduce(Interval::hull)
                    .unwrap_or_default();
                infos.extend([outcomes, weights]);
                *item
            }
        };
        if infos.iter().any(|i| i.ty.is_error()) {
            return self.env.info(Ty::Error);
        }
        let konst = Self::all_const(&infos).map(|args| Const::Law(builtin, args));
        Info { konst, iv: support, family: Some(builtin), ..self.env.info(Ty::dist(item)) }
    }

    /// `GaussianCopula((law, …), correlations)`: a law over tuples.
    fn copula(&mut self, builtin: Builtin, args: &[Expr]) -> Info {
        let laws = self.infer(&args[0], None);
        let matrix = self.check(&args[1], &Ty::list(Ty::list(Ty::plain(Dom::Any))));
        if laws.ty.is_error() || matrix.ty.is_error() {
            return self.env.info(Ty::Error);
        }
        let item = |t: &Ty| match t {
            Ty::Dist(item) if !matches!(item.base(), Ty::Tuple(_) | Ty::Nominal(_)) => {
                Some((**item).clone())
            }
            Ty::Dist(item) => {
                let ordered = matches!(item.base(), Ty::Nominal(_))
                    && self.env.cardinality(&item.base()).is_some();
                ordered.then(|| (**item).clone())
            }
            _ => None,
        };
        let items: Option<Vec<Ty>> = match &laws.ty {
            Ty::Tuple(laws) => laws.iter().map(item).collect(),
            _ => None,
        };
        let Some(items) = items else {
            let shown = tick(&self.show(&laws.ty));
            let message = "`GaussianCopula` links laws of single values, listed as a tuple.";
            let label = format!("this is {shown}");
            return self.report(Code::EType, args[0].span, message, &label, |d| {
                d.help("Write `GaussianCopula((Normal(m, v), Gamma(a, b)), [[1, r], [r, 1]])`.")
            });
        };
        // A sweep moves no correlation out of range.
        let rows = match &args[1].kind {
            ExprKind::List(rows) => rows.as_slice(),
            _ => &[],
        };
        for (i, row) in rows.iter().enumerate() {
            let ExprKind::List(row) = &row.kind else { continue };
            for (_, entry) in row.iter().enumerate().filter(|(j, _)| *j != i) {
                self.limit(entry, Interval::open(Rational::ONE.neg(), Rational::ONE));
            }
        }
        let known = |value: &Const| match value {
            Const::List(rows) => rows
                .iter()
                .map(|row| match row {
                    Const::List(row) => {
                        row.iter().map(|v| v.number().map(|n| n.to_f64())).collect()
                    }
                    _ => None,
                })
                .collect::<Option<Vec<Vec<f64>>>>(),
            _ => None,
        };
        if let Some(rows) = matrix.konst.as_ref().and_then(known) {
            let wrong = if rows.len() == items.len() {
                crate::cholesky(&rows).err()
            } else {
                let (rows, laws) = (rows.len(), items.len());
                Some(format!("This matrix has {rows} rows for {laws} laws."))
            };
            if let Some(why) = wrong {
                let label = "not a correlation matrix of these laws";
                return self.report(Code::ERefinement, args[1].span, why, label, |d| {
                    d.context("predicate", "symmetric, unit diagonal, positive definite")
                });
            }
        }
        let konst = Self::all_const(&[laws, matrix]).map(|args| Const::Law(builtin, args));
        let ty = Ty::dist(Ty::Tuple(items));
        Info { konst, family: Some(builtin), ..self.env.info(ty) }
    }

    // ---- declarations -------------------------------------------------

    pub fn set_local(&mut self, id: LocalId, ty: &Ty) {
        self.locals[id.0 as usize] = Some(self.env.info(ty.clone()));
    }

    /// Resolves parameter types and brings the parameters into scope.
    pub fn params(&mut self, params: &[hir::Param]) -> Vec<Ty> {
        // An epoch may name any parameter, so types come first.
        let types: Vec<Ty> = params
            .iter()
            .map(|p| self.env.resolve(self.module, &p.ty, true, &mut self.diagnostics))
            .collect();
        for (param, ty) in params.iter().zip(&types) {
            self.set_local(param.local, ty);
        }
        for param in params {
            if let Some(epoch) = &param.ty.epoch {
                self.check(epoch, &Ty::Event);
            }
        }
        types
    }

    /// A constant whose value is one hidden draw from a range.
    pub fn uncertain(&mut self, value: &Expr, want: Option<&Ty>) -> Info {
        let info = self.infer(value, want.map(|t| Ty::dist(t.clone())).as_ref());
        let Ty::Dist(item) = &info.ty else { return self.env.info(Ty::Error) };
        let drawn = match &**item {
            Ty::Num(_, dim) => Ty::Num(Dom::Real, dim.clone()),
            other => other.clone(),
        };
        // The bounds of the law hold for whatever it draws.
        let drawn = Info { iv: info.iv, ..self.env.info(drawn) };
        match want {
            Some(want) => self.coerce(drawn, want, value),
            None => drawn,
        }
    }

    /// Members of a source group are plain values, so the group's one citation
    /// covers everything in them.
    pub fn grouped(&mut self, value: &Expr) {
        if let Err(open) = closed(value) {
            self.report(
                Code::EProvenance,
                open.span,
                "A source group holds literal values. This one is computed.",
                "computed here",
                |d| d.help("Move it to a `let` or a function outside the group."),
            );
        }
    }

    // ---- roots --------------------------------------------------------

    /// Checks a reject block, whose last step may be any expression.
    pub fn fragment(&mut self, expr: &Expr) {
        self.infer(expr, None);
    }

    /// Checks the last step of a check, where assertion operators are allowed.
    pub fn assertion(&mut self, expr: &Expr, mode: hir::CheckMode) {
        use hir::CheckMode;
        let operator = |e: &Expr| match &e.kind {
            ExprKind::Call { callee, args } => match &callee.kind {
                ExprKind::Builtin(b) => Some((b.name(), args.clone())),
                _ => None,
            },
            _ => None,
        };
        if let ExprKind::Block { lets, result } = &expr.kind {
            for statement in lets {
                let info = match &statement.ty {
                    Some(ty) => {
                        let ty = self.written(ty);
                        self.check(&statement.value, &ty)
                    }
                    None => {
                        let info = self.infer(&statement.value, None);
                        self.solved(info, statement.value.span)
                    }
                };
                self.irrefutable(&statement.pattern, &info.ty);
                self.bind(&statement.pattern, info);
            }
            self.assertion(result, mode);
        } else {
            match (operator(expr), mode) {
                (Some(("assert_eq", args)), CheckMode::Exact | CheckMode::Always) => {
                    if self.arity("assert_eq", &args, 2, expr.span) {
                        let actual = self.infer(&args[0], None);
                        self.payload(&args[1], &actual.ty);
                    }
                }
                (Some(("when", args)), CheckMode::Always) => {
                    if self.arity("when", &args, 2, expr.span) {
                        self.check(&args[0], &Ty::Bool);
                        self.assume(&args[0], true);
                        self.assertion(&args[1], mode);
                    }
                }
                (Some(("within", args)), CheckMode::Estimate) => {
                    self.check(expr, &Ty::Bool);
                    for arg in args.iter().skip(1) {
                        if closed(arg).is_ok() && self.konst(arg).is_none() {
                            self.fail(
                                Code::EProvenance,
                                arg.span,
                                "An expected value is a constant written in place.",
                                "not a constant",
                            );
                        }
                    }
                }
                (Some(("monotone_increasing", _)), CheckMode::Estimate) => {
                    self.check(expr, &Ty::Bool);
                }
                (_, CheckMode::Estimate) => {
                    self.infer(expr, None);
                    self.report(
                        Code::EType,
                        expr.span,
                        "An estimate check ends in a statistical assertion.",
                        "nothing to estimate",
                        |d| d.help("Use `within(statistic, target, tolerance)` or `monotone_increasing(grid, |x| ...)`."),
                    );
                }
                _ => {
                    self.check(expr, &Ty::Bool);
                }
            }
        }
        self.infos[expr.site.0 as usize] = Some(self.env.info(Ty::Assertion));
    }

    fn konst(&self, expr: &Expr) -> Option<&Const> {
        self.infos[expr.site.0 as usize].as_ref()?.konst.as_ref()
    }

    /// Checks an expected value, which is exempt from marking because it must be
    /// a closed constant.
    fn payload(&mut self, expr: &Expr, actual: &Ty) {
        if let Err(open) = closed(expr) {
            self.infer(expr, None);
            self.report(
                Code::EProvenance,
                open.span,
                "An expected value is a constant written in place: literals, arithmetic and constructors.",
                "not a constant",
                |d| d.help("Write the value itself, or compare with `==` and mark its source."),
            );
            return;
        }
        let mark = self.diagnostics.len();
        let info = if actual.is_error() || actual.has(&|t| *t == Ty::Hole) {
            self.infer(expr, None)
        } else {
            // An expected value may use another scale of the same unit.
            let info = self.infer(expr, Some(actual));
            let to = actual.number().map(|(_, to)| to);
            let factor = to.as_ref().zip(info.ty.number()).and_then(|(to, (_, from))| {
                (from != *to).then(|| self.env.ratio(&from, to)).flatten()
            });
            let info = match (factor, to) {
                (Some(factor), Some(to)) => {
                    let info = self.times(info, factor, &to, expr.span);
                    self.infos[expr.site.0 as usize] = Some(info.clone());
                    info
                }
                _ => info,
            };
            self.coerce(info, actual, expr)
        };
        if info.konst.is_none() && self.diagnostics.len() == mark {
            self.fail(
                Code::EProvenance,
                expr.span,
                "An expected value is a constant written in place: literals, arithmetic and constructors.",
                "not a constant",
            );
        }
    }
}

#[derive(Default)]
struct Linear {
    constant: Rational,
    terms: Vec<(Place, Rational)>,
}

impl Linear {
    fn add(&self, other: &Linear, scale: Rational) -> Option<Linear> {
        let mut terms = self.terms.clone();
        for (place, factor) in &other.terms {
            let factor = factor.mul(scale)?;
            match terms.iter_mut().find(|(p, _)| p == place) {
                Some((_, total)) => *total = total.add(factor)?,
                None => terms.push((place.clone(), factor)),
            }
        }
        terms.retain(|(_, f)| *f != Rational::ZERO);
        Some(Linear { constant: self.constant.add(other.constant.mul(scale)?)?, terms })
    }
}

/// Quotes a type name but not a description.
/// Whether the posterior of this pair can be computed without sampling.
fn closed_form(prior: &str, likelihood: &str) -> bool {
    matches!(
        (prior, likelihood),
        ("Categorical" | "Beta", "Bernoulli") | ("Gamma", "Poisson") | ("Normal", "Normal")
    )
}

fn tick(text: &str) -> String {
    if text.contains(' ') && !text.contains('<') && !text.starts_with('(') {
        format!("a {text}").replace("a an ", "an ").replace("a one ", "one ")
    } else {
        format!("`{text}`")
    }
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}
