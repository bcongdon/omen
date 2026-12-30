//! Values that must be the same in every world: the log a posterior learns from
//! and the parameters of a grid. Effect rows say what a call draws. This adds
//! which locals hold a drawn value, and which parameters of a definition end up
//! somewhere fixed, so that the rule reaches through helper functions.

use crate::env::Env;
use crate::rows::{Label, Row};
use omen_diag::{Code, Diagnostic};
use omen_hir::hir::{
    Definition, Expr, ExprKind, LocalId, ModuleId, Pattern, PatternKind, SymbolId,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
enum Sink {
    Log,
    Grid,
}

/// What a value depends on.
#[derive(Clone, Default, PartialEq)]
struct Taint {
    drawn: bool,
    /// Parameters of the definition being walked.
    params: BTreeSet<usize>,
}

impl Taint {
    fn with(mut self, other: Taint) -> Taint {
        self.drawn |= other.drawn;
        self.params.extend(other.params);
        self
    }
}

struct Walk<'r> {
    module: ModuleId,
    rows: &'r [Row],
    locals: BTreeMap<LocalId, Taint>,
    /// Parameters that reach a fixed position.
    needs: BTreeMap<usize, Sink>,
}

impl Walk<'_> {
    fn draws(&self, id: SymbolId) -> bool {
        let row = &self.rows[id.0 as usize];
        row.contains(&Label::Sample) || row.contains(&Label::Believe)
    }

    fn bind(&mut self, pattern: &Pattern, taint: &Taint) {
        match &pattern.kind {
            PatternKind::Bind(id) => {
                self.locals.insert(*id, taint.clone());
            }
            PatternKind::Record { fields, .. } => {
                for (_, id) in fields {
                    self.locals.insert(*id, taint.clone());
                }
            }
            PatternKind::Tuple(args)
            | PatternKind::Variant { args, .. }
            | PatternKind::BuiltinVariant { args, .. } => {
                args.iter().for_each(|a| self.bind(a, taint));
            }
            _ => {}
        }
    }
}

pub(crate) struct Fixed<'c, 'a> {
    env: &'c Env<'a>,
    /// By function or policy, its parameters that must be fixed.
    needs: BTreeMap<SymbolId, BTreeMap<usize, Sink>>,
    pub diagnostics: Vec<Diagnostic>,
}

impl<'c, 'a> Fixed<'c, 'a> {
    pub fn new(env: &'c Env<'a>) -> Self {
        Fixed { env, needs: BTreeMap::new(), diagnostics: Vec::new() }
    }

    /// Checks one definition. Callees come first, and `rows` covers them.
    pub fn define(&mut self, id: SymbolId, rows: &[Row]) {
        let symbol = self.env.hir.symbol(id);
        let (body, params) = match &symbol.def {
            Definition::Const { value, .. } => (value, Vec::new()),
            Definition::Fn(f) => (&f.body, f.params.iter().map(|p| p.local).collect()),
            Definition::Policy(p) => (&p.body, vec![p.param.local]),
            Definition::Sensor(s) => (&s.body, Vec::new()),
            _ => return,
        };
        let params = params.into_iter().enumerate();
        let locals =
            params.map(|(i, local)| (local, Taint { drawn: false, params: BTreeSet::from([i]) }));
        let mut walk =
            Walk { module: symbol.module, rows, locals: locals.collect(), needs: BTreeMap::new() };
        self.taint(body, &mut walk);
        self.needs.insert(id, walk.needs);
    }

    pub fn root(&mut self, module: ModuleId, expr: &Expr, rows: &[Row]) {
        let mut walk = Walk { module, rows, locals: BTreeMap::new(), needs: BTreeMap::new() };
        self.taint(expr, &mut walk);
    }

    fn taint(&mut self, expr: &Expr, walk: &mut Walk<'_>) -> Taint {
        match &expr.kind {
            ExprKind::Local(id) => walk.locals.get(id).cloned().unwrap_or_default(),
            ExprKind::Symbol(id) => {
                let constant = matches!(self.env.hir.symbol(*id).def, Definition::Const { .. });
                Taint { drawn: constant && walk.draws(*id), ..Taint::default() }
            }
            ExprKind::Perform { op, args } => {
                let mut all = self.all(args, walk);
                match (op.name(), args.first().map(|a| &a.kind)) {
                    ("sample" | "ar1" | "believe" | "measure", _) => all.drawn = true,
                    ("shadow", Some(ExprKind::Symbol(policy))) => {
                        if let Some(view) = args.get(1) {
                            all = all.with(self.consult(*policy, view, walk));
                        }
                    }
                    _ => {}
                }
                all
            }
            ExprKind::Decide { epoch, policy, view } => {
                let epoch = self.taint(epoch, walk);
                epoch.with(self.consult(*policy, view, walk))
            }
            ExprKind::Call { callee, args } => self.call(callee, args, walk),
            ExprKind::Handle { handler, args } => self.handle(handler.name(), args, walk),
            ExprKind::Belief { value, epoch } => {
                let value = self.captured(value, walk);
                value.with(self.taint(epoch, walk))
            }
            ExprKind::Update { prior, log, variance, .. } => {
                let mut all = self.taint(prior, walk);
                let learned = self.taint(log, walk);
                self.sink(log, &learned, Sink::Log, walk);
                if let Some(variance) = variance {
                    all = all.with(self.taint(variance, walk));
                }
                all.with(learned)
            }
            ExprKind::Case { scrutinee, arms, .. } => {
                let tested = self.taint(scrutinee, walk);
                let mut all = tested.clone();
                for arm in arms {
                    walk.bind(&arm.pattern, &tested);
                    all = all.with(self.taint(&arm.body, walk));
                }
                all
            }
            ExprKind::Block { lets, result } => {
                for statement in lets {
                    let value = self.taint(&statement.value, walk);
                    walk.bind(&statement.pattern, &value);
                }
                self.taint(result, walk)
            }
            _ => {
                let children = expr.children().into_iter();
                children.fold(Taint::default(), |all, c| all.with(self.taint(c, walk)))
            }
        }
    }

