//! Surface tree to HIR: binds names, removes sugar, and assigns stable sites.

use crate::hir::*;
use crate::prelude::{Builtin, BuiltinKind, EffectLabel, Standing, renamed};
use crate::scope::{Context, Found, Want};
use omen_diag::{Diagnostic, Span, closest};
use omen_syntax::ast::{self, Ident, Path};
use std::collections::BTreeMap;

/// A reference from one declaration to another, for cycle detection.
pub(crate) type Use = (SymbolId, Span);

pub(crate) struct Lower<'c, 'a> {
    cx: &'c mut Context<'a>,
    module: usize,
    /// Stable prefix of site IDs.
    owner: String,
    scope: Scope,
    /// Names visible right now, innermost last.
    visible: Vec<(String, LocalId)>,
    type_params: Vec<String>,
    /// Steps from the owner to the current node.
    path: Vec<String>,
    /// Inside a `where` clause, whose `self` may not be shadowed.
    in_predicate: bool,
    pub uses: Vec<Use>,
}

impl<'c, 'a> Lower<'c, 'a> {
    pub fn new(cx: &'c mut Context<'a>, module: usize, owner: String) -> Self {
        Lower {
            cx,
            module,
            owner,
            scope: Scope::default(),
            visible: Vec::new(),
            type_params: Vec::new(),
            path: Vec::new(),
            in_predicate: false,
            uses: Vec::new(),
        }
    }

    pub fn finish(self) -> (Scope, Vec<Use>) {
        (self.scope, self.uses)
    }

    // ---- bookkeeping --------------------------------------------------

    fn step<X>(&mut self, name: impl Into<String>, inner: impl FnOnce(&mut Self) -> X) -> X {
        self.path.push(name.into());
        let result = inner(self);
        self.path.pop();
        result
    }

    fn site(&mut self, span: Span) -> SiteId {
        let id = SiteId(self.scope.sites.len() as u32);
        self.scope.sites.push(Site { id: format!("{}#{}", self.owner, self.path.join("/")), span });
        id
    }

    fn error(&mut self, span: Span, message: impl Into<String>, label: &str) -> Diagnostic {
        self.cx.error(self.module, span, message, label)
    }

    fn bind(&mut self, name: &Ident) -> LocalId {
        if self.in_predicate && name.name == "self" {
            let d = self
                .error(name.span, "`self` already names the refined value here.", "shadows `self`")
                .context("name", "self")
                .help("Choose another name.");
            self.cx.diagnostics.push(d);
        }
        let id = LocalId(self.scope.locals.len() as u32);
        self.scope.locals.push(Local { name: name.name.clone(), span: name.span });
        self.visible.push((name.name.clone(), id));
        id
    }

    /// `_` takes a slot, so it has a local, but nothing can refer to it.
    fn lambda_param(&mut self, name: &Ident) -> LocalId {
        let id = self.bind(name);
        if name.name == "_" {
            self.visible.pop();
        }
        id
    }

