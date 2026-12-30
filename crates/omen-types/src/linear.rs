//! Use-once checking of linear and affine values.

use crate::env::Env;
use crate::infer::Table;
use crate::ty::Ty;
use omen_diag::{Code, Diagnostic, Span};
use omen_hir::hir::{
    Definition, Expr, ExprKind, LocalId, ModuleId, Pattern, PatternKind, Scope, SiteId, SymbolId,
    Usage,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Live,
    Moved(Span),
    /// Live when this hole was reached, which may use it up or leave it.
    Open(SiteId),
}

pub(crate) struct Linear<'c, 'a> {
    env: &'c Env<'a>,
    table: &'c Table,
    scope: &'c Scope,
    module: ModuleId,
    live: BTreeMap<LocalId, State>,
    /// Resources outside the current lambda or suspended model, with why.
    outside: BTreeMap<LocalId, &'static str>,
    /// One report per resource.
    reported: BTreeSet<LocalId>,
    /// What only this hole is left to use up.
    pub held: BTreeMap<SiteId, Vec<String>>,
    pub diagnostics: Vec<Diagnostic>,
}

const LAMBDA: &str = "A lambda may run many times, so it cannot use up a resource from outside.";
const REPLAY: &str =
    "This model is replayed for every world and candidate, so it must create its own resources.";

impl<'c, 'a> Linear<'c, 'a> {
    pub fn new(env: &'c Env<'a>, table: &'c Table, scope: &'c Scope, module: ModuleId) -> Self {
        Linear {
            env,
            table,
            scope,
            module,
            live: BTreeMap::new(),
            outside: BTreeMap::new(),
            reported: BTreeSet::new(),
            held: BTreeMap::new(),
            diagnostics: Vec::new(),
        }
    }

    /// Checks a whole body. `params` are owned by it.
    pub fn body(&mut self, params: &[LocalId], body: &Expr) {
        for param in params {
            self.own(*param);
        }
        self.expr(body);
        self.close(params);
    }

    /// Checks that a value leaving the program holds no resource.
    pub fn unrestricted(&mut self, ty: &Ty, span: Span, place: &str) {
        if self.env.usage(ty) != Usage::Unrestricted {
            let shown = self.env.show(ty);
            self.error(
                span,
                format!("{place} cannot hold a `{shown}`."),
                "holds a resource",
                |d| {
                    d.help(
                        "Consume it and return what it was worth, or read its fields with `peek`.",
                    )
                },
            );
        }
    }

    fn error(
        &mut self,
        span: Span,
        message: String,
        label: &str,
        extend: impl FnOnce(Diagnostic) -> Diagnostic,
    ) {
        let d = self.env.error(self.module, Code::ELinear, span, message, label);
        self.diagnostics.push(extend(d));
    }

    fn usage(&self, id: LocalId) -> Usage {
        self.env.usage(self.table.local(id))
    }

    fn name(&self, id: LocalId) -> String {
        self.scope.local(id).name.clone()
    }

    fn own(&mut self, id: LocalId) {
        if self.usage(id) != Usage::Unrestricted {
            self.live.insert(id, State::Live);
        }
    }

    /// Ends the scope of locals. Linear ones must be used up.
    fn close(&mut self, locals: &[LocalId]) {
        for id in locals {
            let state = self.live.remove(id);
            if let Some(State::Open(hole)) = state {
                self.owe(hole, *id);
            }
            if state == Some(State::Live)
                && self.usage(*id) == Usage::Linear
                && self.reported.insert(*id)
            {
                let name = self.name(*id);
                let shown = self.env.show(self.table.local(*id));
                let span = self.scope.local(*id).span;
                self.error(
                    span,
                    format!(
                        "`{name}` is never used up. Every `{shown}` ends in exactly one place."
                    ),
                    "dropped",
                    |d| {
                        d.context("name", name.clone())
                            .help("Pass it on, return it, or take it apart with a record pattern.")
                    },
                );
            }
        }
    }

    fn owe(&mut self, hole: SiteId, id: LocalId) {
        if self.usage(id) == Usage::Linear {
            let owed = format!("{}: {}", self.name(id), self.env.show(self.table.local(id)));
            self.held.entry(hole).or_default().push(owed);
        }
    }

    /// Checks a read or a move of a resource local.
    fn access(&mut self, id: LocalId, span: Span, moves: bool) {
        if self.usage(id) == Usage::Unrestricted {
            return;
        }
        let name = self.name(id);
        if let Some(reason) = self.outside.get(&id).copied() {
            if self.reported.insert(id) {
                self.error(
                    span,
                    format!("`{name}` is a resource from outside. {reason}"),
                    "captured",
                    |d| {
                        d.context("name", name.clone())
                            .help("Thread it through the `fold` accumulator, or build it inside.")
                    },
                );
            }
            return;
        }
        match self.live.get(&id) {
            Some(State::Moved(first)) => {
                let first = *first;
                if self.reported.insert(id) {
                    let source = self.env.source(self.module);
                    let verb = if moves { "used again" } else { "read" };
                    self.error(
                        span,
                        format!("`{name}` was already used up, so it cannot be {verb}."),
                        "used after it was consumed",
                        |d| {
                            d.related(source, first, "first use")
                                .context("name", name.clone())
                                .help("Read what you need with `peek` or a field before the first use.")
                        },
                    );
                }
            }
            Some(State::Live | State::Open(_)) if moves => {
                self.live.insert(id, State::Moved(span));
            }
            _ => {}
        }
    }

