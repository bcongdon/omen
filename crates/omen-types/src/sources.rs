//! The source ledger, unmarked magnitudes, and introduction summaries.

use crate::env::{Env, Scales, Sig};
use crate::infer::closed;
use crate::rational::Rational;
use omen_diag::{Code, Diagnostic, Span};
use omen_hir::Standing;
use omen_hir::hir::{
    Definition, Expr, ExprKind, GroupKind, ModuleId, Prim, Scope, SiteId, SymbolId,
};
use std::collections::{BTreeMap, BTreeSet};

/// What a body belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Owner {
    Symbol(SymbolId),
    Provide(u32),
    Require(u32),
    Root(u32),
}

/// One entry of the provenance ledger.
#[derive(Clone, Debug)]
pub struct Source {
    /// Stable ID: a declaration, or the site of an inline marker.
    pub id: String,
    pub kind: Standing,
    /// The citation or rationale.
    pub detail: String,
    /// Sample size behind a calibrated value.
    pub n: Option<u64>,
    pub module: ModuleId,
    pub span: Span,
}

#[derive(Default)]
pub(crate) struct Ledger {
    pub sources: Vec<Source>,
    /// Inline markers and fits.
    pub sites: BTreeMap<(Owner, SiteId), u32>,
    /// Grouped constants, data hooks, and policies as decisions.
    pub symbols: BTreeMap<SymbolId, u32>,
}

fn text(expr: &Expr) -> String {
    match &expr.kind {
        ExprKind::Str(text) => text.clone(),
        _ => String::new(),
    }
}

/// The marker a call applies, if any.
pub(crate) fn marker(expr: &Expr) -> Option<(Standing, &[Expr])> {
    let ExprKind::Call { callee, args } = &expr.kind else { return None };
    let ExprKind::Builtin(b) = &callee.kind else { return None };
    let kind = match b.name() {
        "fact" => Standing::Fact,
        "guess" => Standing::Guess,
        "calibrated" => Standing::Calibrated,
        "preference" => Standing::Preference,
        _ => return None,
    };
    Some((kind, args))
}

impl Ledger {
    fn push(&mut self, source: Source) -> u32 {
        self.sources.push(source);
        self.sources.len() as u32 - 1
    }

    /// Registers sources that declarations create by themselves.
    pub fn declarations(&mut self, env: &Env<'_>) {
        for (index, symbol) in env.hir.symbols.iter().enumerate() {
            let (kind, detail) = match &symbol.def {
                Definition::Const { group: Some(group), .. } => {
                    let group = &env.hir.groups[*group as usize];
                    let kind = match group.kind {
                        GroupKind::Facts => Standing::Fact,
                        GroupKind::Guesses => Standing::Guess,
                        GroupKind::Preferences => Standing::Preference,
                    };
                    (kind, group.text.clone())
                }
                Definition::Data { .. } => (Standing::Fact, format!("data hook {}", symbol.id)),
                Definition::Credal(credal) => (Standing::Guess, credal.rationale.clone()),
                Definition::Policy(_) => {
                    (Standing::Decision, format!("choice made by {}", symbol.name))
                }
                _ => continue,
            };
            let source = Source {
                id: symbol.id.clone(),
                kind,
                detail,
                n: None,
                module: symbol.module,
                span: symbol.span,
            };
            let entry = self.push(source);
            self.symbols.insert(SymbolId(index as u32), entry);
        }
    }

    /// Registers the inline markers and fits of one body.
    pub fn body(&mut self, owner: Owner, module: ModuleId, scope: &Scope, expr: &Expr) {
        let mut queue = vec![expr];
        while let Some(expr) = queue.pop() {
            queue.extend(expr.children());
            let (kind, detail, n) = match (marker(expr), &expr.kind) {
                (Some((kind, args)), _) if args.len() >= 2 => {
                    let count = match (&args[1].kind, kind) {
                        (ExprKind::Number { text, .. }, Standing::Calibrated) => text.parse().ok(),
                        _ => None,
                    };
                    (kind, text(&args[args.len() - 1]), count)
                }
                (_, ExprKind::Update { .. }) => {
                    (Standing::Calibrated, "conjugate update from a log".into(), None)
                }
                _ => continue,
            };
            let source = Source {
                id: scope.site(expr.site).id.clone(),
                kind,
                detail,
                n,
                module,
                span: expr.span,
            };
            let entry = self.push(source);
            self.sites.insert((owner, expr.site), entry);
        }
    }
}

