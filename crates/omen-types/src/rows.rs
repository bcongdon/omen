//! Effect rows, their handlers, and how often a policy can act.

use crate::env::{Env, Sig};
use crate::sources::uncertain;
use omen_diag::{Code, Diagnostic, Span};
use omen_hir::EffectLabel;
use omen_hir::hir::{Definition, Effect, Expr, ExprKind, ModuleId, SymbolId};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

/// One effect a computation may perform.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Label {
    Sample,
    Believe,
    Observe,
    Data(SymbolId),
    Scenario(SymbolId),
    Decide(SymbolId),
    Link(SymbolId),
}

impl Label {
    pub fn show(self, program: &omen_hir::hir::Program) -> String {
        let indexed = |name: &str, id: SymbolId| format!("{name}<{}>", program.symbol(id).id);
        match self {
            Label::Sample => "Sample".into(),
            Label::Believe => "Believe".into(),
            Label::Observe => "Observe".into(),
            Label::Data(id) => indexed("Data", id),
            Label::Scenario(id) => indexed("Scenario", id),
            Label::Decide(id) => indexed("Decide", id),
            Label::Link(id) => indexed("Link", id),
        }
    }

    fn is_random(self) -> bool {
        matches!(self, Label::Sample | Label::Believe | Label::Observe)
    }
}

pub type Row = BTreeSet<Label>;

/// More acts than any program performs.
const MANY: u32 = u32::MAX;

pub(crate) struct Rows<'c, 'a> {
    env: &'c Env<'a>,
    /// Inferred rows by symbol. A policy's row is that of its natural body.
    pub rows: Vec<Row>,
    /// Acts of a policy per call of a function.
    counts: RefCell<BTreeMap<(SymbolId, SymbolId), u32>>,
    pub diagnostics: Vec<Diagnostic>,
}

struct Walk<'w> {
    module: ModuleId,
    /// Scenario axes an enclosing `by_scenario` fixes.
    bound: Vec<SymbolId>,
    out: &'w mut Vec<Diagnostic>,
}

pub(crate) fn list(row: impl IntoIterator<Item = Label>, env: &Env<'_>) -> String {
    row.into_iter().map(|l| l.show(env.hir)).collect::<Vec<_>>().join(", ")
}

impl<'c, 'a> Rows<'c, 'a> {
    pub fn new(env: &'c Env<'a>) -> Self {
        let rows = vec![Row::new(); env.hir.symbols.len()];
        Rows { env, rows, counts: RefCell::default(), diagnostics: Vec::new() }
    }

    /// Infers one body and reports handler errors inside it.
    pub fn infer(&mut self, module: ModuleId, expr: &Expr) -> Row {
        let mut out = std::mem::take(&mut self.diagnostics);
        let row = self.row(expr, &mut Walk { module, bound: Vec::new(), out: &mut out });
        self.diagnostics = out;
        row
    }

