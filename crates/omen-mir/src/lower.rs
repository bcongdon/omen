//! Lowers a typed program to portable code.
//!
//! Definitions come first in dependency order and blocks before the code that
//! runs them, so every [`CodeId`] refers backwards.

use crate::module::*;
use omen_diag::{Code as DiagCode, Diagnostic, Phase, SourceMap, Span};
use omen_hir::Builtin;
use omen_hir::hir::{
    self, CaseOrigin, CheckMode, Definition, Expr, ExprKind, LocalId, ModuleId, Pattern,
    PatternKind, Prim, Scope, SymbolId, TypeHead, Usage,
};
use omen_types::{Const, Dom, Owner, Table, Ty, Typed};
use std::collections::{BTreeMap, HashMap};

/// Source location of each entry of [`Module::sites`]. Kept apart so that
/// moving code does not change a module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub file: String,
    pub start: usize,
    pub end: usize,
}

pub(crate) struct Lowered {
    pub module: Module,
    pub locations: Vec<Location>,
}

struct Frame {
    ops: Vec<Op>,
    slots: Vec<Use>,
    map: BTreeMap<LocalId, Slot>,
    captures: Vec<Capture>,
    params: u32,
}

struct Lower<'t> {
    typed: &'t Typed,
    sources: &'t SourceMap,
    module: Module,
    locations: Vec<Location>,
    /// Code of each function, constant, policy, sensor, and predicate.
    codes: BTreeMap<SymbolId, CodeId>,
    policies: BTreeMap<SymbolId, PolicyId>,
    sensors: BTreeMap<SymbolId, SensorId>,
    credals: BTreeMap<SymbolId, CredalId>,
    hooks: BTreeMap<SymbolId, HookId>,
    axes: BTreeMap<SymbolId, AxisId>,
    latents: BTreeMap<SymbolId, LatentId>,
    types: HashMap<Ty, TypeId>,
    sites: HashMap<String, SiteId>,
    // The declaration being lowered.
    owner: Owner,
    home: ModuleId,
    scope: &'t Scope,
    table: &'t Table,
    namespace: String,
    frames: Vec<Frame>,
    problems: Vec<Diagnostic>,
}

pub(crate) fn lower(typed: &Typed, sources: &SourceMap) -> Result<Lowered, Vec<Diagnostic>> {
    static EMPTY: Scope = Scope { locals: Vec::new(), sites: Vec::new() };
    let no_table = Table::default();
    let ledger = typed.ledger.iter().map(|s| Source {
        id: s.id.clone(),
        kind: match s.kind {
            omen_hir::Standing::Fact => SourceKind::Fact,
            omen_hir::Standing::Calibrated => SourceKind::Calibrated,
            omen_hir::Standing::Guess => SourceKind::Guess,
            omen_hir::Standing::Preference => SourceKind::Preference,
            omen_hir::Standing::Decision => SourceKind::Decision,
        },
        detail: s.detail.clone(),
        n: s.n,
    });
    let module = Module {
        format: FORMAT,
        types: Vec::new(),
        constants: Vec::new(),
        codes: Vec::new(),
        policies: Vec::new(),
        sensors: Vec::new(),
        hooks: Vec::new(),
        axes: Vec::new(),
        latents: Vec::new(),
        comparisons: Vec::new(),
        credals: Vec::new(),
        sources: ledger.collect(),
        sites: Vec::new(),
        keys: Vec::new(),
        guards: Vec::new(),
        roots: Vec::new(),
    };
    let mut lower = Lower {
        typed,
        sources,
        module,
        locations: Vec::new(),
        codes: BTreeMap::new(),
        policies: BTreeMap::new(),
        sensors: BTreeMap::new(),
        credals: BTreeMap::new(),
        hooks: BTreeMap::new(),
        axes: BTreeMap::new(),
        latents: BTreeMap::new(),
        types: HashMap::new(),
        sites: HashMap::new(),
        owner: Owner::Root(0),
        home: typed.program.entry,
        scope: &EMPTY,
        table: &no_table,
        namespace: String::new(),
        frames: Vec::new(),
        problems: Vec::new(),
    };
    lower.program();
    if lower.problems.is_empty() {
        Ok(Lowered { module: lower.module, locations: lower.locations })
    } else {
        Err(lower.problems)
    }
}

fn usage(usage: Usage) -> Use {
    match usage {
        Usage::Unrestricted => Use::Free,
        Usage::Affine => Use::Affine,
        Usage::Linear => Use::Linear,
    }
}

fn domain(dom: Dom) -> Domain {
    match dom {
        Dom::Any => Domain::Open,
        Dom::Rat => Domain::Rat,
        Dom::Real => Domain::Real,
    }
}

fn law(name: &str) -> Option<Law> {
    Some(match name {
        "Bernoulli" => Law::Bernoulli,
        "Categorical" => Law::Categorical,
        "Beta" => Law::Beta,
        "Uniform01" => Law::Uniform01,
        "UniformInt" => Law::UniformInt,
        "Normal" => Law::Normal,
        "Gamma" => Law::Gamma,
        "Poisson" => Law::Poisson,
        "uniform" => Law::Uniform,
        "lognormal90" => Law::LogNormal90,
        "WindowStart" => Law::WindowStart,
        "GaussianCopula" => Law::GaussianCopula,
        _ => return None,
    })
}

fn builtin_tag(builtin: Builtin) -> u32 {
    match builtin.kind() {
        omen_hir::BuiltinKind::Constructor { index, .. } => index.into(),
        _ => 0,
    }
}