    /// Reports names that repeat within one binding group.
    fn unique<'n>(&mut self, names: impl IntoIterator<Item = &'n Ident>, place: &str) {
        let mut seen: BTreeMap<&str, Span> = BTreeMap::new();
        for name in names {
            match seen.get(name.name.as_str()) {
                Some(first) => self.cx.duplicate(self.module, name, *first, place),
                None => {
                    seen.insert(&name.name, name.span);
                }
            }
        }
    }

    fn use_symbol(&mut self, id: SymbolId, span: Span) {
        // A constructor stands for its enum in the dependency graph.
        let target = match &self.cx.symbols[id.0 as usize].def {
            Definition::Variant { parent, .. } => *parent,
            _ => id,
        };
        self.uses.push((target, span));
    }

    fn find(&mut self, path: &Path, want: Want) -> Option<(Found, usize)> {
        let locals: Vec<&str> = match want {
            Want::Value => self.visible.iter().map(|(n, _)| n.as_str()).collect(),
            _ => Vec::new(),
        };
        let found = self.cx.find(self.module, path, want, &locals)?;
        if let (Found::Symbol(id), _) = found {
            self.use_symbol(id, path.span);
        }
        Some(found)
    }

    fn find_exact(&mut self, path: &Path, want: Want) -> Option<Found> {
        let found = self.cx.find_exact(self.module, path, want, &[])?;
        if let Found::Symbol(id) = found {
            self.use_symbol(id, path.span);
        }
        Some(found)
    }

    pub fn find_symbol(&mut self, path: &Path, want: Want) -> Option<SymbolId> {
        match self.find_exact(path, want)? {
            Found::Symbol(id) => Some(id),
            Found::Builtin(_) => None,
        }
    }

    // ---- declarations -------------------------------------------------

    pub fn data(&mut self, ty: &ast::Type) -> Definition {
        Definition::Data { ty: self.step("type", |l| l.ty(ty)) }
    }

    pub fn constant(
        &mut self,
        ty: &Option<ast::Type>,
        value: &ast::Expr,
        group: Option<u32>,
    ) -> Definition {
        let ty = ty.as_ref().map(|ty| self.step("type", |l| l.ty(ty)));
        Definition::Const { ty, value: self.expr("value", value), group }
    }

    pub fn alias(
        &mut self,
        params: &[Ident],
        ty: &ast::Type,
        predicate: &Option<ast::Expr>,
        name: &Ident,
    ) -> Definition {
        self.unique(params, "this parameter list");
        self.type_params = params.iter().map(|p| p.name.clone()).collect();
        let ty = self.step("type", |l| l.ty(ty));
        let predicate = predicate.as_ref().map(|value| {
            let this = self.bind(&Ident { name: "self".into(), span: name.span });
            self.in_predicate = true;
            Predicate { this, value: self.expr("where", value) }
        });
        Definition::Alias { params: self.type_params.clone(), ty, predicate }
    }

    pub fn unit(&mut self, value: &Option<ast::Expr>) -> Definition {
        let value = value.as_ref().map(|value| self.unit_parts(value));
        Definition::Unit { value }
    }

    /// The factors of a unit written with `*` and `/`, left to right.
    fn unit_parts(&mut self, expr: &ast::Expr) -> Vec<UnitPart> {
        let mut parts = Vec::new();
        self.unit_factor(expr, UnitOp::Mul, &mut parts);
        parts
    }

    fn unit_factor(&mut self, expr: &ast::Expr, op: UnitOp, out: &mut Vec<UnitPart>) {
        let kind = match &expr.kind {
            ast::ExprKind::Paren(inner) => return self.unit_factor(inner, op, out),
            ast::ExprKind::Binary { op: found, lhs, rhs, .. }
                if matches!(found, ast::BinaryOp::Mul | ast::BinaryOp::Div) =>
            {
                self.unit_factor(lhs, op, out);
                let same = *found == ast::BinaryOp::Mul;
                let right = match (op, same) {
                    (UnitOp::Mul, true) | (UnitOp::Div, false) => UnitOp::Mul,
                    _ => UnitOp::Div,
                };
                return self.unit_factor(rhs, right, out);
            }
            ast::ExprKind::Number(number) if number.unit.is_none() => {
                UnitPartKind::Number(number.text.clone())
            }
            ast::ExprKind::Path(path) => match self.find(path, Want::Unit) {
                None => UnitPartKind::Unit(TypeHead::Error),
                Some((Found::Symbol(id), used))
                    if used == path.segments.len()
                        && matches!(self.cx.kind(id), SymbolKind::Unit | SymbolKind::Alias) =>
                {
                    UnitPartKind::Unit(TypeHead::Symbol(id))
                }
                Some((Found::Builtin(b), used))
                    if used == path.segments.len() && b.kind() == BuiltinKind::Unit =>
                {
                    UnitPartKind::Unit(TypeHead::Builtin(b))
                }
                Some(_) => UnitPartKind::Other,
            },
            _ => UnitPartKind::Other,
        };
        out.push(UnitPart { op, kind, span: expr.span });
    }

    pub fn structure(&mut self, usage: Usage, fields: &[ast::Field]) -> Definition {
        self.unique(fields.iter().map(|f| &f.name), "this struct");
        let fields = fields
            .iter()
            .map(|f| Field {
                name: f.name.name.clone(),
                ty: self.step(format!("field:{}", f.name.name), |l| l.ty(&f.ty)),
                span: f.span,
            })
            .collect();
        Definition::Struct { usage, fields }
    }

    pub fn variant_args(&mut self, variant: &ast::Variant) -> Vec<Type> {
        self.step(format!("variant:{}", variant.name.name), |l| {
            variant
                .args
                .iter()
                .enumerate()
                .map(|(i, ty)| l.step(format!("arg{i}"), |l| l.ty(ty)))
                .collect()
        })
    }

    fn params(&mut self, params: &[ast::Field]) -> Vec<Param> {
        self.unique(params.iter().map(|p| &p.name), "this parameter list");
        // Every parameter is in scope for every epoch, as in `x: Bool @ day`.
        let locals: Vec<LocalId> = params.iter().map(|p| self.bind(&p.name)).collect();
        params
            .iter()
            .zip(locals)
            .map(|(p, local)| Param {
                local,
                ty: self.step(format!("param:{}", p.name.name), |l| l.ty(&p.ty)),
            })
            .collect()
    }

    pub fn function(&mut self, decl: &ast::FnDecl) -> Definition {
        let path = self.cx.modules[self.module].path.clone();
        let params = self.params(&decl.params);
        let ret = self.step("return", |l| l.ty(&decl.ret));
        let introduces = decl.introduces.as_ref().map(|kinds| {
            self.unique(kinds, "this provenance set");
            kinds.iter().filter_map(|kind| self.standing(kind)).collect()
        });
        let needs = decl
            .needs
            .as_ref()
            .map(|row| row.iter().filter_map(|label| self.effect(label)).collect());
        Definition::Fn(Function {
            stochastic: decl.stochastic,
            params,
            ret,
            introduces,
            needs,
            draw_namespace: if decl.stochastic {
                format!("{path}::{}", decl.name.name)
            } else {
                path
            },
            body: self.block("body", &decl.body),
        })
    }

    pub fn policy(&mut self, param: &ast::Field, ret: &ast::Type, body: &ast::Block) -> Definition {
        let param = self.params(std::slice::from_ref(param)).remove(0);
        let ret = self.step("return", |l| l.ty(ret));
        Definition::Policy(Policy {
            param,
            ret,
            draw_namespace: self.cx.modules[self.module].path.clone(),
            body: self.block("body", body),
        })
    }

    pub fn sensor(
        &mut self,
        param: &ast::Field,
        ret: &ast::Type,
        rationale: &ast::StrLit,
        body: &ast::Block,
    ) -> Definition {
        let param = self.params(std::slice::from_ref(param)).remove(0);
        let ret = self.step("return", |l| l.ty(ret));
        let rationale = rationale.value.clone();
        Definition::Sensor(Sensor { param, ret, rationale, body: self.block("body", body) })
    }

    pub fn credal(
        &mut self,
        axes: &[Path],
        rationale: &ast::StrLit,
        bounds: &[ast::Expr],
    ) -> Definition {
        let axes = axes
            .iter()
            .filter_map(|axis| Some((self.find_symbol(axis, Want::Enum)?, axis.span)))
            .collect();
        let rationale = rationale.value.clone();
        Definition::Credal(Credal { axes, rationale, bounds: self.exprs("bound", bounds) })
    }

    fn effect(&mut self, ty: &ast::Type) -> Option<Effect> {
        let name = ty.path.text();
        let Some(label) = EffectLabel::parse(&name) else {
            let names = EffectLabel::ALL.map(EffectLabel::as_str);
            let mut d = self
                .error(ty.path.span, format!("`{name}` is not an effect label."), "unknown effect")
                .context("name", name.clone())
                .context("labels", names.join(", "));
            if let Some(near) = renamed(&name).or_else(|| closest(&name, names).first().copied()) {
                d = d.context("candidates", near).help(format!("Did you mean `{near}`?"));
            }
            self.cx.diagnostics.push(d);
            return None;
        };
        let want = match label {
            EffectLabel::Data => Some((Want::Hook, "Data<Hook>")),
            EffectLabel::Scenario => Some((Want::Enum, "Scenario<Enum>")),
            EffectLabel::Decide => Some((Want::Policy, "Decide<Policy>")),
            EffectLabel::Link => Some((Want::Policy, "Link<Policy>")),
            EffectLabel::DataOf => Some((Want::Function, "DataOf<function>")),
            EffectLabel::Sample | EffectLabel::Believe | EffectLabel::Observe => None,
        };
        let plain = ty.units.is_empty() && ty.epoch.is_none() && ty.standing.is_none();
        let index = match (want, ty.args.as_slice()) {
            (None, []) if plain => None,
            (Some((want, _)), [ast::TypeArg::Type(arg)])
                if plain
                    && arg.args.is_empty()
                    && arg.units.is_empty()
                    && arg.epoch.is_none()
                    && arg.standing.is_none() =>
            {
                Some(self.find_symbol(&arg.path, want)?)
            }
            _ => {
                let form = want.map_or(name.as_str(), |(_, form)| form);
                let d = self
                    .error(
                        ty.span,
                        format!("Write this effect as `{form}`."),
                        "malformed effect label",
                    )
                    .context("name", name.clone())
                    .context("expected", form);
                self.cx.diagnostics.push(d);
                return None;
            }
        };
        Some(Effect { label, index, span: ty.span })
    }

    // ---- types --------------------------------------------------------

    fn type_head(&mut self, path: &Path) -> TypeHead {
        if let [only] = path.segments.as_slice()
            && let Some(index) = self.type_params.iter().position(|p| *p == only.name)
        {
            return TypeHead::Param(index as u32);
        }
        match self.find_exact(path, Want::Type) {
            Some(Found::Symbol(id)) => TypeHead::Symbol(id),
            Some(Found::Builtin(builtin)) => TypeHead::Builtin(builtin),
            None => TypeHead::Error,
        }
    }

    fn units(&mut self, units: &[ast::UnitFactor]) -> Vec<(UnitOp, TypeHead)> {
        units.iter().map(|u| (u.op, self.type_head(&u.path))).collect()
    }

    fn ty(&mut self, ty: &ast::Type) -> Type {
        let head = self.type_head(&ty.path);
        let args = ty
            .args
            .iter()
            .enumerate()
            .map(|(i, arg)| match arg {
                ast::TypeArg::Type(ty) => TypeArg::Type(self.step(format!("arg{i}"), |l| l.ty(ty))),
                ast::TypeArg::Nat(number) => TypeArg::Nat(number.text.clone()),
                ast::TypeArg::Reciprocal { units, .. } => TypeArg::Reciprocal(self.units(units)),
            })
            .collect();
        let units = self.units(&ty.units);
        let epoch = ty.epoch.as_ref().map(|e| Box::new(self.expr("epoch", e)));
        let standing = ty.standing.as_ref().map(|kinds| {
            self.unique(kinds, "this provenance set");
            kinds.iter().filter_map(|kind| self.standing(kind)).collect()
        });
        Type { head, args, units, epoch, standing, span: ty.span }
    }

    fn standing(&mut self, kind: &Ident) -> Option<Standing> {
        let found = Standing::parse(&kind.name);
        if found.is_none() {
            let names = Standing::ALL.map(Standing::as_str);
            let mut d = self
                .error(
                    kind.span,
                    format!("`{}` is not a provenance kind.", kind.name),
                    "unknown provenance",
                )
                .context("name", kind.name.clone())
                .context("kinds", names.join(", "));
            d = match closest(&kind.name, names).first() {
                Some(near) => {
                    d.context("candidates", *near).help(format!("Did you mean `{near}`?"))
                }
                None => d.help(format!("The kinds are {}.", names.join(", "))),
            };
            self.cx.diagnostics.push(d);
        }
        found
    }

    // ---- blocks and patterns ------------------------------------------

    fn block(&mut self, role: impl Into<String>, block: &ast::Block) -> Expr {
        self.step(role, |l| {
            if block.lets.is_empty() {
                // `{ e }` is `e`.
                return l.expr_here(&block.result);
            }
            let site = l.site(block.span);
            let mark = l.visible.len();
            let mut names = Occurrences::default();
            let mut lets = Vec::new();
            for statement in &block.lets {
                let key = names.next(let_key(&statement.pattern));
                lets.push(l.step(format!("let:{key}"), |l| {
                    let ty = statement.ty.as_ref().map(|ty| l.step("type", |l| l.ty(ty)));
                    let value = l.expr_here(&statement.value);
                    // The new names are not visible in their own initializer.
                    let pattern = l.pattern(&statement.pattern);
                    Let { pattern, ty, value }
                }));
            }
            let result = Box::new(l.expr("result", &block.result));
            l.visible.truncate(mark);
            Expr { kind: ExprKind::Block { lets, result }, site, span: block.span }
        })
    }

    /// Lowers a pattern and brings its names into scope.
    fn pattern(&mut self, pattern: &ast::Pattern) -> Pattern {
        let mut names = Vec::new();
        bound_names(pattern, &mut names);
        self.unique(names, "this pattern");
        self.pattern_inner(pattern)
    }

    fn pattern_inner(&mut self, pattern: &ast::Pattern) -> Pattern {
        let kind = match &pattern.kind {
            ast::PatternKind::Wildcard => PatternKind::Wildcard,
            ast::PatternKind::Bind(name) => PatternKind::Bind(self.bind(name)),
            ast::PatternKind::Unit => PatternKind::Unit,
            ast::PatternKind::Paren(inner) => return self.pattern_inner(inner),
            ast::PatternKind::Tuple(items) => {
                PatternKind::Tuple(items.iter().map(|p| self.pattern_inner(p)).collect())
            }
            ast::PatternKind::Ctor { path, args } => {
                let found = self.find_exact(path, Want::Constructor);
                let args = args.iter().map(|a| self.pattern_inner(a)).collect();
                match found {
                    Some(Found::Symbol(variant)) => PatternKind::Variant { variant, args },
                    Some(Found::Builtin(variant)) => PatternKind::BuiltinVariant { variant, args },
                    None => PatternKind::Error,
                }
            }
            ast::PatternKind::Record { path, fields } => {
                let found = self.find_symbol(path, Want::Struct);
                let fields = fields.iter().map(|f| (f.name.clone(), self.bind(f))).collect();
                match found {
                    Some(ty) => PatternKind::Record { ty, fields },
                    None => PatternKind::Error,
                }
            }
        };
        Pattern { kind, span: pattern.span }
    }

    // ---- expressions --------------------------------------------------

    pub fn expr(&mut self, role: impl Into<String>, expr: &ast::Expr) -> Expr {
        self.step(role, |l| l.expr_here(expr))
    }

    pub fn root_block(&mut self, block: &ast::Block) -> Expr {
        self.block("body", block)
    }

    /// Lowers at the current path, without adding a step.
    fn expr_here(&mut self, expr: &ast::Expr) -> Expr {
        let expr = expr.unparen();
        let span = expr.span;
        if let ast::ExprKind::Block(block) = &expr.kind {
            // Reuse this step so that braces alone never change a site.
            let role = self.path.pop().unwrap_or_default();
            let lowered = self.block(role.clone(), block);
            self.path.push(role);
            return lowered;
        }
        let site = self.site(span);
        let boxed = |e: Expr| Box::new(e);
        let kind = match &expr.kind {
            ast::ExprKind::Paren(_) | ast::ExprKind::Block(_) => unreachable!("handled above"),
            ast::ExprKind::Path(path) => return self.value_path(path, site),
            ast::ExprKind::Number(number) => ExprKind::Number {
                text: number.text.clone(),
                unit: number.unit.as_ref().map(|unit| match self.find_exact(unit, Want::Unit) {
                    Some(Found::Symbol(id)) => TypeHead::Symbol(id),
                    Some(Found::Builtin(unit)) => TypeHead::Builtin(unit),
                    None => TypeHead::Error,
                }),
            },
            ast::ExprKind::Str(text) => ExprKind::Str(text.value.clone()),
            ast::ExprKind::Bool(value) => ExprKind::Bool(*value),
            ast::ExprKind::Unit => ExprKind::Unit,
            ast::ExprKind::Tuple(items) => ExprKind::Tuple(self.exprs("item", items)),
            ast::ExprKind::List(items) => ExprKind::List(self.exprs("item", items)),
            ast::ExprKind::Record { path, base, fields } => {
                let ty = self.find_symbol(path, Want::Struct);
                self.unique(fields.iter().map(|f| &f.name), "this record");
                let written = fields;
                let base = base.as_ref().map(|base| self.expr("base", base));
                let fields = fields
                    .iter()
                    .map(|f| {
                        (f.name.name.clone(), self.expr(format!("field:{}", f.name.name), &f.value))
                    })
                    .collect();
                match (ty, base) {
                    (Some(ty), None) => ExprKind::Record { ty, fields, update: false },
                    (Some(ty), Some(base)) => self.record_update(ty, base, fields, written, span),
                    (None, _) => ExprKind::Error,
                }
            }
            ast::ExprKind::Lambda { params, body } => {
                self.unique(params.iter().filter(|p| p.name != "_"), "this lambda");
                let mark = self.visible.len();
                let params = params.iter().map(|p| self.lambda_param(p)).collect();
                let body = boxed(self.expr("body", body));
                self.visible.truncate(mark);
                ExprKind::Lambda { params, body }
            }
            ast::ExprKind::If { cond, then_block, else_block } => ExprKind::Case {
                scrutinee: boxed(self.expr("cond", cond)),
                arms: vec![
                    Arm {
                        pattern: bool_pattern(true, then_block.span),
                        body: self.block("then", then_block),
                    },
                    Arm {
                        pattern: bool_pattern(false, else_block.span),
                        body: self.block("else", else_block),
                    },
                ],
                origin: CaseOrigin::If,
            },
            ast::ExprKind::Match { scrutinee, arms } => {
                let scrutinee = boxed(self.expr("scrutinee", scrutinee));
                let mut names = Occurrences::default();
                let arms = arms
                    .iter()
                    .map(|arm| {
                        let mark = self.visible.len();
                        let pattern = self.pattern(&arm.pattern);
                        let key = names.next(arm_key(&arm.pattern));
                        let body = self.expr(format!("arm:{key}"), &arm.body);
                        self.visible.truncate(mark);
                        Arm { pattern, body }
                    })
                    .collect();
                ExprKind::Case { scrutinee, arms, origin: CaseOrigin::Match }
            }
            ast::ExprKind::Decide { epoch, policy, view } => {
                let epoch = boxed(self.expr("epoch", epoch));
                let policy = self.find_symbol(policy, Want::Policy);
                let view = boxed(self.expr("view", view));
                match policy {
                    Some(policy) => ExprKind::Decide { epoch, policy, view },
                    None => ExprKind::Error,
                }
            }
            ast::ExprKind::Update { prior, log, likelihood, variance } => {
                let mut operand = |role: &str, path: &Path| {
                    self.step(role, |l| {
                        let site = l.site(path.span);
                        boxed(l.value_path(path, site))
                    })
                };
                ExprKind::Update {
                    prior: operand("prior", prior),
                    log: operand("log", log),
                    likelihood: operand("likelihood", likelihood),
                    variance: variance.as_ref().map(|v| boxed(self.expr("variance", v))),
                }
            }
            ast::ExprKind::Belief { value, epoch } => ExprKind::Belief {
                value: boxed(self.expr("value", value)),
                epoch: boxed(self.expr("epoch", epoch)),
            },
            ast::ExprKind::Call { callee, args } => {
                let mut callee = self.expr("callee", callee);
                if matches!(callee.kind, ExprKind::Builtin(b) if b.name() == "convert")
                    && let [value, unit] = args.as_slice()
                {
                    callee.kind = ExprKind::Convert(self.unit_parts(unit));
                    let args = vec![self.expr("arg0", value)];
                    let kind = ExprKind::Call { callee: boxed(callee), args };
                    return Expr { kind, site, span };
                }
                // `compare_actions(R, P, e)` and `by_policy(P, e)` name their sites as
                // `under(CDT, R, P, e)` does.
                let first = match callee.kind {
                    ExprKind::Builtin(b) if b.name() == "compare_actions" => 1,
                    ExprKind::Builtin(b) if b.name() == "by_policy" => 2,
                    _ => 0,
                };
                let args = self.exprs_from("arg", first, args);
                match callee.kind {
                    ExprKind::Builtin(b) if b.name() == "bootstrap_window" && args.len() == 4 => {
                        self.resample(args, callee.span, expr.span)
                    }
                    ExprKind::Builtin(b) if b.name() == "bootstrap_blocks" && args.len() == 5 => {
                        self.resample_blocks(args, callee.span, expr.span)
                    }
                    ExprKind::Builtin(op) if op.kind() == BuiltinKind::Operation => {
                        ExprKind::Perform { op, args }
                    }
                    ExprKind::Builtin(handler) if handler.kind() == BuiltinKind::Handler => {
                        ExprKind::Handle { handler, args }
                    }
                    _ => ExprKind::Call { callee: boxed(callee), args },
                }
            }
            ast::ExprKind::Field { base, name } => {
                ExprKind::Field { base: boxed(self.expr("base", base)), name: name.name.clone() }
            }
            ast::ExprKind::Index { base, index } => {
                let args = vec![self.expr("base", base), self.expr("index", index)];
                ExprKind::Prim { op: Prim::Index, args }
            }
            ast::ExprKind::Unary { op, operand } => {
                let op = match op {
                    ast::UnaryOp::Not => Prim::Not,
                    ast::UnaryOp::Neg => Prim::Neg,
                };
                ExprKind::Prim { op, args: vec![self.expr("operand", operand)] }
            }
            ast::ExprKind::Binary { op, lhs, rhs, .. } => {
                let lhs = self.expr("lhs", lhs);
                match prim(*op) {
                    Ok(op) => ExprKind::Prim { op, args: vec![lhs, self.expr("rhs", rhs)] },
                    Err(origin) => {
                        // a && b = case a { true => b, false => false }
                        // a || b = case a { true => true, false => b }
                        let rhs = self.expr("rhs", rhs);
                        let short = origin == CaseOrigin::Or;
                        let constant = Expr {
                            kind: ExprKind::Bool(short),
                            site: self.step("short", |l| l.site(lhs.span)),
                            span: lhs.span,
                        };
                        let (on_true, on_false) =
                            if short { (constant, rhs) } else { (rhs, constant) };
                        ExprKind::Case {
                            arms: vec![
                                Arm { pattern: bool_pattern(true, on_true.span), body: on_true },
                                Arm { pattern: bool_pattern(false, on_false.span), body: on_false },
                            ],
                            scrutinee: boxed(lhs),
                            origin,
                        }
                    }
                }
            }
            ast::ExprKind::Hole => ExprKind::Hole,
            ast::ExprKind::Error => ExprKind::Error,
        };
        Expr { kind, site, span }
    }

    /// `T { ..base, x: e }` is `{ let T { y, z } = base; T { x: e, y: y, z: z } }`
    /// over the fields that no override names. Taking the base apart keeps the
    /// sources and dates of each remaining field separate.
    fn record_update(
        &mut self,
        ty: SymbolId,
        base: Expr,
        mut fields: Vec<(String, Expr)>,
        written: &[ast::FieldInit],
        span: Span,
    ) -> ExprKind {
        let symbol = &self.cx.symbols[ty.0 as usize];
        let (module, name) = (symbol.module.0 as usize, symbol.name.clone());
        let declared = self.cx.modules[module].tree.items.iter().find_map(|i| match &i.kind {
            ast::ItemKind::Struct { name: n, fields, .. } if n.name == name => Some(fields),
            _ => None,
        });
        let mut kept = Vec::new();
        for field in declared.into_iter().flatten().map(|f| f.name.name.clone()) {
            if written.iter().any(|f| f.name.name == field) {
                continue;
            }
            let local = LocalId(self.scope.locals.len() as u32);
            self.scope.locals.push(Local { name: field.clone(), span: base.span });
            let site = self.step(format!("keep:{field}"), |l| l.site(base.span));
            let value = Expr { kind: ExprKind::Local(local), site, span: base.span };
            fields.push((field.clone(), value));
            kept.push((field, local));
        }
        let annotation = Type {
            head: TypeHead::Symbol(ty),
            args: Vec::new(),
            units: Vec::new(),
            epoch: None,
            standing: None,
            span: base.span,
        };
        let pattern = Pattern { kind: PatternKind::Record { ty, fields: kept }, span: base.span };
        let site = self.step("update", |l| l.site(span));
        ExprKind::Block {
            lets: vec![Let { pattern, ty: Some(annotation), value: base }],
            result: Box::new(Expr {
                kind: ExprKind::Record { ty, fields, update: true },
                site,
                span,
            }),
        }
    }

    /// `bootstrap_window(key, xs, count, event)` draws one start and takes the
    /// window there: `{ let list = xs; let count = count;
    /// window(list, sample(key, WindowStart(list, count), event), count) }`.
    fn resample(&mut self, args: Vec<Expr>, name: Span, span: Span) -> ExprKind {
        let [key, list, count, event] = <[Expr; 4]>::try_from(args).expect("four arguments");
        let mut lets = Vec::new();
        let list = self.hold(&mut lets, "rows", list);
        let count = self.hold(&mut lets, "count", count);
        let result = Box::new(self.one_block(key, list, count, event, name, span));
        ExprKind::Block { lets, result }
    }

    /// `bootstrap_blocks(key, xs, size, count, event)` lays blocks end to end:
    /// `{ let rows = xs; let size = size; let count = count;
    /// joined(map(blocks(count, size), |block|
    ///     bootstrap_window((key, block), rows, size, event)), count) }`.
    fn resample_blocks(&mut self, args: Vec<Expr>, name: Span, span: Span) -> ExprKind {
        let [key, list, size, count, event] = <[Expr; 5]>::try_from(args).expect("five arguments");
        let mut lets = Vec::new();
        let list = self.hold(&mut lets, "rows", list);
        let size = self.hold(&mut lets, "block", size);
        let count = self.hold(&mut lets, "count", count);
        let block = LocalId(self.scope.locals.len() as u32);
        self.scope.locals.push(Local { name: "block".into(), span: key.span });
        let at = key.span;
        let number = self.read("key/block", (block, at));
        let site = self.step("key", |l| l.site(at));
        let key = Expr { kind: ExprKind::Tuple(vec![key, number]), site, span: at };
        let body = Box::new(self.one_block(key, list, size, event, name, span));
        let site = self.step("step", |l| l.site(span));
        let step = Expr { kind: ExprKind::Lambda { params: vec![block], body }, site, span };
        let numbers = vec![self.read("blocks/count", count), self.read("blocks/size", size)];
        let prim = |l: &mut Self, role: &str, op: Prim, args: Vec<Expr>| {
            let site = l.step(role, |l| l.site(span));
            Expr { kind: ExprKind::Prim { op, args }, site, span }
        };
        let numbers = prim(self, "blocks", Prim::Blocks, numbers);
        let drawn = self.prelude_call("map", "map", vec![numbers, step], name, span);
        let joined = vec![drawn, self.read("joined/count", count)];
        let result = Box::new(prim(self, "joined", Prim::Joined, joined));
        ExprKind::Block { lets, result }
    }

    /// Binds a value, so that sugar can read it more than once.
    fn hold(&mut self, lets: &mut Vec<Let>, name: &str, value: Expr) -> (LocalId, Span) {
        let local = LocalId(self.scope.locals.len() as u32);
        self.scope.locals.push(Local { name: name.into(), span: value.span });
        let at = value.span;
        let pattern = Pattern { kind: PatternKind::Bind(local), span: at };
        lets.push(Let { pattern, ty: None, value });
        (local, at)
    }

    fn read(&mut self, role: &str, (local, at): (LocalId, Span)) -> Expr {
        let site = self.step(role, |l| l.site(at));
        Expr { kind: ExprKind::Local(local), site, span: at }
    }

    fn prelude_call(
        &mut self,
        role: &str,
        function: &str,
        args: Vec<Expr>,
        name: Span,
        span: Span,
    ) -> Expr {
        let builtin = Builtin::lookup(function).expect("a prelude name");
        let at = self.step(format!("{role}/callee"), |l| l.site(name));
        let callee = Expr { kind: ExprKind::Builtin(builtin), site: at, span: name };
        let site = self.step(role, |l| l.site(span));
        Expr { kind: ExprKind::Call { callee: Box::new(callee), args }, site, span }
    }

    /// `window(list, sample(key, WindowStart(list, count), event), count)`.
    fn one_block(
        &mut self,
        key: Expr,
        list: (LocalId, Span),
        count: (LocalId, Span),
        event: Expr,
        name: Span,
        span: Span,
    ) -> Expr {
        let law = vec![self.read("law/list", list), self.read("law/count", count)];
        let law = self.prelude_call("law", "WindowStart", law, name, span);
        let op = Builtin::lookup("sample").expect("a prelude name");
        let start = Expr {
            kind: ExprKind::Perform { op, args: vec![key, law, event] },
            site: self.step("start", |l| l.site(span)),
            span,
        };
        let taken = vec![self.read("list", list), start, self.read("count", count)];
        self.prelude_call("window", "window", taken, name, span)
    }

    fn exprs(&mut self, role: &str, items: &[ast::Expr]) -> Vec<Expr> {
        self.exprs_from(role, 0, items)
    }

    fn exprs_from(&mut self, role: &str, first: usize, items: &[ast::Expr]) -> Vec<Expr> {
        let numbered = items.iter().enumerate();
        numbered.map(|(i, e)| self.expr(format!("{role}{}", first + i), e)).collect()
    }

    /// Splits a dotted path into the thing it names and field projections.
    fn value_path(&mut self, path: &Path, site: SiteId) -> Expr {
        let first = &path.segments[0];
        let local =
            self.visible.iter().rev().find(|(name, _)| *name == first.name).map(|(_, id)| *id);
        let (kind, used) = match local {
            Some(id) => (ExprKind::Local(id), 1),
            None => {
                let Some((found, used)) = self.find(path, Want::Value) else {
                    return Expr { kind: ExprKind::Error, site, span: path.span };
                };
                let head = match found {
                    Found::Symbol(id) if self.cx.kind(id).is_type() => Some(TypeHead::Symbol(id)),
                    Found::Builtin(b) if b.is_type() => Some(TypeHead::Builtin(b)),
                    _ => None,
                };
                match (head, path.segments.get(used)) {
                    (Some(head), Some(member)) if member.name == "check" => {
                        (ExprKind::CheckedNarrow(head), used + 1)
                    }
                    (Some(_), Some(_)) => {
                        self.cx.no_member(self.module, path, used, found);
                        return Expr { kind: ExprKind::Error, site, span: path.span };
                    }
                    _ => match found {
                        Found::Symbol(id) if self.cx.kind(id) == SymbolKind::Data => {
                            (ExprKind::ReadData(id), used)
                        }
                        Found::Symbol(id) => (ExprKind::Symbol(id), used),
                        Found::Builtin(builtin) => (ExprKind::Builtin(builtin), used),
                    },
                }
            }
        };
        let mut expr = Expr { kind, site, span: first.span.to(path.segments[used - 1].span) };
        for field in &path.segments[used..] {
            // The outermost projection keeps the path's own site.
            let inner = self.step(format!("of:{}", field.name), |l| l.site(expr.span));
            expr.site = inner;
            expr = Expr {
                span: expr.span.to(field.span),
                kind: ExprKind::Field { base: Box::new(expr), name: field.name.clone() },
                site,
            };
        }
        expr
    }
}