/// Finds numbers that no marker covers. Constant arithmetic folds first, and
/// 0, 1 and 2 are free.
pub(crate) fn magnitudes(
    env: &Env<'_>,
    module: ModuleId,
    expr: &Expr,
    scales: &Scales,
) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    if let Some(value) = fold(expr, scales, &mut found) {
        flag(value, expr, &mut found);
    }
    found
        .into_iter()
        .map(|(value, span)| {
            env.error(
                module,
                Code::EProvenance,
                span,
                format!("Where does {value} come from? Numbers other than 0, 1 and 2 need a source."),
                "unmarked number",
            )
            .context("value", value.to_string())
            .help("If it is documented, write `fact(value, \"citation\")` with the real citation.")
            .help("If it is your estimate, write `guess(value, \"why\")`. For a value judgment use `preference`.")
        })
        .collect()
}

fn flag(value: Rational, expr: &Expr, found: &mut Vec<(Rational, Span)>) {
    if value.abs() > Rational::int(2) || !value.is_integer() {
        found.push((value, expr.span));
    }
}

/// An integer literal, possibly negated.
pub(crate) fn written_integer(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Number { text, unit } => unit.is_none() && !text.contains('.'),
        ExprKind::Prim { op: Prim::Neg, args } => written_integer(&args[0]),
        _ => false,
    }
}

/// Value of an unmarked constant, or `None` after reporting constants inside.
fn fold(expr: &Expr, scales: &Scales, found: &mut Vec<(Rational, Span)>) -> Option<Rational> {
    if let ExprKind::Number { text, .. } = &expr.kind {
        return Rational::parse(text);
    }
    if marker(expr).is_some() {
        return None;
    }
    if let ExprKind::Prim { op: Prim::Index | Prim::Blocks | Prim::Joined, args } = &expr.kind {
        // A position written in place names an item, not a magnitude.
        for arg in args.iter().filter(|a| !written_integer(a)) {
            if let Some(value) = fold(arg, scales, found) {
                flag(value, arg, found);
            }
        }
        return None;
    }
    if let ExprKind::Prim { op, args } = &expr.kind {
        let values: Vec<Option<Rational>> = args.iter().map(|a| fold(a, scales, found)).collect();
        let result = match (op, values.as_slice()) {
            // Different scales: their numerals do not add up, so each stands alone.
            _ if scales.contains_key(&expr.site) => None,
            (Prim::Neg, [Some(a)]) => Some(a.neg()),
            (Prim::Add, [Some(a), Some(b)]) => a.add(*b),
            (Prim::Sub, [Some(a), Some(b)]) => a.sub(*b),
            (Prim::Mul, [Some(a), Some(b)]) => a.mul(*b),
            (Prim::Div, [Some(a), Some(b)]) => a.div(*b),
            _ => None,
        };
        if result.is_none() {
            for (value, arg) in values.into_iter().zip(args) {
                if let Some(value) = value {
                    flag(value, arg, found);
                }
            }
        }
        return result;
    }
    if let ExprKind::Call { callee, args } = &expr.kind
        && let ExprKind::Builtin(b) = &callee.kind
    {
        // The written power of something computed is part of the formula,
        // as `x * x * x` is. A constant base still needs sources.
        if b.name() == "pow" && written_integer(&args[1]) {
            let base = fold(&args[0], scales, found)?;
            flag(base, &args[0], found);
            let exponent = fold(&args[1], scales, found)?;
            flag(exponent, &args[1], found);
            return None;
        }
        // Expected values are checked as closed constants instead.
        let checked = match b.name() {
            "assert_eq" => 1,
            "get" if args.len() == 2 && written_integer(&args[1]) => 1,
            "window" if args.len() == 3 && written_integer(&args[1]) => {
                for arg in [&args[0], &args[2]] {
                    if let Some(value) = fold(arg, scales, found) {
                        flag(value, arg, found);
                    }
                }
                0
            }
            "within" if args.iter().skip(1).all(|a| closed(a).is_ok()) => 1,
            _ => args.len(),
        };
        for arg in &args[..checked.min(args.len())] {
            if let Some(value) = fold(arg, scales, found) {
                flag(value, arg, found);
            }
        }
        return None;
    }
    for child in expr.children() {
        if let Some(value) = fold(child, scales, found) {
            flag(value, child, found);
        }
    }
    None
}