    fn all(&mut self, args: &[Expr], walk: &mut Walk<'_>) -> Taint {
        args.iter().fold(Taint::default(), |all, a| all.with(self.taint(a, walk)))
    }

    /// The action of a policy, whose view may have to be fixed.
    fn consult(&mut self, policy: SymbolId, view: &Expr, walk: &mut Walk<'_>) -> Taint {
        let seen = self.taint(view, walk);
        if let Some(sink) = self.needs.get(&policy).and_then(|n| n.get(&0)).copied() {
            self.sink(view, &seen, sink, walk);
        }
        let drawn = walk.draws(policy);
        seen.with(Taint { drawn, ..Taint::default() })
    }

    fn call(&mut self, callee: &Expr, args: &[Expr], walk: &mut Walk<'_>) -> Taint {
        match &callee.kind {
            ExprKind::Symbol(id) => {
                let given: Vec<Taint> = args.iter().map(|a| self.taint(a, walk)).collect();
                let needs = self.needs.get(id).cloned().unwrap_or_default();
                for (index, sink) in needs {
                    if let Some((arg, taint)) = args.get(index).zip(given.get(index)) {
                        self.sink(arg, taint, sink, walk);
                    }
                }
                let drawn = walk.draws(*id);
                given.into_iter().fold(Taint { drawn, ..Taint::default() }, Taint::with)
            }
            ExprKind::Builtin(b) if args.len() == 2 && b.name() == "map" => {
                let list = self.taint(&args[0], walk);
                let ExprKind::Lambda { params, body } = &args[1].kind else { return list };
                params.iter().for_each(|p| drop(walk.locals.insert(*p, list.clone())));
                self.taint(body, walk).with(list)
            }
            ExprKind::Builtin(b) if args.len() == 3 && matches!(b.name(), "fold" | "scan") => {
                let list = self.taint(&args[0], walk);
                let mut state = self.taint(&args[1], walk);
                let ExprKind::Lambda { params, body } = &args[2].kind else { return state };
                // The state only gains dependencies, so this settles.
                loop {
                    if let [state_name, item_name] = params.as_slice() {
                        walk.locals.insert(*state_name, state.clone());
                        walk.locals.insert(*item_name, list.clone());
                    }
                    let next = state.clone().with(self.taint(body, walk));
                    if next == state {
                        return state.with(list);
                    }
                    state = next;
                }
            }
            ExprKind::Builtin(b) if b.name() == "correlation" => {
                let none = Taint::default();
                args.iter().fold(none, |all, a| all.with(self.captured(a, walk)))
            }
            ExprKind::Lambda { params, body } => {
                for (param, arg) in params.iter().zip(args) {
                    let taint = self.taint(arg, walk);
                    walk.locals.insert(*param, taint);
                }
                self.taint(body, walk)
            }
            _ => {
                let callee = self.taint(callee, walk);
                callee.with(self.all(args, walk))
            }
        }
    }

    fn handle(&mut self, name: &str, args: &[Expr], walk: &mut Walk<'_>) -> Taint {
        let Some(model) = args.last() else { return Taint::default() };
        match name {
            "expected" | "probability" | "never" => self.captured(model, walk),
            "by_policy" | "under" | "compare_actions" if args.len() >= 2 => {
                let [rule @ .., policy, model] = args else { return Taint::default() };
                let mut all = self.captured(model, walk);
                all = all.with(self.all(rule, walk));
                if let ExprKind::Call { args: grid, .. } = &policy.kind
                    && let Some(params) = grid.get(1)
                {
                    let listed = self.taint(params, walk);
                    self.sink(params, &listed, Sink::Grid, walk);
                    all = all.with(listed);
                }
                all
            }
            "assume_prior" => {
                let all = self.all(args, walk);
                all.with(Taint { drawn: true, ..Taint::default() })
            }
            _ => self.all(args, walk),
        }
    }

    /// A reducer averages over the draws of its model, so only what the model
    /// reads from outside still varies.
    fn captured(&mut self, model: &Expr, walk: &mut Walk<'_>) -> Taint {
        let outside = walk.locals.clone();
        self.taint(model, walk);
        let mut all = Taint::default();
        let mut queue = vec![model];
        while let Some(expr) = queue.pop() {
            if let ExprKind::Local(id) = &expr.kind {
                all = all.with(outside.get(id).cloned().unwrap_or_default());
            }
            queue.extend(expr.children());
        }
        all
    }

    fn sink(&mut self, at: &Expr, taint: &Taint, sink: Sink, walk: &mut Walk<'_>) {
        for param in &taint.params {
            walk.needs.insert(*param, sink);
        }
        if !taint.drawn {
            return;
        }
        let (code, message, label, help) = match sink {
            Sink::Log => (
                Code::EEffect,
                "This log depends on random draws, so each world would learn from different data.",
                "differs between worlds",
                "Learn from a `data` hook or a fixed list. Draw afterwards, with `believe` on the posterior.",
            ),
            Sink::Grid => (
                Code::EPolicy,
                "Grid parameters are chosen before any world runs, and these depend on random draws.",
                "candidates must be fixed",
                "List constants or data, or average first with `expected`.",
            ),
        };
        let found = self.env.error(walk.module, code, at.span, message, label);
        self.diagnostics.push(found.help(help));
    }
}