impl<'t> Lower<'t> {
    fn program(&mut self) {
        let typed = self.typed;
        let program = &typed.program;
        for id in &program.order {
            self.declaration(*id);
        }
        for (index, provide) in program.provides.iter().enumerate() {
            let table = &typed.tables[&Owner::Provide(index as u32)];
            let Some(known) = table.constant(&provide.value) else {
                self.bug(provide.module, provide.span, "a fixture has no constant value");
                continue;
            };
            let value = self.value(known);
            let id = self.intern(value);
            if let Some(hook) = self.hooks.get(&provide.hook) {
                self.module.hooks[hook.index()].fixture = Some(id);
            }
        }
        for (index, require) in program.requires.iter().enumerate() {
            self.enter(Owner::Require(index as u32), require.module, &require.scope, None);
            let name = format!("require:{}.{index}", program.module(require.module).name);
            let code = self.body(name, &[], |l| l.expr(&require.value));
            self.module.guards.push(code);
        }
        for (index, root) in program.roots.iter().enumerate() {
            let kind = match root.kind {
                hir::RootKind::Reject { .. } => continue,
                hir::RootKind::Report { .. } => RootKind::Report,
                hir::RootKind::Check(CheckMode::Exact) => RootKind::Exact,
                hir::RootKind::Check(CheckMode::Always) => RootKind::Always,
                hir::RootKind::Check(CheckMode::Possible) => RootKind::Possible,
                hir::RootKind::Check(CheckMode::Estimate) => RootKind::Estimate,
            };
            self.enter(Owner::Root(index as u32), root.module, &root.scope, None);
            let (code, result) = if kind == RootKind::Report {
                let ty = self.table.ty(&root.value).clone();
                let code = self.body(root.id.clone(), &[], |l| l.expr(&root.value));
                (code, Some(self.ty(&ty)))
            } else {
                let code = self.body(root.id.clone(), &[], |l| l.assertion(&root.value));
                self.module.codes[code.index()].result = None;
                (code, None)
            };
            self.module.roots.push(Root { id: root.id.clone(), kind, code, result });
        }
    }

    fn enter(&mut self, owner: Owner, module: ModuleId, scope: &'t Scope, namespace: Option<&str>) {
        self.owner = owner;
        self.home = module;
        self.scope = scope;
        self.table = &self.typed.tables[&owner];
        self.namespace = match namespace {
            Some(name) => name.to_string(),
            None => self.typed.program.module(module).path.clone(),
        };
    }

    fn declaration(&mut self, id: SymbolId) {
        let symbol = self.typed.program.symbol(id);
        let (name, module, scope) = (symbol.id.clone(), symbol.module, &symbol.scope);
        let owner = Owner::Symbol(id);
        let source = |l: &Self| l.typed.declared.get(&id).map_or(SourceId(0), |s| SourceId(*s));
        match &symbol.def {
            Definition::Data { .. } => {
                let ty = self.ty(&self.typed.types[&id].clone());
                let hook = Hook { id: name, ty, source: source(self), fixture: None };
                self.hooks.insert(id, HookId(self.module.hooks.len() as u32));
                self.module.hooks.push(hook);
            }
            Definition::Const { value, .. } => {
                self.enter(owner, module, scope, None);
                let own = self.typed.declared.get(&id).copied();
                let code = self.body(name.clone(), &[], |l| {
                    l.expr(value);
                    if let Some(own) = own {
                        l.emit(Op::Mark(SourceId(own)));
                    }
                });
                if self.typed.uncertain.contains(&id) {
                    self.latents.insert(id, LatentId(self.module.latents.len() as u32));
                    self.module.latents.push(Latent { id: name, law: code });
                } else {
                    self.codes.insert(id, code);
                }
            }
            Definition::Alias { predicate: Some(predicate), .. } => {
                self.enter(owner, module, scope, None);
                let code = self.body(name, &[predicate.this], |l| l.expr(&predicate.value));
                self.codes.insert(id, code);
            }
            Definition::Fn(f) => {
                self.enter(owner, module, scope, Some(&f.draw_namespace));
                let params: Vec<LocalId> = f.params.iter().map(|p| p.local).collect();
                let code = self.body(name, &params, |l| l.expr(&f.body));
                self.codes.insert(id, code);
            }
            Definition::Policy(p) => {
                self.enter(owner, module, scope, Some(&p.draw_namespace));
                let view = self.table.local(p.param.local).clone();
                let natural = self.body(name.clone(), &[p.param.local], |l| l.expr(&p.body));
                let (view, action) = (self.ty(&view), self.ty(&self.typed.types[&id].clone()));
                self.policies.insert(id, PolicyId(self.module.policies.len() as u32));
                let policy = Policy { id: name, natural, view, action, source: source(self) };
                self.module.policies.push(policy);
            }
            Definition::Sensor(s) => {
                self.enter(owner, module, scope, None);
                let kernel = self.body(name.clone(), &[s.param.local], |l| l.expr(&s.body));
                self.sensors.insert(id, SensorId(self.module.sensors.len() as u32));
                let rationale = s.rationale.clone();
                self.module.sensors.push(Sensor { id: name, rationale, kernel });
            }
            Definition::Credal(_) => {
                let Some(set) = self.typed.credals.get(&id) else {
                    return self.bug(module, symbol.span, "a credal set was not checked");
                };
                let axes = set.axes.iter().map(|a| self.axis(*a)).collect();
                let bounds = set.bounds.iter().map(|b| Bound {
                    coefficients: b.coefficients.clone(),
                    constant: b.constant,
                    equal: b.equal,
                });
                let bounds = bounds.collect();
                self.credals.insert(id, CredalId(self.module.credals.len() as u32));
                self.module.credals.push(Credal { id: name, axes, bounds, source: source(self) });
            }
            _ => {}
        }
    }

    // ---- tables -------------------------------------------------------

    /// Reports a broken promise from an earlier phase.
    fn bug(&mut self, module: ModuleId, span: Span, what: &str) {
        let path = &self.typed.program.module(module).path;
        let message = format!("The compiler could not lower this: {what}.");
        let mut d = Diagnostic::in_phase(DiagCode::EInternal, Phase::Mir, message);
        if let Some(source) = self.sources.get(path) {
            d = d.at(source, span, "lowered here");
        }
        self.problems.push(d);
    }

    fn intern(&mut self, value: Value) -> ConstId {
        let known = self.module.constants.iter().position(|v| *v == value);
        let index = known.unwrap_or_else(|| {
            self.module.constants.push(value);
            self.module.constants.len() - 1
        });
        ConstId(index as u32)
    }

    fn variant_index(&self, id: SymbolId) -> u32 {
        match self.typed.program.symbol(id).def {
            Definition::Variant { index, .. } => index,
            _ => 0,
        }
    }