/// Sources a body brings in by itself or through anything it names. Formal
/// inputs contribute nothing, so this is never a difference of two sets.
#[derive(Clone, Debug, Default)]
pub(crate) struct Introductions(pub Vec<BTreeMap<u32, Option<SymbolId>>>);

impl Introductions {
    pub fn new(count: usize) -> Self {
        Introductions(vec![BTreeMap::new(); count])
    }

    /// Records one definition. Everything it names must be recorded already.
    /// Each source remembers the name that brought it in.
    pub fn define(&mut self, id: SymbolId, body: Option<&Expr>, ledger: &Ledger) {
        let mut set: BTreeMap<u32, Option<SymbolId>> = BTreeMap::new();
        if let Some(own) = ledger.symbols.get(&id) {
            set.insert(*own, None);
        }
        let mut queue: Vec<&Expr> = body.into_iter().collect();
        while let Some(expr) = queue.pop() {
            queue.extend(expr.children());
            if let Some(source) = ledger.sites.get(&(Owner::Symbol(id), expr.site)) {
                set.entry(*source).or_insert(None);
            }
            if let ExprKind::Symbol(used) | ExprKind::ReadData(used) = expr.kind {
                self.include(&mut set, used);
            }
            if let ExprKind::Decide { policy, .. } = expr.kind {
                self.include(&mut set, policy);
            }
        }
        self.0[id.0 as usize] = set;
    }

    fn include(&self, set: &mut BTreeMap<u32, Option<SymbolId>>, used: SymbolId) {
        for source in self.0[used.0 as usize].keys() {
            set.entry(*source).or_insert(Some(used));
        }
    }

    /// Names between a definition and the source it introduces.
    fn route(&self, from: SymbolId, source: u32) -> Vec<SymbolId> {
        let mut route = vec![from];
        while let Some(Some(next)) = self.0[route[route.len() - 1].0 as usize].get(&source) {
            route.push(*next);
        }
        route
    }

    /// Checks `introduces {Kind, ...}`.
    pub fn check(
        &self,
        env: &Env<'_>,
        ledger: &Ledger,
        id: SymbolId,
        allowed: &[Standing],
        ret: Span,
    ) -> Option<Diagnostic> {
        let (source, _) = self.0[id.0 as usize]
            .iter()
            .find(|(s, _)| !allowed.contains(&ledger.sources[**s as usize].kind))?;
        let source_info = &ledger.sources[*source as usize];
        let symbol = env.hir.symbol(id);
        let route: Vec<&str> =
            self.route(id, *source).iter().map(|s| env.hir.symbol(*s).name.as_str()).collect();
        let kinds: BTreeSet<&str> = allowed.iter().map(|k| k.as_str()).collect();
        let kinds = kinds.into_iter().collect::<Vec<_>>().join(", ");
        let kind = source_info.kind.as_str();
        Some(
            env.error(
                symbol.module,
                Code::EProvenance,
                symbol.span,
                format!(
                    "`{}` may introduce only {{{kinds}}}, but its body brings in a {kind}.",
                    symbol.name
                ),
                format!("introduces a {kind}"),
            )
            .related(env.source(source_info.module), source_info.span, format!("this {kind}"))
            .related(env.source(symbol.module), ret, "the declared bound follows this type")
            .context("source", source_info.id.clone())
            .context("allowed", kinds.clone())
            .context("path", route.join(" -> "))
            .help("Take the value as a parameter. Inputs keep their own sources and do not count here.")
            .help(format!("If the {kind} belongs in this function, add it to `introduces`.")),
        )
    }
}

/// Whether a constant names a hidden draw rather than a point.
pub(crate) fn uncertain(env: &Env<'_>, id: SymbolId) -> bool {
    matches!(env.sig(id), Sig::Const { uncertain: true, .. })
}