    pub fn define(&mut self, id: SymbolId) {
        let symbol = self.env.hir.symbol(id);
        let module = symbol.module;
        let index = id.0 as usize;
        let refuse = |code, row: Row, env: &Env<'a>, what: &str, help: &str| {
            if row.is_empty() {
                return None;
            }
            let labels = list(row, env);
            Some(
                env.error(
                    module,
                    code,
                    symbol.span,
                    format!("{what} performs {labels}."),
                    "not pure",
                )
                .context("effects", labels)
                .help(help),
            )
        };
        let problem = match &symbol.def {
            Definition::Const { value, .. } => {
                let row = self.infer(module, value);
                if uncertain(self.env, id) {
                    self.rows[index] = Row::from([Label::Believe]);
                }
                let what = format!("The constant `{}`", symbol.name);
                refuse(
                    Code::EEffect,
                    row,
                    self.env,
                    &what,
                    "Make it a function, so each world runs it.",
                )
            }
            Definition::Fn(f) => {
                let row = self.infer(module, &f.body);
                self.rows[index] = row.clone();
                match &f.needs {
                    Some(needs) => self.bound(id, &row, needs),
                    None => None,
                }
            }
            Definition::Policy(p) => {
                let row = self.infer(module, &p.body);
                self.rows[index] = row.clone();
                let nested: Row = row
                    .iter()
                    .copied()
                    .filter(|l| matches!(l, Label::Decide(_) | Label::Link(_)))
                    .collect();
                let observed: Row = row.into_iter().filter(|l| *l == Label::Observe).collect();
                let what = format!("The policy `{}`", symbol.name);
                let help =
                    "A policy body describes one choice from its view and its own random draws.";
                refuse(Code::EPolicy, nested, self.env, &what, help)
                    .or_else(|| refuse(Code::EEffect, observed, self.env, &what, help))
            }
            Definition::Sensor(s) => {
                let row = self.infer(module, &s.body);
                let what = format!("The sensor `{}`", symbol.name);
                let help = "A sensor computes a law from its one input. `measure` makes the draw.";
                refuse(Code::EEffect, row, self.env, &what, help)
            }
            _ => None,
        };
        self.diagnostics.extend(problem);
    }

    /// Labels a written row allows, with `DataOf` expanded.
    pub fn allowed(&self, needs: &[Effect]) -> Row {
        let mut row = Row::new();
        for effect in needs {
            let label = match (effect.label, effect.index) {
                (EffectLabel::Sample, _) => Label::Sample,
                (EffectLabel::Believe, _) => Label::Believe,
                (EffectLabel::Observe, _) => Label::Observe,
                (EffectLabel::Data, Some(id)) => Label::Data(id),
                (EffectLabel::Scenario, Some(id)) => Label::Scenario(id),
                (EffectLabel::Decide, Some(id)) => Label::Decide(id),
                (EffectLabel::Link, Some(id)) => Label::Link(id),
                (EffectLabel::DataOf, Some(id)) => {
                    let data = |l: &&Label| matches!(l, Label::Data(_));
                    row.extend(self.rows[id.0 as usize].iter().filter(data).copied());
                    continue;
                }
                _ => continue,
            };
            row.insert(label);
        }
        row
    }

    fn bound(&self, id: SymbolId, row: &Row, needs: &[Effect]) -> Option<Diagnostic> {
        let allowed = self.allowed(needs);
        let extra: Row = row.difference(&allowed).copied().collect();
        if extra.is_empty() {
            return None;
        }
        let symbol = self.env.hir.symbol(id);
        let private = extra.iter().find_map(|l| match l {
            Label::Data(hook) => {
                let hook = self.env.hir.symbol(*hook);
                (!hook.public && hook.module != symbol.module).then(|| hook.id.clone())
            }
            _ => None,
        });
        let labels = list(extra, self.env);
        let mut d = self
            .env
            .error(
                symbol.module,
                Code::EEffect,
                symbol.span,
                format!(
                    "`{}` also performs {labels}, which its `needs` row leaves out.",
                    symbol.name
                ),
                "row too small",
            )
            .context("missing", labels)
            .context("declared", list(allowed, self.env))
            .context("inferred", list(row.iter().copied(), self.env));
        if let Some(hook) = private {
            d = d.help(format!(
                "`{hook}` is private. Name the imported function that reads it: `DataOf<module.function>`."
            ));
        }
        Some(d.help("Add the missing labels, or delete the whole `needs` clause to infer it."))
    }

    fn row(&self, expr: &Expr, walk: &mut Walk<'_>) -> Row {
        let named = |id: SymbolId| self.rows[id.0 as usize].clone();
        let args = |args: &[Expr], walk: &mut Walk<'_>| {
            let mut row = Row::new();
            for arg in args {
                row.extend(self.row(arg, walk));
            }
            row
        };
        match &expr.kind {
            ExprKind::Symbol(id) => match self.env.hir.symbol(*id).def {
                Definition::Const { .. } => named(*id),
                _ => Row::new(),
            },
            ExprKind::ReadData(id) => Row::from([Label::Data(*id)]),
            ExprKind::Call { callee, args: given } => {
                let mut row = args(given, walk);
                match &callee.kind {
                    ExprKind::Symbol(id) => row.extend(named(*id)),
                    ExprKind::Builtin(b) if b.name() == "correlation" => {
                        row = self.reduce(row, "correlation", expr.span, walk);
                    }
                    _ => row.extend(self.row(callee, walk)),
                }
                row
            }
            ExprKind::Perform { op, args: given } => {
                let mut row = args(given, walk);
                match (op.name(), given.first().map(|a| &a.kind)) {
                    ("sample" | "ar1" | "measure", _) => {
                        row.insert(Label::Sample);
                    }
                    ("believe", _) => {
                        row.insert(Label::Believe);
                    }
                    ("observe", _) => {
                        row.insert(Label::Observe);
                    }
                    ("scenario", Some(ExprKind::Symbol(id))) => {
                        row.insert(Label::Scenario(*id));
                    }
                    ("shadow", Some(ExprKind::Symbol(id))) => {
                        row.insert(Label::Link(*id));
                        row.extend(named(*id));
                    }
                    _ => {}
                }
                row
            }
            ExprKind::Decide { epoch, policy, view } => {
                let mut row = self.row(epoch, walk);
                row.extend(self.row(view, walk));
                row.insert(Label::Decide(*policy));
                row.extend(named(*policy));
                row
            }
            ExprKind::Belief { value, epoch } => {
                let mut row = self.row(value, walk);
                row.retain(|l| !l.is_random());
                row.extend(self.row(epoch, walk));
                row
            }
            ExprKind::Handle { handler, args: given } => {
                self.handle(handler.name(), given, expr.span, walk)
            }
            _ => {
                let mut row = Row::new();
                for child in expr.children() {
                    row.extend(self.row(child, walk));
                }
                row
            }
        }
    }

    /// Integrates probability laws. Anything without a law must be gone.
    fn reduce(&self, mut row: Row, name: &str, span: Span, walk: &mut Walk<'_>) -> Row {
        let bound = walk.bound.clone();
        let axis = row.iter().find_map(|l| match l {
            Label::Scenario(id) if !bound.contains(id) => Some(*id),
            _ => None,
        });
        if let Some(axis) = axis {
            walk.out.push(self.unweighted(axis, name, span, walk.module));
        }
        let policy = row.iter().find(|l| matches!(l, Label::Decide(_) | Label::Link(_)));
        if let Some(label) = policy {
            walk.out.push(self.unhandled(*label, span, walk.module));
        }
        row.retain(|l| match l {
            Label::Data(_) => true,
            Label::Scenario(id) => bound.contains(id),
            _ => false,
        });
        row
    }

    fn unweighted(&self, axis: SymbolId, name: &str, span: Span, module: ModuleId) -> Diagnostic {
        let axis = &self.env.hir.symbol(axis).name;
        self.env
            .error(
                module,
                Code::EScenario,
                span,
                format!("`{name}` would need weights for `{axis}`, which has none."),
                format!("unweighted Scenario<{axis}>"),
            )
            .context("scenario", axis.clone())
            .help(format!("Keep one result per case with `by_scenario({axis}, ...)` around it."))
            .help(format!(
                "If you have a justified prior, bind it: `assume_prior({axis}, weights, ...)`."
            ))
            .help("To compare policies without a prior, use a robust rule such as `MinimaxRegret`.")
    }

    fn unhandled(&self, label: Label, span: Span, module: ModuleId) -> Diagnostic {
        let shown = label.show(self.env.hir);
        let (message, policy) = match label {
            Label::Link(id) => {
                let name = self.env.hir.symbol(id).name.clone();
                (
                    format!(
                        "A linked read of `{name}` escapes. Nothing here says which `{name}` it reads."
                    ),
                    name,
                )
            }
            Label::Decide(id) => {
                let name = self.env.hir.symbol(id).name.clone();
                (format!("`{name}` still has a choice to make here."), name)
            }
            _ => (format!("{shown} is not handled here."), String::new()),
        };
        let d = self
            .env
            .error(module, Code::EEffect, span, message, format!("leaves {shown}"))
            .context("effects", shown)
            .help(format!(
                "Compare choices with `under(CDT, EU, {policy}, ...)` around the whole model."
            ));
        match label {
            Label::Link(_) => {
                d.help(format!("To read the policy as written, use `natural({policy}, ...)`."))
            }
            _ => d,
        }
    }

    fn handle(&self, name: &str, args: &[Expr], span: Span, walk: &mut Walk<'_>) -> Row {
        let symbol = |i: usize| match args.get(i).map(|a| &a.kind) {
            Some(ExprKind::Symbol(id)) => Some(*id),
            _ => None,
        };
        let Some(last) = args.last() else { return Row::new() };
        match name {
            "by_scenario" => {
                let axis = symbol(0);
                walk.bound.extend(axis);
                let mut row = self.row(last, walk);
                if let Some(axis) = axis {
                    walk.bound.pop();
                    row.remove(&Label::Scenario(axis));
                }
                row
            }
            "assume_prior" => {
                let mut row = self.row(last, walk);
                if let Some(axis) = symbol(0) {
                    row.remove(&Label::Scenario(axis));
                }
                row.insert(Label::Believe);
                row.extend(self.row(&args[1], walk));
                row
            }
            "natural" => {
                let mut row = self.row(last, walk);
                if let Some(policy) = symbol(0) {
                    if row.remove(&Label::Decide(policy)) {
                        let name = &self.env.hir.symbol(policy).name;
                        walk.out.push(
                            self.env
                                .error(
                                    walk.module,
                                    Code::EPolicy,
                                    span,
                                    format!("`natural` only reads `{name}`, but this model also lets it act."),
                                    "contains the act",
                                )
                                .context("policy", name.clone())
                                .help("Use `under(...)` to compare its choices."),
                        );
                    }
                    row.remove(&Label::Link(policy));
                }
                row
            }
            "under" | "compare_actions" | "by_policy" => match args {
                [.., policy, model] => {
                    let rule = args.len().checked_sub(3).map(|at| &args[at]);
                    self.compare(name, rule, policy, model, span, walk)
                }
                _ => Row::new(),
            },
            "expected" | "probability" | "never" | "variance" | "stddev" => {
                let row = self.row(last, walk);
                self.reduce(row, name, span, walk)
            }
            _ => {
                let mut row = Row::new();
                for arg in args {
                    row.extend(self.row(arg, walk));
                }
                row
            }
        }
    }

    /// The parts of `under` or `compare_actions`, or those of `by_policy`, which
    /// has no rule.
    fn compare(
        &self,
        name: &str,
        rule: Option<&Expr>,
        search: &Expr,
        model: &Expr,
        span: Span,
        walk: &mut Walk<'_>,
    ) -> Row {
        let mut row = self.row(model, walk);
        let Some(policy) = policy_of(search) else { return Row::new() };
        if name != "under" && row.contains(&Label::Link(policy)) {
            walk.out.push(self.linked(name, policy, span, walk.module));
        }
        if let Some((rule, credal)) = rule.and_then(|r| Some((r, credal_of(r)?))) {
            walk.out.extend(self.covers(credal, &row, rule.span, walk));
        }
        let robust = rule.is_some_and(|rule| {
            matches!(rule_name(rule), "Maximin" | "MinimaxRegret" | "EAdmissible")
        });
        let call = name;
        let name = &self.env.hir.symbol(policy).name;
        let count = self.acts(model, policy);
        if count != 1 {
            let mut sites = Vec::new();
            self.act_sites(model, walk.module, policy, &mut sites, &mut BTreeSet::new());
            let (message, label, help) = if count == 0 {
                (
                    format!("This model never asks `{name}` to choose."),
                    "no act to replace",
                    format!("Add `decide @ day {name}(view)` where the choice happens."),
                )
            } else {
                (
                    format!("`{name}` may act more than once in one world. A comparison replaces a single act."),
                    "several acts",
                    "Bind the choice once with `let` and reuse it, or put the acts in separate branches.".into(),
                )
            };
            let mut d = self
                .env
                .error(walk.module, Code::EPolicy, model.span, message, label)
                .context("policy", name.clone())
                .context(
                    "acts",
                    if count == MANY { "unbounded".into() } else { count.to_string() },
                );
            for (module, span) in sites.into_iter().take(4) {
                d = d.related(self.env.source(module), span, "acts here");
            }
            walk.out.push(d.help(help));
        }
        row.remove(&Label::Decide(policy));
        row.remove(&Label::Link(policy));
        if robust {
            row.retain(|l| !matches!(l, Label::Scenario(_)));
        }
        let mut row = self.reduce(row, call, span, walk);
        // A tail share is computed outside the model, so its effects stay.
        if let Some(rule) = rule
            && let (ExprKind::Call { args: level, .. }, "CVaR") = (&rule.kind, rule_name(rule))
        {
            row.extend(level.iter().flat_map(|a| self.row(a, walk)));
        }
        if let ExprKind::Call { args: grid, .. } = &search.kind {
            if let Some(ExprKind::Symbol(candidate)) = grid.get(2).map(|a| &a.kind) {
                let extra = &self.rows[candidate.0 as usize];
                if !extra.is_empty() {
                    let labels = list(extra.iter().copied(), self.env);
                    let name = &self.env.hir.symbol(*candidate).name;
                    let message = format!("The candidate `{name}` performs {labels}.");
                    walk.out.push(
                        self.env
                            .error(walk.module, Code::EEffect, grid[2].span, message, "not pure")
                            .context("effects", labels)
                            .help("A candidate rule sees only its parameter and the view."),
                    );
                }
            }
            row.extend(grid.get(1).map(|g| self.row(g, walk)).unwrap_or_default());
        }
        row
    }

    /// A credal set bounds exactly the scenarios its comparison leaves open.
    fn covers(
        &self,
        credal: SymbolId,
        row: &Row,
        span: Span,
        walk: &Walk<'_>,
    ) -> Option<Diagnostic> {
        let Sig::Credal(set) = self.env.sig(credal) else { return None };
        let open: BTreeSet<SymbolId> = row
            .iter()
            .filter_map(|l| match l {
                Label::Scenario(id) if !walk.bound.contains(id) => Some(*id),
                _ => None,
            })
            .collect();
        let bounded: BTreeSet<SymbolId> = set.axes.iter().copied().collect();
        if open == bounded {
            return None;
        }
        let name = &self.env.hir.symbol(credal).name;
        let names = |axes: Vec<&SymbolId>| {
            let names = axes.into_iter().map(|a| self.env.hir.symbol(*a).name.as_str());
            names.collect::<Vec<_>>().join(", ")
        };
        let missing = names(open.difference(&bounded).collect());
        let extra = names(bounded.difference(&open).collect());
        let mut problems = Vec::new();
        if !missing.is_empty() {
            problems.push(format!("does not bound {missing}, which the model leaves open"));
        }
        if !extra.is_empty() {
            problems.push(format!("bounds {extra}, which the model does not leave open"));
        }
        let message = format!("`{name}` {}.", problems.join(", and "));
        let mut d = self
            .env
            .error(walk.module, Code::EScenario, span, message, "wrong axes")
            .help("List in `credal` exactly the scenarios the compared model reads.");
        for (key, value) in [("missing", missing), ("extra", extra)] {
            if !value.is_empty() {
                d = d.context(key, value);
            }
        }
        Some(d)
    }

    /// `compare_actions` and `by_policy` hide the theory, so they take only
    /// models where all agree.
    fn linked(&self, call: &str, policy: SymbolId, span: Span, module: ModuleId) -> Diagnostic {
        let name = &self.env.hir.symbol(policy).name;
        let message = format!(
            "This model reads a linked prediction of `{name}`, so the decision theories differ."
        );
        let d = self
            .env
            .error(module, Code::EPolicy, span, message, "needs a named theory")
            .context("policy", name.clone());
        if call == "by_policy" {
            return d.help(format!(
                "`by_policy` names no theory. Rank with `under(CDT | EDT | FDT, rule, {name}, ...)`, or report the model with each action written in place."
            ));
        }
        d.help(format!("Choose one with `under(CDT | EDT | FDT, rule, {name}, ...)`."))
    }

    /// Most acts of `policy` in one world.
    fn acts(&self, expr: &Expr, policy: SymbolId) -> u32 {
        let sum = |items: Vec<&Expr>| {
            items.into_iter().fold(0u32, |n, e| n.saturating_add(self.acts(e, policy)))
        };
        match &expr.kind {
            ExprKind::Decide { epoch, policy: acting, view } => {
                sum(vec![epoch, view]).saturating_add(u32::from(*acting == policy))
            }
            ExprKind::Case { scrutinee, arms, .. } => {
                let most = arms.iter().map(|a| self.acts(&a.body, policy)).max().unwrap_or(0);
                self.acts(scrutinee, policy).saturating_add(most)
            }
            ExprKind::Call { callee, args } => {
                let own = match &callee.kind {
                    ExprKind::Symbol(id)
                        if self.rows[id.0 as usize].contains(&Label::Decide(policy)) =>
                    {
                        let known = self.counts.borrow().get(&(*id, policy)).copied();
                        known.unwrap_or_else(|| {
                            let count = match &self.env.hir.symbol(*id).def {
                                Definition::Fn(f) => self.acts(&f.body, policy),
                                _ => 0,
                            };
                            self.counts.borrow_mut().insert((*id, policy), count);
                            count
                        })
                    }
                    ExprKind::Builtin(b)
                        if matches!((b.name(), args.len()), ("fold" | "scan", 3) | ("map", 2)) =>
                    {
                        let (step, before) = args.split_last().expect("a step");
                        let step = self.acts(step, policy);
                        let times = match &args[0].kind {
                            ExprKind::List(items) => items.len() as u32,
                            _ => MANY,
                        };
                        let step = if step == 0 { 0 } else { step.saturating_mul(times) };
                        return sum(before.iter().collect()).saturating_add(step);
                    }
                    _ => self.acts(callee, policy),
                };
                sum(args.iter().collect()).saturating_add(own)
            }
            _ => sum(expr.children()),
        }
    }

    fn act_sites(
        &self,
        expr: &Expr,
        module: ModuleId,
        policy: SymbolId,
        out: &mut Vec<(ModuleId, Span)>,
        seen: &mut BTreeSet<SymbolId>,
    ) {
        match &expr.kind {
            ExprKind::Decide { policy: acting, .. } if *acting == policy => {
                if !out.contains(&(module, expr.span)) {
                    out.push((module, expr.span));
                }
            }
            ExprKind::Symbol(id) if seen.insert(*id) => {
                if let Definition::Fn(f) = &self.env.hir.symbol(*id).def
                    && self.rows[id.0 as usize].contains(&Label::Decide(policy))
                {
                    let module = self.env.hir.symbol(*id).module;
                    self.act_sites(&f.body, module, policy, out, seen);
                }
            }
            _ => {}
        }
        for child in expr.children() {
            self.act_sites(child, module, policy, out, seen);
        }
    }

    /// Requires a report or check to leave nothing for someone else to choose.
    pub fn close_root(&mut self, module: ModuleId, expr: &Expr, row: &Row, report: bool) {
        let open = row.iter().find(|l| match l {
            Label::Decide(_) | Label::Link(_) => true,
            Label::Scenario(_) => report,
            _ => false,
        });
        let d = match open {
            Some(Label::Scenario(axis)) => self.unweighted(*axis, "report", expr.span, module),
            Some(label) => self.unhandled(*label, expr.span, module),
            None => return,
        };
        self.diagnostics.push(d);
    }

    /// Requires a fixture or guard to be pure.
    pub fn pure(&mut self, module: ModuleId, expr: &Expr, what: &str) {
        let row = self.infer(module, expr);
        if !row.is_empty() {
            let labels = list(row, self.env);
            let message = format!("{what} performs {labels}.");
            let d = self
                .env
                .error(module, Code::EEffect, expr.span, message, "not pure")
                .context("effects", labels);
            self.diagnostics.push(d);
        }
    }
}

/// The constructor of a ranking rule, as in `CVaR(share)`.
pub(crate) fn rule_name(expr: &Expr) -> &'static str {
    match &expr.kind {
        ExprKind::Builtin(b) => b.name(),
        ExprKind::Call { callee, .. } => rule_name(callee),
        _ => "",
    }
}

/// The set named by `EAdmissible(C)`.
pub(crate) fn credal_of(rule: &Expr) -> Option<SymbolId> {
    match &rule.kind {
        ExprKind::Call { args, .. } if rule_name(rule) == "EAdmissible" => match args.first()?.kind
        {
            ExprKind::Symbol(id) => Some(id),
            _ => None,
        },
        _ => None,
    }
}

/// The policy named by the third argument of `under`.
pub(crate) fn policy_of(expr: &Expr) -> Option<SymbolId> {
    match &expr.kind {
        ExprKind::Symbol(id) => Some(*id),
        ExprKind::Call { args, .. } => match args.first().map(|a| &a.kind) {
            Some(ExprKind::Symbol(id)) => Some(*id),
            _ => None,
        },
        _ => None,
    }
}