    fn value(&self, known: &Const) -> Value {
        let all = |items: &[Const]| items.iter().map(|v| self.value(v)).collect::<Vec<_>>();
        match known {
            Const::Unit => Value::Unit,
            Const::Bool(b) => Value::Bool(*b),
            Const::Num(n) => Value::Number(*n),
            Const::Date(day) => Value::Date(*day),
            Const::Str(text) => Value::Str(text.clone()),
            Const::Variant(id, args) => Value::Variant(self.variant_index(*id), all(args)),
            Const::BuiltinVariant(b, args) => Value::Variant(builtin_tag(*b), all(args)),
            Const::Record(_, fields) | Const::Tuple(fields) => Value::Product(all(fields)),
            Const::List(items) => Value::List(all(items)),
            Const::Law(b, args) => match law(b.name()) {
                Some(law) => Value::Law(law, all(args)),
                None => Value::Unit,
            },
        }
    }

    fn axis(&mut self, id: SymbolId) -> AxisId {
        if let Some(axis) = self.axes.get(&id) {
            return *axis;
        }
        let program = &self.typed.program;
        let members = match &program.symbol(id).def {
            Definition::Enum { variants } => {
                variants.iter().map(|v| program.symbol(*v).name.clone()).collect()
            }
            _ => Vec::new(),
        };
        let axis = AxisId(self.module.axes.len() as u32);
        self.module.axes.push(Axis { id: program.symbol(id).id.clone(), members });
        self.axes.insert(id, axis);
        axis
    }

    fn ty(&mut self, ty: &Ty) -> TypeId {
        if let Some(id) = self.types.get(ty) {
            return *id;
        }
        let typed = self.typed;
        let layout = match ty {
            Ty::Unit | Ty::Error | Ty::Hole | Ty::Assertion => Layout::Unit,
            Ty::Bool => Layout::Bool,
            Ty::Int => Layout::Int,
            Ty::Str => Layout::Str,
            Ty::Date => Layout::Date,
            Ty::Weekday => Layout::Weekday,
            Ty::Event => Layout::Event,
            Ty::Num(dom, _) => Layout::Number(domain(*dom)),
            Ty::Prob(dom) => Layout::Prob(domain(*dom)),
            Ty::Refined(id, base) => {
                let base = self.ty(base);
                Layout::Refined { base, predicate: self.codes[id] }
            }
            Ty::List(item) => Layout::List(self.ty(item)),
            Ty::Map(key, value) => Layout::Map(self.ty(key), self.ty(value)),
            Ty::Vec(item, n) => Layout::Vec(self.ty(item), *n),
            Ty::Simplex(n) => Layout::Simplex(*n),
            Ty::Option(item) => Layout::Option(self.ty(item)),
            Ty::By(bound, item) => Layout::By(self.ty(bound), self.ty(item)),
            Ty::Dist(item) => Layout::Dist(self.ty(item)),
            Ty::Series(item) => Layout::Series(self.ty(item)),
            Ty::Record(item) => Layout::Record(self.ty(item)),
            Ty::Tuple(items) => Layout::Tuple(items.iter().map(|t| self.ty(t)).collect()),
            Ty::Nominal(id) => {
                let symbol = typed.program.symbol(*id);
                let name = symbol.id.clone();
                match &symbol.def {
                    Definition::Enum { variants } => {
                        let mut all = Vec::new();
                        for variant in variants {
                            let payload = typed.fields.get(variant).cloned().unwrap_or_default();
                            let payload = payload.iter().map(|(_, t)| self.ty(t)).collect();
                            all.push((typed.program.symbol(*variant).name.clone(), payload));
                        }
                        Layout::Enum { name, variants: all }
                    }
                    _ => {
                        let fields = typed.fields.get(id).cloned().unwrap_or_default();
                        let fields = fields.iter().map(|(n, t)| (n.clone(), self.ty(t))).collect();
                        Layout::Struct { name, fields }
                    }
                }
            }
            Ty::Peek(id) => Layout::Peek(self.ty(&Ty::Nominal(*id))),
            Ty::Strata(axis, item) => {
                let axis = self.axis(*axis);
                Layout::Strata(axis, self.ty(item))
            }
            Ty::Study(study) => Layout::Study(self.policies[&study.policy]),
            Ty::Table(policy) => Layout::Table(self.policies[policy]),
            Ty::ByPolicy(policy, item) => {
                let item = self.ty(item);
                Layout::ByPolicy(self.policies[policy], item)
            }
        };
        let id = TypeId(self.module.types.len() as u32);
        let entry =
            Type { schema: ty.schema(&typed.program), usage: usage(typed.usage(ty)), layout };
        self.module.types.push(entry);
        self.types.insert(ty.clone(), id);
        id
    }

    fn site(&mut self, expr: &Expr) -> SiteId {
        let id = self.scope.site(expr.site).id.clone();
        if let Some(known) = self.sites.get(&id) {
            return *known;
        }
        let site = SiteId(self.module.sites.len() as u32);
        self.locations.push(Location {
            file: self.typed.program.module(self.home).path.clone(),
            start: expr.span.start,
            end: expr.span.end,
        });
        self.module.sites.push(id.clone());
        self.module.keys.push(None);
        self.sites.insert(id, site);
        site
    }

    // ---- code ---------------------------------------------------------

    fn frame(&mut self) -> &mut Frame {
        self.frames.last_mut().expect("code is being emitted")
    }

    fn emit(&mut self, op: Op) {
        self.frame().ops.push(op);
    }

    fn here(&mut self) -> u32 {
        self.frame().ops.len() as u32
    }

    /// Emits a jump to be aimed later.
    fn jump(&mut self, op: fn(u32) -> Op) -> usize {
        self.emit(op(u32::MAX));
        self.frame().ops.len() - 1
    }

    fn aim(&mut self, at: usize) {
        let here = self.here();
        match &mut self.frame().ops[at] {
            Op::Jump(target) | Op::JumpUnless(target) => *target = here,
            _ => unreachable!("only jumps are aimed"),
        }
    }

    fn usage(&self, ty: &Ty) -> Use {
        usage(self.typed.usage(ty))
    }

    fn new_slot(&mut self, usage: Use) -> Slot {
        let frame = self.frame();
        frame.slots.push(usage);
        Slot(frame.slots.len() as u32 - 1)
    }

    fn declare(&mut self, id: LocalId) -> Slot {
        let usage = self.usage(self.table.local(id));
        let slot = self.new_slot(usage);
        self.frame().map.insert(id, slot);
        slot
    }