    /// The local a chain of field reads starts from.
    fn root(expr: &Expr) -> Option<LocalId> {
        match &expr.kind {
            ExprKind::Local(id) => Some(*id),
            ExprKind::Field { base, .. } => Self::root(base),
            _ => None,
        }
    }

    /// Reads `expr` without consuming it.
    fn read(&mut self, expr: &Expr) {
        if self.env.usage(self.table.ty(expr)) == Usage::Unrestricted {
            return self.expr(expr);
        }
        match Self::root(expr) {
            Some(id) => self.access(id, expr.span, false),
            None => {
                self.expr(expr);
                self.error(
                    expr.span,
                    "Reading a field here would drop the rest of this resource.".into(),
                    "dropped after the read",
                    |d| d.help("Bind it with `let` first. Reading a named resource keeps it."),
                );
            }
        }
    }

    fn suspended(&mut self, reason: &'static str, inner: impl FnOnce(&mut Self)) {
        let outside = self.outside.clone();
        let live = std::mem::take(&mut self.live);
        self.outside.extend(live.keys().map(|id| (*id, reason)));
        inner(self);
        self.live = live;
        self.outside = outside;
    }

    fn defining_module(&mut self, id: SymbolId, span: Span, verb: &str) {
        let symbol = self.env.hir.symbol(id);
        let resource = !matches!(
            symbol.def,
            Definition::Struct { usage: Usage::Unrestricted, .. } | Definition::Enum { .. }
        );
        if resource && symbol.module != self.module {
            let source = self.env.source(symbol.module);
            let name = symbol.name.clone();
            self.error(
                span,
                format!("Only `{}` may {verb} a `{name}`.", source.path),
                "outside its module",
                |d| {
                    d.related(source, symbol.span, "declared here")
                        .context("name", name.clone())
                        .help("Call a function that module exports.")
                },
            );
        }
    }