/// Numbers repeated keys so that sibling sites stay distinct.
#[derive(Default)]
struct Occurrences(BTreeMap<String, u32>);

impl Occurrences {
    fn next(&mut self, key: String) -> String {
        let count = self.0.entry(key.clone()).or_insert(0);
        *count += 1;
        if *count == 1 { key } else { format!("{key}~{}", *count - 1) }
    }
}

/// The names a statement binds identify it, so reordering unrelated ones is harmless.
fn let_key(pattern: &ast::Pattern) -> String {
    let mut names = Vec::new();
    bound_names(pattern, &mut names);
    if names.is_empty() {
        return "_".into();
    }
    names.iter().map(|n| n.name.as_str()).collect::<Vec<_>>().join("+")
}

/// The constructors an arm selects. Binder names do not matter.
fn arm_key(pattern: &ast::Pattern) -> String {
    match &pattern.kind {
        ast::PatternKind::Wildcard | ast::PatternKind::Bind(_) => "_".into(),
        ast::PatternKind::Unit => "()".into(),
        ast::PatternKind::Paren(inner) => arm_key(inner),
        ast::PatternKind::Tuple(items) => {
            format!("({})", items.iter().map(arm_key).collect::<Vec<_>>().join(","))
        }
        ast::PatternKind::Ctor { path, args } if args.is_empty() => path.text(),
        ast::PatternKind::Ctor { path, args } => {
            format!("{}({})", path.text(), args.iter().map(arm_key).collect::<Vec<_>>().join(","))
        }
        ast::PatternKind::Record { path, .. } => path.text(),
    }
}