    /// Finds a local, capturing it through every enclosing block.
    fn slot(&mut self, id: LocalId) -> Slot {
        let found = self.frames.iter().rposition(|f| f.map.contains_key(&id));
        let Some(depth) = found else {
            self.bug(self.home, self.scope.local(id).span, "a local is out of scope");
            return Slot(0);
        };
        let mut slot = self.frames[depth].map[&id];
        for frame in &mut self.frames[depth + 1..] {
            let usage = Use::Free;
            frame.slots.push(usage);
            let inner = Slot(frame.slots.len() as u32 - 1);
            frame.captures.push(Capture { outer: slot, inner });
            frame.map.insert(id, inner);
            slot = inner;
        }
        slot
    }

    fn body(&mut self, name: String, params: &[LocalId], inner: impl FnOnce(&mut Self)) -> CodeId {
        self.frames.push(Frame {
            ops: Vec::new(),
            slots: Vec::new(),
            map: BTreeMap::new(),
            captures: Vec::new(),
            params: params.len() as u32,
        });
        for param in params {
            self.declare(*param);
        }
        inner(self);
        let frame = self.frames.pop().expect("pushed above");
        let mut code = Code {
            name,
            namespace: self.namespace.clone(),
            params: frame.params,
            captures: frame.captures,
            slots: frame.slots,
            result: Some(Use::Free),
            stack: 0,
            ops: frame.ops,
        };
        let id = CodeId(self.module.codes.len() as u32);
        // The verifier recomputes both and refuses any disagreement.
        if let Some((stack, result)) = crate::verify::measure(&self.module, &code) {
            code.stack = stack;
            code.result = Some(result);
        }
        self.module.codes.push(code);
        id
    }

    fn block(&mut self, params: &[LocalId], expr: &Expr) -> CodeId {
        let name = self.scope.site(expr.site).id.clone();
        self.body(name, params, |l| l.expr(expr))
    }

    fn all(&mut self, args: &[Expr]) {
        args.iter().for_each(|a| self.expr(a));
    }

    fn constant(&mut self, value: Value) {
        let id = self.intern(value);
        self.emit(Op::Const(id));
    }

    fn pure(&mut self, args: &[Expr], op: Pure) {
        self.all(args);
        self.emit(Op::Pure(op));
    }

    /// Emits a value for a draw's timing.
    fn event(&mut self, expr: &Expr) {
        self.expr(expr);
        if self.table.ty(expr).base() == Ty::Date {
            self.emit(Op::Event(Timing::At));
        }
    }

    fn named(&self, expr: &Expr) -> Option<SymbolId> {
        match &expr.kind {
            ExprKind::Symbol(id) => Some(*id),
            _ => None,
        }
    }

    /// The local a chain of field reads starts from.
    fn place(expr: &Expr) -> Option<LocalId> {
        match &expr.kind {
            ExprKind::Local(id) => Some(*id),
            _ => None,
        }
    }

    /// Reads without consuming.
    fn read(&mut self, expr: &Expr) {
        if self.usage(self.table.ty(expr)) == Use::Free {
            return self.expr(expr);
        }
        match (&expr.kind, Self::place(expr)) {
            (_, Some(id)) => {
                let slot = self.slot(id);
                self.emit(Op::Peek(slot));
            }
            (ExprKind::Field { base, name }, None) => {
                self.read(base);
                self.field(base, name, expr.span);
            }
            _ => self.bug(self.home, expr.span, "a resource is read without a name"),
        }
    }

    fn field(&mut self, base: &Expr, name: &str, span: Span) {
        let index = match self.table.ty(base) {
            Ty::Nominal(id) | Ty::Peek(id) => {
                self.typed.fields.get(id).and_then(|f| f.iter().position(|(n, _)| n == name))
            }
            Ty::Record(_) => ["id", "event", "available", "value"].iter().position(|n| *n == name),
            _ => None,
        };
        match index {
            Some(index) => self.emit(Op::Field(index as u32)),
            None => self.bug(self.home, span, "a field has no position"),
        }
    }