    fn expr(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Local(id) => self.access(*id, expr.span, true),
            ExprKind::Hole => {
                let unused = self.live.values_mut().filter(|s| !matches!(s, State::Moved(_)));
                unused.for_each(|state| *state = State::Open(expr.site));
            }
            ExprKind::Field { base, name } => {
                self.read(base);
                if self.env.usage(self.table.ty(expr)) != Usage::Unrestricted {
                    self.error(
                        expr.span,
                        format!("`{name}` is itself a resource. Taking it alone would drop its siblings."),
                        "partial move",
                        |d| d.help("Take the whole value apart with a record pattern."),
                    );
                }
            }
            ExprKind::Call { callee, args } => {
                if let ExprKind::Builtin(b) = &callee.kind
                    && b.name() == "peek"
                {
                    return args.iter().for_each(|a| self.read(a));
                }
                self.children(expr);
            }
            ExprKind::Handle { handler, args } => {
                for (index, arg) in args.iter().enumerate() {
                    if handler.suspends(index) {
                        self.suspended(REPLAY, |l| l.expr(arg));
                        let ty = self.table.ty(arg).clone();
                        self.unrestricted(&ty, arg.span, "The result of a replayed model");
                    } else {
                        self.expr(arg);
                    }
                }
            }
            ExprKind::Perform { args, .. } => {
                for arg in args {
                    let ty = self.table.ty(arg).clone();
                    self.unrestricted(&ty, arg.span, "A draw");
                }
                self.children(expr);
            }
            ExprKind::Prim { args, .. } => {
                for arg in args {
                    self.expr(arg);
                    let ty = self.table.ty(arg).clone();
                    self.unrestricted(&ty, arg.span, "An operator");
                }
            }
            ExprKind::Record { ty, .. } => {
                self.defining_module(*ty, expr.span, "create");
                self.children(expr);
            }
            ExprKind::Lambda { params, body } => {
                self.suspended(LAMBDA, |l| {
                    params.iter().for_each(|p| l.own(*p));
                    l.expr(body);
                    l.close(params);
                });
            }
            ExprKind::Block { lets, result }
                if let ExprKind::Record { ty, update: true, fields } = &result.kind
                    && self.env.usage(&Ty::Nominal(*ty)) != Usage::Unrestricted =>
            {
                lets.iter().for_each(|l| self.expr(&l.value));
                // The checker's own reads of the kept fields have no owner here.
                let kept = |value: &Expr| match (&value.kind, &lets[0].pattern.kind) {
                    (ExprKind::Local(id), PatternKind::Record { fields, .. }) => {
                        fields.iter().any(|(_, local)| local == id)
                    }
                    _ => false,
                };
                let written = fields.iter().filter(|(_, value)| !kept(value));
                written.for_each(|(_, value)| self.expr(value));
                let name = self.env.hir.symbol(*ty).name.clone();
                self.error(
                    expr.span,
                    format!("`{name}` is a resource, so `..` cannot copy the rest of it."),
                    "updates a resource",
                    |d| {
                        d.context("name", name.clone()).help(format!(
                            "Take it apart and build the new one: `let {name} {{ ... }} = old;`."
                        ))
                    },
                );
            }
            ExprKind::Block { lets, result } => {
                let mut names = Vec::new();
                for statement in lets {
                    self.expr(&statement.value);
                    let ty = self.table.ty(&statement.value).clone();
                    self.bind(&statement.pattern, &ty, &mut names);
                }
                self.expr(result);
                self.close(&names);
            }
            ExprKind::Case { scrutinee, arms, .. } => {
                self.expr(scrutinee);
                let ty = self.table.ty(scrutinee).clone();
                let before = self.live.clone();
                let mut ends: Vec<(BTreeMap<LocalId, State>, Span)> = Vec::new();
                for arm in arms {
                    self.live = before.clone();
                    let mut names = Vec::new();
                    self.bind(&arm.pattern, &ty, &mut names);
                    self.expr(&arm.body);
                    self.close(&names);
                    ends.push((std::mem::take(&mut self.live), arm.body.span));
                }
                self.live = before;
                self.merge(&ends);
            }
            _ => self.children(expr),
        }
    }

    fn children(&mut self, expr: &Expr) {
        for child in expr.children() {
            self.expr(child);
        }
    }

    /// Requires every branch to leave the same resources.
    fn merge(&mut self, ends: &[(BTreeMap<LocalId, State>, Span)]) {
        for id in self.live.keys().copied().collect::<Vec<_>>() {
            let moved = ends.iter().find_map(|(end, _)| match end.get(&id) {
                Some(State::Moved(span)) => Some(*span),
                _ => None,
            });
            let open: Vec<SiteId> = ends
                .iter()
                .filter_map(|(end, _)| match end.get(&id) {
                    Some(State::Open(hole)) => Some(*hole),
                    _ => None,
                })
                .collect();
            let Some(moved) = moved else {
                if let Some(hole) = open.last() {
                    self.live.insert(id, State::Open(*hole));
                }
                continue;
            };
            open.into_iter().for_each(|hole| self.owe(hole, id));
            let kept = ends.iter().find(|(end, _)| end.get(&id) == Some(&State::Live));
            if let Some((_, branch)) = kept
                && self.usage(id) == Usage::Linear
                && self.reported.insert(id)
            {
                let name = self.name(id);
                let source = self.env.source(self.module);
                self.error(
                    *branch,
                    format!("`{name}` is used up in one branch and left over in this one."),
                    "still holds it",
                    |d| {
                        d.related(source, moved, "used up here")
                            .context("name", name.clone())
                            .help("Use it exactly once in every branch.")
                    },
                );
            }
            self.live.insert(id, State::Moved(moved));
        }
    }

    fn dropped(&mut self, ty: &Ty, span: Span) {
        if self.env.usage(ty) == Usage::Linear {
            let shown = self.env.show(ty);
            self.error(span, format!("This pattern throws away a `{shown}`."), "dropped", |d| {
                d.help("Name it and use it up.")
            });
        }
    }

    fn bind(&mut self, pattern: &Pattern, ty: &Ty, names: &mut Vec<LocalId>) {
        let payload = |types: Vec<Ty>, args: &[Pattern], l: &mut Self, names: &mut Vec<LocalId>| {
            for (pattern, ty) in args.iter().zip(types) {
                l.bind(pattern, &ty, names);
            }
        };
        match (&pattern.kind, ty) {
            (PatternKind::Wildcard, _) => self.dropped(ty, pattern.span),
            (PatternKind::Bind(id), _) => {
                self.own(*id);
                names.push(*id);
            }
            (PatternKind::Tuple(args), Ty::Tuple(types)) => {
                payload(types.clone(), args, self, names);
            }
            (PatternKind::Variant { variant, args }, _) => {
                payload(self.env.payload(*variant), args, self, names);
            }
            (PatternKind::BuiltinVariant { args, .. }, Ty::Option(item) | Ty::By(_, item)) => {
                payload(vec![(**item).clone(); args.len()], args, self, names);
            }
            (PatternKind::Record { ty: id, fields }, _) => {
                self.defining_module(*id, pattern.span, "take apart");
                if let crate::env::Sig::Struct { fields: all, .. } = self.env.sig(*id) {
                    for (name, ty) in all {
                        if !fields.iter().any(|(n, _)| n == name) {
                            self.dropped(ty, pattern.span);
                        }
                    }
                }
                for (_, local) in fields {
                    self.own(*local);
                    names.push(*local);
                }
            }
            _ => {}
        }
    }
}