fn bound_names<'p>(pattern: &'p ast::Pattern, out: &mut Vec<&'p Ident>) {
    match &pattern.kind {
        ast::PatternKind::Wildcard | ast::PatternKind::Unit => {}
        ast::PatternKind::Paren(inner) => bound_names(inner, out),
        ast::PatternKind::Tuple(items) => items.iter().for_each(|p| bound_names(p, out)),
        ast::PatternKind::Bind(name) => out.push(name),
        ast::PatternKind::Ctor { args, .. } => args.iter().for_each(|a| bound_names(a, out)),
        ast::PatternKind::Record { fields, .. } => out.extend(fields),
    }
}

fn bool_pattern(value: bool, span: Span) -> Pattern {
    Pattern { kind: PatternKind::Bool(value), span }
}

fn prim(op: ast::BinaryOp) -> Result<Prim, CaseOrigin> {
    use ast::BinaryOp;
    Ok(match op {
        BinaryOp::Mul => Prim::Mul,
        BinaryOp::Div => Prim::Div,
        BinaryOp::Add => Prim::Add,
        BinaryOp::Sub => Prim::Sub,
        BinaryOp::Lt => Prim::Lt,
        BinaryOp::Le => Prim::Le,
        BinaryOp::Gt => Prim::Gt,
        BinaryOp::Ge => Prim::Ge,
        BinaryOp::Eq => Prim::Eq,
        BinaryOp::Ne => Prim::Ne,
        BinaryOp::And => return Err(CaseOrigin::And),
        BinaryOp::Or => return Err(CaseOrigin::Or),
    })
}