    fn expr(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Unit => self.constant(Value::Unit),
            ExprKind::Bool(value) => self.constant(Value::Bool(*value)),
            ExprKind::Str(text) => self.constant(Value::Str(text.clone())),
            ExprKind::Number { .. } => match self.table.constant(expr) {
                Some(known) => {
                    let value = self.value(known);
                    self.constant(value);
                }
                None => self.bug(self.home, expr.span, "a literal has no value"),
            },
            ExprKind::Local(id) => {
                let slot = self.slot(*id);
                let free = self.usage(self.table.local(*id)) == Use::Free;
                self.emit(if free { Op::Copy(slot) } else { Op::Move(slot) });
            }
            ExprKind::Symbol(id) => self.symbol(*id, expr.span),
            ExprKind::Builtin(b) => match b.name() {
                "now" => self.emit(Op::Now),
                "pi" => self.emit(Op::Pi),
                "EULER" => self.emit(Op::Euler),
                "latent" => self.emit(Op::Event(Timing::Latent)),
                _ if matches!(b.kind(), omen_hir::BuiltinKind::Constructor { arity: 0, .. }) => {
                    self.constant(Value::Variant(builtin_tag(*b), Vec::new()));
                }
                _ => self.bug(self.home, expr.span, "a built-in name is not a value"),
            },
            ExprKind::ReadData(id) => match self.hooks.get(id) {
                Some(hook) => {
                    let hook = *hook;
                    self.emit(Op::Data(hook));
                }
                None => self.bug(self.home, expr.span, "a hook is missing"),
            },
            ExprKind::Field { base, name } => {
                self.read(base);
                self.field(base, name, expr.span);
            }
            ExprKind::Call { callee, args } => self.call(callee, args, expr),
            ExprKind::Perform { op, args } => self.perform(*op, args, expr),
            ExprKind::Handle { handler, args } => self.handle(*handler, args, expr),
            ExprKind::Decide { epoch, policy, view } => {
                self.expr(epoch);
                self.expr(view);
                let site = self.site(expr);
                let policy = self.policies[policy];
                self.emit(Op::Act(policy, site));
            }
            ExprKind::Update { prior, log, likelihood, variance } => {
                self.expr(prior);
                self.expr(log);
                if let Some(variance) = variance {
                    self.expr(variance);
                }
                let family = match &likelihood.kind {
                    ExprKind::Builtin(b) => law(b.name()),
                    _ => None,
                };
                let Some(family) = family else {
                    return self.bug(self.home, expr.span, "an unknown likelihood");
                };
                let site = self.site(expr);
                self.emit(Op::Update(family, site));
                if let Some(source) = self.typed.marked.get(&(self.owner, expr.site)) {
                    self.emit(Op::Mark(SourceId(*source)));
                }
            }
            ExprKind::Belief { value, epoch } => {
                self.expr(epoch);
                let block = self.block(&[], value);
                let site = self.site(expr);
                self.emit(Op::Belief(block, site));
            }
            ExprKind::Prim { op, args } => self.prim(*op, args, expr.site),
            ExprKind::Case { scrutinee, arms, origin } => {
                if *origin != CaseOrigin::Match {
                    self.expr(scrutinee);
                    let unless = self.jump(Op::JumpUnless);
                    self.expr(&arms[0].body);
                    let end = self.jump(Op::Jump);
                    self.aim(unless);
                    self.expr(&arms[1].body);
                    self.aim(end);
                    return;
                }
                let ty = self.table.ty(scrutinee).clone();
                self.expr(scrutinee);
                let usage = self.usage(&ty);
                let whole = self.new_slot(usage);
                self.emit(Op::Store(whole));
                let mut ends = Vec::new();
                for (index, arm) in arms.iter().enumerate() {
                    let mut misses = Vec::new();
                    // Earlier arms rule out everything the last one lacks.
                    if index + 1 < arms.len() {
                        let mut tests = Vec::new();
                        self.tests(&arm.pattern, &mut Vec::new(), &mut tests);
                        for (path, tag) in tests {
                            self.emit(Op::Test { slot: whole, path, tag });
                            misses.push(self.jump(Op::JumpUnless));
                        }
                    }
                    self.emit(if usage == Use::Free { Op::Copy(whole) } else { Op::Move(whole) });
                    self.bind(&arm.pattern, &ty);
                    self.expr(&arm.body);
                    if misses.is_empty() {
                        break;
                    }
                    ends.push(self.jump(Op::Jump));
                    misses.into_iter().for_each(|at| self.aim(at));
                }
                ends.into_iter().for_each(|at| self.aim(at));
            }
            ExprKind::Block { lets, result } => {
                self.lets(lets);
                self.expr(result);
            }
            ExprKind::Tuple(items) => {
                self.all(items);
                self.emit(Op::Product { count: items.len() as u32, usage: Use::Free });
            }
            ExprKind::List(items) => {
                self.all(items);
                self.emit(Op::List(items.len() as u32));
            }
            ExprKind::Record { ty, fields, .. } => {
                let order = self.typed.fields.get(ty).cloned().unwrap_or_default();
                for (name, _) in &order {
                    match fields.iter().find(|(n, _)| n == name) {
                        Some((_, value)) => self.expr(value),
                        None => self.bug(self.home, expr.span, "a field has no value"),
                    }
                }
                let usage = self.usage(&Ty::Nominal(*ty));
                self.emit(Op::Product { count: order.len() as u32, usage });
            }
            ExprKind::CheckedNarrow(_)
            | ExprKind::Convert(_)
            | ExprKind::Lambda { .. }
            | ExprKind::Hole
            | ExprKind::Error => {
                self.bug(self.home, expr.span, "this is not a value");
            }
        }
    }

    fn lets(&mut self, lets: &[hir::Let]) {
        for statement in lets {
            self.expr(&statement.value);
            let ty = self.table.ty(&statement.value).clone();
            self.bind(&statement.pattern, &ty);
        }
    }

    fn symbol(&mut self, id: SymbolId, span: Span) {
        if let Some(latent) = self.latents.get(&id) {
            let latent = *latent;
            return self.emit(Op::Latent(latent));
        }
        if matches!(self.typed.program.symbol(id).def, Definition::Variant { .. }) {
            return self.constant(Value::Variant(self.variant_index(id), Vec::new()));
        }
        match self.codes.get(&id) {
            Some(code) => {
                let code = *code;
                self.emit(Op::Call(code));
            }
            None => self.bug(self.home, span, "a name has no code"),
        }
    }

    // ---- patterns -----------------------------------------------------

    /// Tags that must match, outermost first.
    fn tests(&self, pattern: &Pattern, path: &mut Vec<u32>, out: &mut Vec<(Vec<u32>, u32)>) {
        let args = match &pattern.kind {
            PatternKind::Variant { variant, args } => {
                out.push((path.clone(), self.variant_index(*variant)));
                args
            }
            PatternKind::BuiltinVariant { variant, args } => {
                out.push((path.clone(), builtin_tag(*variant)));
                args
            }
            PatternKind::Bool(value) => return out.push((path.clone(), (*value).into())),
            PatternKind::Tuple(args) => args,
            _ => return,
        };
        for (index, arg) in args.iter().enumerate() {
            path.push(index as u32);
            self.tests(arg, path, out);
            path.pop();
        }
    }

    /// Takes the value on top and names its parts.
    fn bind(&mut self, pattern: &Pattern, ty: &Ty) {
        match &pattern.kind {
            PatternKind::Bind(id) => {
                let slot = self.declare(*id);
                self.emit(Op::Store(slot));
            }
            PatternKind::Tuple(items) => {
                let types = match ty {
                    Ty::Tuple(types) => types.clone(),
                    _ => vec![Ty::Error; items.len()],
                };
                self.unpack(items, &types);
            }
            PatternKind::Variant { variant, args } if !args.is_empty() => {
                let types = self.typed.fields.get(variant).cloned().unwrap_or_default();
                let types: Vec<Ty> = types.into_iter().map(|(_, t)| t).collect();
                self.unpack(args, &types);
            }
            PatternKind::BuiltinVariant { args, .. } if !args.is_empty() => {
                let item = match ty {
                    Ty::Option(item) | Ty::By(_, item) => (**item).clone(),
                    _ => Ty::Error,
                };
                self.unpack(args, &[item]);
            }
            PatternKind::Record { ty: id, fields } => {
                let all = self.typed.fields.get(id).cloned().unwrap_or_default();
                let uses = all.iter().map(|(_, t)| self.usage(t)).collect();
                self.emit(Op::Unpack(uses));
                for (name, _) in all.iter().rev() {
                    match fields.iter().find(|(n, _)| n == name) {
                        Some((_, local)) => {
                            let slot = self.declare(*local);
                            self.emit(Op::Store(slot));
                        }
                        None => self.emit(Op::Drop),
                    }
                }
            }
            _ => self.emit(Op::Drop),
        }
    }

    fn unpack(&mut self, parts: &[Pattern], types: &[Ty]) {
        let uses = types.iter().map(|t| self.usage(t)).collect();
        self.emit(Op::Unpack(uses));
        for (part, ty) in parts.iter().zip(types).rev() {
            self.bind(part, ty);
        }
    }

    // ---- operations ---------------------------------------------------

    /// Evaluates operands, each on the scale that the operator works in.
    fn operands(&mut self, args: &[Expr], site: hir::SiteId) {
        let factors = self.table.scales.get(&site).copied();
        for (index, arg) in args.iter().enumerate() {
            self.expr(arg);
            let factor = factors.and_then(|f| f.get(index).copied());
            if let Some(factor) = factor {
                let ty = self.table.ty(arg);
                self.times(factor, ty.number().map_or(Domain::Open, |(dom, _)| domain(dom)));
            }
        }
    }

    /// Multiplies by an exact factor. Whole factors first and then a whole
    /// divisor, so that binary64 rounds as little as the scale allows.
    fn times(&mut self, factor: omen_types::Rational, dom: Domain) {
        let whole = |n: i128| omen_types::Rational::new(n, 1).expect("part of a rational");
        for (part, op) in [(factor.numerator(), Binary::Mul), (factor.denominator(), Binary::Div)] {
            if part != 1 {
                self.constant(Value::Number(whole(part)));
                self.emit(Op::Binary(op, dom));
            }
        }
    }

    fn prim(&mut self, op: Prim, args: &[Expr], site: hir::SiteId) {
        match op {
            Prim::Index => return self.pure(args, Pure::At),
            Prim::Blocks => return self.pure(args, Pure::Blocks),
            Prim::Joined => return self.pure(args, Pure::Joined),
            _ => {}
        }
        self.operands(args, site);
        let base = |l: &Self, i: usize| l.table.ty(&args[i]).base();
        let first = base(self, 0);
        // The wider operand decides how both are computed.
        let numeric = |l: &Self| {
            let mut found = Domain::Int;
            for arg in args {
                let ty = l.table.ty(arg).base();
                let own = match ty {
                    Ty::Int => Domain::Int,
                    _ => ty.number().map_or(Domain::Open, |(dom, _)| domain(dom)),
                };
                found = match (found, own) {
                    (Domain::Int, own) => own,
                    (found, Domain::Int | Domain::Open) => found,
                    (_, own) => own,
                };
            }
            // Dividing integers gives a number.
            if op == Prim::Div && found == Domain::Int { Domain::Open } else { found }
        };
        let lowered = match op {
            Prim::Not => Op::Not,
            Prim::Neg => Op::Negate(numeric(self)),
            Prim::Add if first == Ty::Date => Op::Pure(Pure::DateAdd),
            Prim::Sub if first == Ty::Date && base(self, 1) == Ty::Date => Op::Pure(Pure::DateDiff),
            Prim::Sub if first == Ty::Date => Op::Pure(Pure::DateSub),
            Prim::Lt if first == Ty::Date => Op::Pure(Pure::Before),
            Prim::Le if first == Ty::Date => Op::Pure(Pure::NotAfter),
            Prim::Gt if first == Ty::Date => Op::Pure(Pure::LaterDate),
            Prim::Ge if first == Ty::Date => {
                self.emit(Op::Pure(Pure::Before));
                Op::Not
            }
            Prim::Eq if first.number().is_none() => Op::Pure(Pure::Same),
            Prim::Ne if first.number().is_none() => Op::Pure(Pure::Differs),
            _ => {
                let binary = match op {
                    Prim::Add => Binary::Add,
                    Prim::Sub => Binary::Sub,
                    Prim::Mul => Binary::Mul,
                    Prim::Div => Binary::Div,
                    Prim::Lt => Binary::Lt,
                    Prim::Le => Binary::Le,
                    Prim::Gt => Binary::Gt,
                    Prim::Ge => Binary::Ge,
                    Prim::Eq => Binary::Eq,
                    _ => Binary::Ne,
                };
                Op::Binary(binary, numeric(self))
            }
        };
        self.emit(lowered);
    }

    fn call(&mut self, callee: &Expr, args: &[Expr], expr: &Expr) {
        match &callee.kind {
            ExprKind::Symbol(id) => {
                self.all(args);
                if matches!(self.typed.program.symbol(*id).def, Definition::Variant { .. }) {
                    let tag = self.variant_index(*id);
                    return self.emit(Op::Variant { tag, count: args.len() as u32 });
                }
                self.symbol(*id, callee.span);
            }
            ExprKind::CheckedNarrow(head) => {
                self.all(args);
                // The result is `Option<T>`, which names the target.
                let target = match (self.table.ty(expr), head) {
                    (Ty::Option(item), _) => (**item).clone(),
                    (_, TypeHead::Builtin(_)) => Ty::Prob(Dom::Any),
                    _ => Ty::Error,
                };
                let target = self.ty(&target);
                self.emit(Op::Narrow(target));
            }
            ExprKind::Convert(_) => self.operands(args, expr.site),
            ExprKind::Builtin(b) => self.builtin(*b, args, expr),
            _ => self.bug(self.home, callee.span, "this cannot be called"),
        }
    }

    fn builtin(&mut self, builtin: Builtin, args: &[Expr], expr: &Expr) {
        let name = builtin.name();
        if let Some(law) = law(name) {
            self.all(args);
            return self.emit(Op::Law(law, args.len() as u32));
        }
        let lambda = |arg: &Expr| match &arg.kind {
            ExprKind::Lambda { params, body } => Some((params.clone(), body.clone())),
            _ => None,
        };
        match name {
            "fact" | "guess" | "calibrated" | "preference" => {
                self.expr(&args[0]);
                match self.typed.marked.get(&(self.owner, expr.site)) {
                    Some(source) => self.emit(Op::Mark(SourceId(*source))),
                    None => self.bug(self.home, expr.span, "a marker has no ledger entry"),
                }
            }
            "date" => match self.table.constant(expr) {
                Some(Const::Date(day)) => self.constant(Value::Date(*day)),
                _ => self.bug(self.home, expr.span, "a date has no value"),
            },
            "Some" | "Reached" => {
                self.all(args);
                self.emit(Op::Variant { tag: builtin_tag(builtin), count: 1 });
            }
            "hidden_at" => {
                self.all(args);
                self.emit(Op::Event(Timing::HiddenAt));
            }
            "days" | "weeks" => self.operands(args, expr.site),
            "after_tax" => self.pure(args, Pure::AfterTax),
            "as_of_cut" => self.pure(args, Pure::AsOfCut),
            "simplex" => self.pure(args, Pure::Simplex),
            "weekdays" => self.pure(args, Pure::Weekdays),
            "by" => self.pure(args, Pure::By),
            "reached" => self.pure(args, Pure::Reached),
            "mean" => self.pure(args, Pure::Mean),
            "best" => self.pure(args, Pure::Best),
            "value" => self.pure(args, Pure::ScoreOf),
            "value_of_waiting" => self.pure(args, Pure::ValueOfWaiting),
            "peek" => self.read(&args[0]),
            "max" => self.binary_call(Binary::Max, args, expr),
            "min" => self.binary_call(Binary::Min, args, expr),
            "pow" => self.binary_call(Binary::Pow, args, expr),
            "exp" => self.pure(args, Pure::Exp),
            "ln" => self.pure(args, Pure::Ln),
            "sqrt" => self.pure(args, Pure::Sqrt),
            "normal_cdf" => self.pure(args, Pure::NormalCdf),
            "normal_icdf" => self.pure(args, Pure::NormalIcdf),
            "abs" => self.integral_call(args, Pure::Abs, expr),
            "floor" => self.integral_call(args, Pure::Floor, expr),
            "ceil" => self.integral_call(args, Pure::Ceil, expr),
            "round" => self.integral_call(args, Pure::Round, expr),
            "sum" => self.integral_call(args, Pure::Sum, expr),
            "len" => self.pure(args, Pure::Len),
            "year" => self.pure(args, Pure::Year),
            "month" => self.pure(args, Pure::Month),
            "day" => self.pure(args, Pure::Day),
            "weekday" => self.pure(args, Pure::Weekday),
            "months" => self.pure(args, Pure::Months),
            "concat" => self.pure(args, Pure::Concat),
            "get" => self.pure(args, Pure::Get),
            "window" => self.pure(args, Pure::Window),
            "UniformIndex" => self.pure(args, Pure::UniformIndex),
            "WeightedIndex" => self.pure(args, Pure::WeightedIndex),
            "fold" | "scan" | "map" => {
                let (step, before) = args.split_last().expect("a loop has a step");
                self.all(before);
                let Some((params, body)) = lambda(step) else {
                    return self.bug(self.home, step.span, "a loop has no step");
                };
                let step = self.block(&params, &body);
                self.emit(match name {
                    "fold" => Op::Fold(step),
                    "scan" => Op::Scan(step),
                    _ => Op::Map(step),
                });
            }
            "monotone_increasing" => {
                self.expr(&args[0]);
                let Some((params, body)) = lambda(&args[1]) else {
                    return self.bug(self.home, args[1].span, "a sweep has no body");
                };
                let step = self.block(&params, &body);
                self.emit(Op::Monotone(step));
            }
            "correlation" => {
                // Both sides belong to one world, so they share a block.
                let name = self.scope.site(expr.site).id.clone();
                let pair = self.body(name, &[], |l| {
                    l.all(args);
                    l.emit(Op::Product { count: 2, usage: Use::Free });
                });
                let site = self.site(expr);
                self.emit(Op::Reduce(Reducer::Correlation, pair, site));
            }
            _ => self.bug(self.home, expr.span, "an unknown built-in function"),
        }
    }

    /// An operator spelled as a call, in the domain of its result.
    fn binary_call(&mut self, op: Binary, args: &[Expr], expr: &Expr) {
        self.operands(args, expr.site);
        let dom = match self.table.ty(expr).base() {
            Ty::Int => Domain::Int,
            ty => ty.number().map_or(Domain::Open, |(dom, _)| domain(dom)),
        };
        self.emit(Op::Binary(op, dom));
    }

    /// A function whose `Int` results are checked to be in range.
    fn integral_call(&mut self, args: &[Expr], op: Pure, expr: &Expr) {
        self.pure(args, op);
        if self.table.ty(expr).base() == Ty::Int {
            self.emit(Op::Pure(Pure::ToInt));
        }
    }

    fn perform(&mut self, op: Builtin, args: &[Expr], expr: &Expr) {
        let site = self.site(expr);
        let key = match op.name() {
            "sample" | "believe" | "ar1" => Some(&args[0]),
            "measure" => Some(&args[1]),
            _ => None,
        };
        if let Some(key) = key {
            let ty = self.table.ty(key).clone();
            self.module.keys[site.index()] = Some(self.ty(&ty));
        }
        match (op.name(), args.first().and_then(|a| self.named(a))) {
            ("sample", _) => {
                self.all(&args[..2]);
                self.event(&args[2]);
                self.emit(Op::Sample(site));
            }
            ("believe", _) => {
                self.all(args);
                self.emit(Op::Believe(site));
            }
            ("ar1", _) => {
                self.all(args);
                self.emit(Op::Ar1(site));
            }
            ("observe", _) => {
                self.all(args);
                self.emit(Op::Observe(site));
            }
            ("scenario", Some(axis)) => {
                let axis = self.axis(axis);
                self.emit(Op::Scenario(axis, site));
            }
            ("shadow", Some(policy)) => {
                self.expr(&args[1]);
                let policy = self.policies[&policy];
                self.emit(Op::Shadow(policy, site));
            }
            ("measure", Some(sensor)) => {
                self.all(&args[1..]);
                let sensor = self.sensors[&sensor];
                self.emit(Op::Measure(sensor, site));
            }
            _ => self.bug(self.home, expr.span, "an unknown operation"),
        }
    }

    fn handle(&mut self, handler: Builtin, args: &[Expr], expr: &Expr) {
        let site = self.site(expr);
        let first = args.first().and_then(|a| self.named(a));
        let reducer = match handler.name() {
            "expected" => Some(Reducer::Expected),
            "probability" => Some(Reducer::Probability),
            "never" => Some(Reducer::Never),
            "variance" => Some(Reducer::Variance),
            "stddev" => Some(Reducer::Stddev),
            _ => None,
        };
        if let Some(reducer) = reducer {
            let model = self.block(&[], &args[0]);
            return self.emit(Op::Reduce(reducer, model, site));
        }
        match (handler.name(), first) {
            ("by_scenario", Some(axis)) => {
                let axis = self.axis(axis);
                let model = self.block(&[], &args[1]);
                self.emit(Op::Stratify(axis, model, site));
            }
            ("assume_prior", Some(axis)) => {
                let axis = self.axis(axis);
                self.expr(&args[1]);
                let model = self.block(&[], &args[2]);
                self.emit(Op::Prior(axis, model, site));
            }
            ("natural", Some(policy)) => {
                let model = self.block(&[], &args[1]);
                let policy = self.policies[&policy];
                self.emit(Op::Natural(policy, model));
            }
            ("oracle", _) => {
                let model = self.block(&[], &args[0]);
                self.emit(Op::Oracle(model, site));
            }
            ("under", _) => {
                let theory = match &args[0].kind {
                    ExprKind::Builtin(b) if b.name() == "EDT" => Theory::Edt,
                    ExprKind::Builtin(b) if b.name() == "FDT" => Theory::Fdt,
                    _ => Theory::Cdt,
                };
                self.under(theory, &args[1..], site, expr.span);
            }
            ("compare_actions", _) => self.under(Theory::Cdt, args, site, expr.span),
            ("by_policy", _) => {
                if let Some(id) = self.comparison(Theory::Cdt, &args[0], &args[1], site, expr.span)
                {
                    self.emit(Op::ByPolicy(id));
                }
            }
            _ => self.bug(self.home, expr.span, "an unknown handler"),
        }
    }

    /// `args` are the rule, policy and model.
    fn under(&mut self, theory: Theory, args: &[Expr], site: SiteId, span: Span) {
        let rank = match &args[0].kind {
            ExprKind::Call { callee, args: level } => match &callee.kind {
                ExprKind::Builtin(b) if b.name() == "EAdmissible" => {
                    let set = level.first().and_then(|a| self.named(a));
                    let Some(set) = set.and_then(|s| self.credals.get(&s).copied()) else {
                        return self.bug(self.home, args[0].span, "an unknown credal set");
                    };
                    Rank::EAdmissible(Some(set))
                }
                _ => {
                    self.all(level);
                    Rank::CVaR
                }
            },
            ExprKind::Builtin(b) => match b.name() {
                "Maximin" => Rank::Maximin,
                "MinimaxRegret" => Rank::MinimaxRegret,
                "EAdmissible" => Rank::EAdmissible(None),
                _ => Rank::ExpectedUtility,
            },
            _ => return self.bug(self.home, args[0].span, "an unknown rule"),
        };
        if let Some(id) = self.comparison(theory, &args[1], &args[2], site, span) {
            self.emit(Op::Compare(id));
            self.emit(Op::Rank(rank));
        }
    }

    /// Leaves a grid on the stack, if there is one.
    fn comparison(
        &mut self,
        theory: Theory,
        search: &Expr,
        model: &Expr,
        site: SiteId,
        span: Span,
    ) -> Option<ComparisonId> {
        let (policy, found) = match &search.kind {
            ExprKind::Call { args: grid, .. } => {
                self.expr(&grid[1]);
                let param = match self.table.ty(&grid[1]).clone() {
                    Ty::List(item) => self.ty(&item),
                    _ => self.ty(&Ty::Error),
                };
                let code = self.named(&grid[2]).and_then(|c| self.codes.get(&c).copied());
                let Some(candidate) = code else {
                    self.bug(self.home, search.span, "a grid has no candidate");
                    return None;
                };
                (self.named(&grid[0]), Search::Grid { candidate, param })
            }
            _ => (self.named(search), Search::Tables),
        };
        let Some(policy) = policy.and_then(|p| self.policies.get(&p).copied()) else {
            self.bug(self.home, span, "a comparison has no policy");
            return None;
        };
        let outcome = self.table.ty(model).clone();
        let model = self.block(&[], model);
        let (acts, shadows) = crate::verify::policy_sites(&self.module, model, policy);
        let outcome = self.ty(&outcome);
        let comparison =
            Comparison { site, theory, policy, search: found, model, outcome, acts, shadows };
        let id = ComparisonId(self.module.comparisons.len() as u32);
        self.module.comparisons.push(comparison);
        Some(id)
    }

    // ---- checks -------------------------------------------------------

    fn assertion(&mut self, expr: &Expr) {
        if let ExprKind::Block { lets, result } = &expr.kind {
            self.lets(lets);
            return self.assertion(result);
        }
        let operator = match &expr.kind {
            ExprKind::Call { callee, args } => match &callee.kind {
                ExprKind::Builtin(b) => Some((b.name(), args)),
                _ => None,
            },
            _ => None,
        };
        match operator {
            Some(("assert_eq", args)) => {
                self.expr(&args[0]);
                match self.table.constant(&args[1]) {
                    Some(known) => {
                        let expected = self.value(known);
                        let expected = self.intern(expected);
                        self.emit(Op::AssertEq(expected));
                    }
                    None => self.bug(self.home, args[1].span, "an expected value is not constant"),
                }
            }
            Some(("when", args)) => {
                self.expr(&args[0]);
                let unless = self.jump(Op::JumpUnless);
                self.assertion(&args[1]);
                let end = self.jump(Op::Jump);
                self.aim(unless);
                self.emit(Op::Vacuous);
                self.aim(end);
            }
            Some(("within", args)) => {
                self.expr(&args[0]);
                let operand = |l: &mut Self, arg: &Expr| match l.table.constant(arg) {
                    Some(known) => {
                        let value = l.value(known);
                        Some(l.intern(value))
                    }
                    None => {
                        l.expr(arg);
                        None
                    }
                };
                let target = operand(self, &args[1]);
                let tolerance = operand(self, &args[2]);
                self.emit(Op::AssertWithin { target, tolerance });
            }
            _ => {
                self.expr(expr);
                self.emit(Op::Assert);
            }
        }
    }
}
