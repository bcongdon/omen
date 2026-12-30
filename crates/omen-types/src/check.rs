//! Runs every pass in order and judges `reject` blocks.

use crate::constant::Const;
use crate::credal::CredalSet;
use crate::env::{Env, Info, Sig};
use crate::fixed::Fixed;
use crate::flow::{Flow, Tables, guard_bounds};
use crate::graph::Graph;
use crate::infer::{Body, Table};
use crate::linear::Linear;
use crate::repair::{Bodies, Gap, Needs, suggest};
use crate::rows::{Row, Rows};
use crate::sources::{Introductions, Ledger, Owner, Source, magnitudes, uncertain};
use crate::ty::Ty;
use omen_diag::{Code, Diagnostic, Phase, SourceMap, Span, sort_diagnostics};
use omen_hir::Standing;
use omen_hir::hir::{
    Definition, Expr, ExprKind, LocalId, ModuleId, Param, Program, Root, RootKind, Scope, SiteId,
    SymbolId, Usage,
};
use std::collections::{BTreeMap, BTreeSet};

pub struct Checked {
    /// Present only when there are no errors.
    pub typed: Option<Typed>,
    pub diagnostics: Vec<Diagnostic>,
    pub sources: SourceMap,
}

/// A program that passed every static rule, with what was learned about it.
pub struct Typed {
    pub program: Program,
    /// Types and constants of each body.
    pub tables: BTreeMap<Owner, Table>,
    /// Inferred effects by symbol.
    pub rows: Vec<Row>,
    /// Inferred effects by root.
    pub root_rows: Vec<Row>,
    /// Ledger entries each symbol introduces.
    pub introductions: Vec<BTreeSet<u32>>,
    pub ledger: Vec<Source>,
    /// Ledger entry created by each declaration.
    pub declared: BTreeMap<SymbolId, u32>,
    /// Ledger entry created by each inline marker or fit.
    pub marked: BTreeMap<(Owner, omen_hir::hir::SiteId), u32>,
    /// Constants that name one hidden draw per world.
    pub uncertain: BTreeSet<SymbolId>,
    /// Named sets of scenario weights.
    pub credals: BTreeMap<SymbolId, CredalSet>,
    /// Types of constants, data and results by symbol.
    pub types: BTreeMap<SymbolId, Ty>,
    /// Resolved fields of structs and payloads of constructors, whose names are empty.
    pub fields: BTreeMap<SymbolId, Vec<(String, Ty)>>,
    /// Structs and enums that hold resources.
    pub usages: BTreeMap<SymbolId, Usage>,
    /// Dependency graph of each root. Reject blocks have none.
    pub graphs: Vec<Option<Graph>>,
}

impl Typed {
    /// How often a value of this type may be used.
    pub fn usage(&self, ty: &Ty) -> Usage {
        let found = std::cell::Cell::new(Usage::Unrestricted);
        ty.has(&|t| {
            if let Ty::Nominal(id) = t {
                let own = self.usages.get(id).copied().unwrap_or(Usage::Unrestricted);
                found.set(crate::env::wider(found.get(), own));
            }
            false
        });
        found.get()
    }
}

/// Runs the full static checker over a resolved program.
pub fn check(entry: &str, files: &BTreeMap<String, String>) -> Checked {
    let (mut checked, gaps, graded) = examine(omen_hir::check(entry, files));
    if graded {
        suggest(entry, files, &mut checked, &gaps);
    }
    checked
}

/// Checks without suggesting names. Also returns the places where a name could
/// help, and whether timing was checked, which needs well-typed bodies.
pub(crate) fn examine(front: omen_hir::Checked) -> (Checked, Vec<Gap>, bool) {
    let omen_hir::Checked { program, mut diagnostics, sources } = front;
    let Some(program) = program else {
        return (Checked { typed: None, diagnostics, sources }, Vec::new(), false);
    };
    let Ran { parts, diagnostics: mut found, gaps, graded } = run(&program, &sources);
    diagnostics.append(&mut found);
    let mut seen: Vec<Diagnostic> = Vec::new();
    for d in diagnostics {
        if !seen.iter().any(|o| o.repeats(&d)) {
            seen.push(d);
        }
    }
    sort_diagnostics(&mut seen);
    let failed = seen.iter().any(Diagnostic::is_error);
    let typed = parts.filter(|_| !failed).map(|parts| parts(program));
    (Checked { typed, diagnostics: seen, sources }, gaps, graded)
}

fn failed(diagnostics: &[Diagnostic]) -> bool {
    diagnostics.iter().any(Diagnostic::is_error)
}

type Assemble = Box<dyn FnOnce(Program) -> Typed>;

struct Driver<'a> {
    env: Env<'a>,
    tables: BTreeMap<Owner, Table>,
    diagnostics: Vec<Diagnostic>,
}

struct Ran {
    parts: Option<Assemble>,
    diagnostics: Vec<Diagnostic>,
    gaps: Vec<Gap>,
    graded: bool,
}

fn run(program: &Program, sources: &SourceMap) -> Ran {
    let count = program.symbols.len();
    let env =
        Env { hir: program, sources, sigs: vec![Sig::Unknown; count], scaled: BTreeMap::new() };
    let mut driver = Driver { env, tables: BTreeMap::new(), diagnostics: Vec::new() };
    for id in &program.order {
        driver.declaration(*id);
    }
    let (mut now_lo, mut now_hi) = (None, None);
    for (index, require) in program.requires.iter().enumerate() {
        driver.body(Owner::Require(index as u32), require.module, &require.scope, |body| {
            body.check(&require.value, &Ty::Bool);
        });
        let table = &driver.tables[&Owner::Require(index as u32)];
        let bounds = guard_bounds(&require.value, table, &mut now_lo, &mut now_hi);
        if let (Err(span), false) = (bounds, failed(&driver.diagnostics)) {
            let d = driver
                .env
                .error(
                    require.module,
                    Code::EType,
                    span,
                    "`require` compares `now` with fixed dates.",
                    "not a date bound",
                )
                .help("Write `require now <= date(\"...\");`, joined with `&&` if needed.");
            driver.diagnostics.push(d);
        }
    }
    for (index, provide) in program.provides.iter().enumerate() {
        driver.provide(index as u32, provide.module, provide.hook, &provide.value, &provide.scope);
    }
    // Reject blocks fail on purpose, so their errors are kept apart.
    let mut inside: Vec<Vec<Diagnostic>> = Vec::new();
    for (index, root) in program.roots.iter().enumerate() {
        let outside = std::mem::take(&mut driver.diagnostics);
        driver.root(index as u32, root);
        inside.push(std::mem::replace(&mut driver.diagnostics, outside));
    }
    let Driver { env, tables, mut diagnostics } = driver;

    for group in &program.groups {
        if group.text.trim().is_empty() {
            let message = "A source group needs a citation or rationale.";
            diagnostics.push(unsourced(&env, group.module, group.text_span, message));
        }
    }
    for symbol in &program.symbols {
        let (rationale, what) = match &symbol.def {
            Definition::Sensor(sensor) => (&sensor.rationale, "a reason to publish hidden state"),
            Definition::Credal(credal) => (&credal.rationale, "a source for its bounds"),
            _ => continue,
        };
        if rationale.trim().is_empty() {
            let message = format!("`{}` needs {what}.", symbol.name);
            diagnostics.push(unsourced(&env, symbol.module, symbol.span, &message));
        }
    }

    // Facts about whole bodies, now that every signature is known.
    let mut ledger = Ledger::default();
    ledger.declarations(&env);
    let mut introductions = Introductions::new(count);
    let mut rows = Rows::new(&env);
    let mut needs = Needs::new();
    let mut fixed = Fixed::new(&env);
    for id in &program.order {
        let symbol = program.symbol(*id);
        let body = body_of(&symbol.def);
        if let Some(body) = body {
            ledger.body(Owner::Symbol(*id), symbol.module, &symbol.scope, body);
        }
        introductions.define(*id, body, &ledger);
        if let Definition::Fn(f) = &symbol.def
            && let Some(allowed) = &f.introduces
        {
            diagnostics.extend(introductions.check(&env, &ledger, *id, allowed, f.ret.span));
        }
        let grouped = matches!(symbol.def, Definition::Const { group: Some(_), .. });
        if let (Some(body), false) = (body, grouped) {
            diagnostics.extend(magnitudes(
                &env,
                symbol.module,
                body,
                &tables[&Owner::Symbol(*id)].scales,
            ));
        }
        rows.define(*id);
        fixed.define(*id, &rows.rows);
        if let Some(body) = body {
            let held = linear_body(&env, &tables[&Owner::Symbol(*id)], *id, body, &mut diagnostics);
            owed(&mut needs, Owner::Symbol(*id), held);
        }
    }
    for provide in &program.provides {
        rows.pure(provide.module, &provide.value, "A fixture");
    }
    let mut root_rows = Vec::new();
    for (index, root) in program.roots.iter().enumerate() {
        let owner = Owner::Root(index as u32);
        ledger.body(owner, root.module, &root.scope, &root.value);
        let inside = &mut inside[index];
        if matches!(root.kind, RootKind::Reject { satisfied: true, .. }) {
            root_rows.push(Row::new());
            continue;
        }
        inside.extend(magnitudes(&env, root.module, &root.value, &tables[&owner].scales));
        if failed(inside) {
            root_rows.push(Row::new());
            continue;
        }
        let outside = std::mem::take(&mut rows.diagnostics);
        let row = rows.infer(root.module, &root.value);
        match root.kind {
            RootKind::Reject { .. } => {}
            _ => rows.close_root(
                root.module,
                &root.value,
                &row,
                matches!(root.kind, RootKind::Report { .. }),
            ),
        }
        inside.append(&mut std::mem::replace(&mut rows.diagnostics, outside));
        root_rows.push(row);
        let outside = std::mem::take(&mut fixed.diagnostics);
        fixed.root(root.module, &root.value, &rows.rows);
        inside.append(&mut std::mem::replace(&mut fixed.diagnostics, outside));
        let mut linear = Linear::new(&env, &tables[&owner], &root.scope, root.module);
        linear.body(&[], &root.value);
        let what = match root.kind {
            RootKind::Report { .. } => "A report",
            _ => "A check",
        };
        linear.unrestricted(tables[&owner].ty(&root.value), root.value.span, what);
        inside.append(&mut linear.diagnostics);
        owed(&mut needs, owner, linear.held);
    }
    diagnostics.append(&mut rows.diagnostics);
    diagnostics.append(&mut fixed.diagnostics);

    // Grading needs well-typed definitions.
    let mut graphs: Vec<Option<Graph>> = Vec::new();
    let graded = !failed(&diagnostics);
    let bodies = Bodies { env: &env, tables: &tables, rows: &rows };
    if graded {
        let cx = Tables { env: &env, ledger: &ledger, tables: &tables, now_lo, now_hi };
        let mut alone = Vec::new();
        for id in &program.order {
            isolated(&cx, *id, &mut alone, &mut needs);
        }
        let (errors, warnings): (Vec<_>, Vec<_>) =
            alone.into_iter().partition(Diagnostic::is_error);
        for (index, root) in program.roots.iter().enumerate() {
            let inside = &mut inside[index];
            let done = matches!(root.kind, RootKind::Reject { satisfied: true, .. });
            if done || failed(inside) {
                graphs.push(None);
                continue;
            }
            let exact = matches!(root.kind, RootKind::Check(omen_hir::hir::CheckMode::Exact));
            let owner = Owner::Root(index as u32);
            let mut flow = Flow::new(&cx, owner, root.module, &root.scope, exact);
            flow.root(&root.value, &root.id);
            inside.append(&mut flow.diagnostics);
            merge(&mut needs, flow.needs);
            let kept = !matches!(root.kind, RootKind::Reject { .. });
            graphs.push(kept.then_some(flow.graph));
        }
        diagnostics.extend(errors);
        bodies.report(&needs, graded, &mut diagnostics, &mut inside);
        let sound = !failed(&diagnostics);
        for (root, inside) in program.roots.iter().zip(inside) {
            match root.kind {
                // A broken definition would make every verdict meaningless.
                RootKind::Reject { .. } if !sound => {}
                RootKind::Reject { code, satisfied: false } => {
                    diagnostics.extend(judge(&env, root, code, inside));
                }
                RootKind::Reject { .. } => {}
                _ => diagnostics.extend(inside),
            }
        }
        diagnostics.extend(warnings);
    } else {
        bodies.report(&needs, graded, &mut diagnostics, &mut inside);
        for (root, inside) in program.roots.iter().zip(inside) {
            if !matches!(root.kind, RootKind::Reject { .. }) {
                diagnostics.extend(inside);
            }
        }
    }

    let credals = program.order.iter().filter_map(|id| match env.sig(*id) {
        Sig::Credal(set) => Some((*id, set.clone())),
        _ => None,
    });
    let credals = credals.collect();
    let uncertain_symbols: BTreeSet<SymbolId> =
        program.order.iter().copied().filter(|id| uncertain(&env, *id)).collect();
    let types = program.order.iter().filter_map(|id| Some((*id, result_type(env.sig(*id))?)));
    let types = types.collect();
    let mut fields = BTreeMap::new();
    let mut usages = BTreeMap::new();
    for id in &program.order {
        match env.sig(*id) {
            Sig::Struct { usage, fields: known } => {
                fields.insert(*id, known.clone());
                usages.insert(*id, *usage);
            }
            Sig::Enum { usage } => {
                usages.insert(*id, *usage);
            }
            Sig::Variant { args, .. } => {
                fields.insert(*id, args.iter().map(|t| (String::new(), t.clone())).collect());
            }
            _ => {}
        }
    }
    let gaps = bodies.gaps(&diagnostics);
    let rows = rows.rows;
    let introductions = introductions.0.into_iter().map(|set| set.into_keys().collect()).collect();
    let assemble: Assemble = Box::new(move |program| Typed {
        program,
        tables,
        rows,
        root_rows,
        introductions,
        ledger: ledger.sources,
        declared: ledger.symbols,
        marked: ledger.sites,
        uncertain: uncertain_symbols,
        credals,
        types,
        fields,
        usages,
        graphs,
    });
    Ran { parts: Some(assemble), diagnostics, gaps, graded }
}

fn merge(needs: &mut Needs, more: Needs) {
    for (key, need) in more {
        needs.entry(key).or_default().merge(need);
    }
}

fn owed(needs: &mut Needs, owner: Owner, held: BTreeMap<SiteId, Vec<String>>) {
    for (site, held) in held {
        needs.entry((owner, site)).or_default().held = held;
    }
}

fn unsourced(env: &Env<'_>, module: ModuleId, span: Span, message: &str) -> Diagnostic {
    env.error(module, Code::EProvenance, span, message, "blank source")
        .help("Say where it comes from, in words a reader can check.")
}

fn result_type(sig: &Sig) -> Option<Ty> {
    Some(match sig {
        Sig::Data(ty) => ty.clone(),
        Sig::Const { info, .. } => info.ty.clone(),
        Sig::Fn { ret, .. } | Sig::Cell { ret, .. } => ret.clone(),
        _ => return None,
    })
}

pub(crate) fn body_of(def: &Definition) -> Option<&Expr> {
    match def {
        Definition::Const { value, .. } => Some(value),
        Definition::Fn(f) => Some(&f.body),
        Definition::Policy(p) => Some(&p.body),
        Definition::Sensor(s) => Some(&s.body),
        _ => None,
    }
}

fn params_of(def: &Definition) -> &[Param] {
    match def {
        Definition::Fn(f) => &f.params,
        Definition::Policy(p) => std::slice::from_ref(&p.param),
        Definition::Sensor(s) => std::slice::from_ref(&s.param),
        _ => &[],
    }
}

fn linear_body(
    env: &Env<'_>,
    table: &Table,
    id: SymbolId,
    body: &Expr,
    diagnostics: &mut Vec<Diagnostic>,
) -> BTreeMap<SiteId, Vec<String>> {
    let symbol = env.hir.symbol(id);
    let mut linear = Linear::new(env, table, &symbol.scope, symbol.module);
    let params: Vec<LocalId> = params_of(&symbol.def).iter().map(|p| p.local).collect();
    linear.body(&params, body);
    // Replayable parts of a program hold no resources.
    let place = match symbol.def {
        Definition::Const { .. } => Some("A constant"),
        Definition::Policy(_) => Some("A policy"),
        Definition::Sensor(_) => Some("A sensor"),
        _ => None,
    };
    if let Some(place) = place {
        linear.unrestricted(table.ty(body), body.span, place);
        for param in params_of(&symbol.def) {
            linear.unrestricted(table.local(param.local), param.ty.span, place);
        }
    }
    diagnostics.append(&mut linear.diagnostics);
    linear.held
}

fn isolated(cx: &Tables<'_, '_>, id: SymbolId, out: &mut Vec<Diagnostic>, needs: &mut Needs) {
    let symbol = cx.env.hir.symbol(id);
    let Some(body) = body_of(&symbol.def) else { return };
    let ret = match &symbol.def {
        Definition::Fn(f) => Some(&f.ret),
        Definition::Policy(p) => Some(&p.ret),
        Definition::Const { ty, .. } => ty.as_ref(),
        _ => None,
    };
    let owner = Owner::Symbol(id);
    let mut flow = Flow::new(cx, owner, symbol.module, &symbol.scope, false);
    flow.isolated(params_of(&symbol.def), body, ret);
    out.append(&mut flow.diagnostics);
    merge(needs, flow.needs);
}

/// Compares the errors inside a reject block with the one it expects.
fn judge(env: &Env<'_>, root: &Root, code: Code, inside: Vec<Diagnostic>) -> Vec<Diagnostic> {
    let mut errors: Vec<Diagnostic> = Vec::new();
    for d in inside.into_iter().filter(Diagnostic::is_error) {
        if !errors.iter().any(|o| o.code == d.code && o.primary == d.primary) {
            errors.push(d);
        }
    }
    let hits = errors.iter().filter(|d| d.code == code).count();
    if errors.len() == 1 && hits == 1 {
        return Vec::new();
    }
    let (message, label) = if errors.is_empty() {
        (format!("This block was expected to fail with {code}, but it is valid."), "no error")
    } else if hits == 0 {
        (format!("This block fails, but not with {code}."), "different error")
    } else {
        (
            format!(
                "This block fails with {} errors. Exactly one {code} was expected.",
                errors.len()
            ),
            "too many errors",
        )
    };
    let d = Diagnostic::in_phase(Code::ECheck, Phase::Types, message)
        .at(env.source(root.module), root.span, label)
        .context("expected", code.as_str())
        .context("errors", errors.len().to_string());
    let mut out = vec![d];
    out.append(&mut errors);
    out
}

impl Driver<'_> {
    fn declaration(&mut self, id: SymbolId) {
        let symbol = self.env.hir.symbol(id);
        let (module, scope) = (symbol.module, &symbol.scope);
        let owner = Owner::Symbol(id);
        let mark = self.diagnostics.len();
        let sig = match &symbol.def {
            Definition::Pending(_) => Sig::Unknown,
            Definition::Data { ty } => {
                let found = self.env.resolve(module, ty, false, &mut self.diagnostics);
                self.storable(module, &found, ty.span);
                Sig::Data(found)
            }
            Definition::Const { ty, value, group } => {
                self.body(owner, module, scope, |body| {
                    let info = match ty {
                        Some(ty) => {
                            let want = body.written(ty);
                            // An uncertain constant is declared by what it draws.
                            if range_law(value) {
                                body.uncertain(value, Some(&want))
                            } else {
                                Info { ty: want.clone(), ..body.check(value, &want) }
                            }
                        }
                        None if range_law(value) => body.uncertain(value, None),
                        None => {
                            let info = body.infer(value, None);
                            body.solved(info, value.span)
                        }
                    };
                    if group.is_some() {
                        body.grouped(value);
                    }
                    Sig::Const { info: Box::new(info), uncertain: range_law(value) }
                })
            }
            Definition::Alias { params, ty, predicate } => {
                let mut quiet = Vec::new();
                let out = if params.is_empty() { &mut self.diagnostics } else { &mut quiet };
                let base = self.env.resolve(module, ty, false, out);
                if let Some(predicate) = predicate {
                    self.body(owner, module, scope, |body| {
                        body.set_local(predicate.this, &base);
                        body.check(&predicate.value, &Ty::Bool);
                    });
                }
                Sig::Alias(self.tables.get(&owner).map(|t| t.scales.clone()).unwrap_or_default())
            }
            Definition::Unit { value } => self.env.unit(id, value, &mut self.diagnostics),
            Definition::Struct { usage, fields } => {
                let mut widest = *usage;
                let mut found = Vec::new();
                for field in fields {
                    let ty = self.env.resolve(module, &field.ty, false, &mut self.diagnostics);
                    widest = crate::env::wider(widest, self.env.usage(&ty));
                    if found.iter().any(|(n, _)| *n == field.name) {
                        let d = self
                            .env
                            .error(
                                module,
                                Code::EType,
                                field.span,
                                format!("`{}` has two fields named `{}`.", symbol.name, field.name),
                                "declared again",
                            )
                            .context("name", field.name.clone());
                        self.diagnostics.push(d);
                    }
                    found.push((field.name.clone(), ty));
                }
                Sig::Struct { usage: widest, fields: found }
            }
            Definition::Variant { parent, args, .. } => {
                let args = args
                    .iter()
                    .map(|ty| self.env.resolve(module, ty, false, &mut self.diagnostics))
                    .collect();
                Sig::Variant { parent: *parent, args }
            }
            Definition::Enum { variants } => {
                let mut usage = Usage::Unrestricted;
                for variant in variants {
                    for ty in self.env.payload(*variant) {
                        usage = crate::env::wider(usage, self.env.usage(&ty));
                    }
                }
                Sig::Enum { usage }
            }
            Definition::Fn(f) => self.body(owner, module, scope, |body| {
                let params = body.params(&f.params);
                let ret = body.written(&f.ret);
                body.check(&f.body, &ret);
                Sig::Fn { params, ret }
            }),
            Definition::Policy(p) => self.body(owner, module, scope, |body| {
                let param = body.params(std::slice::from_ref(&p.param)).remove(0);
                let ret = body.written(&p.ret);
                body.check(&p.body, &ret);
                Sig::Cell { param, ret }
            }),
            Definition::Credal(c) => {
                let found =
                    crate::credal::check(&self.env, module, symbol.span, c, &mut self.diagnostics);
                found.map_or(Sig::Unknown, Sig::Credal)
            }
            Definition::Sensor(s) => self.body(owner, module, scope, |body| {
                let param = body.params(std::slice::from_ref(&s.param)).remove(0);
                let ret = body.written(&s.ret);
                body.check(&s.body, &Ty::dist(ret.clone()));
                Sig::Cell { param, ret }
            }),
        };
        // A signature with errors would only cause echoes.
        let known = match &sig {
            Sig::Const { .. } => !failed(&self.diagnostics[mark..]),
            _ => true,
        };
        self.env.sigs[id.0 as usize] = if known { sig } else { Sig::Unknown };
    }

    /// Checks one body and keeps its tables.
    fn body<X>(
        &mut self,
        owner: Owner,
        module: ModuleId,
        scope: &Scope,
        inner: impl FnOnce(&mut Body<'_, '_>) -> X,
    ) -> X {
        let mut body = Body::new(&self.env, module, scope);
        let result = inner(&mut body);
        let (table, mut found) = body.finish();
        self.diagnostics.append(&mut found);
        self.tables.insert(owner, table);
        result
    }

    fn root(&mut self, index: u32, root: &Root) {
        self.body(Owner::Root(index), root.module, &root.scope, |body| match root.kind {
            RootKind::Reject { satisfied: true, .. } => {}
            RootKind::Check(mode) => body.assertion(&root.value, mode),
            RootKind::Report { .. } => {
                let info = body.infer(&root.value, None);
                body.solved(info, root.value.span);
            }
            RootKind::Reject { .. } => body.fragment(&root.value),
        });
    }

    /// Hooks hold plain first-order values that a host can validate.
    fn storable(&mut self, module: ModuleId, ty: &Ty, span: Span) {
        let bare = match ty {
            Ty::Series(item) => item,
            other => other,
        };
        let odd = bare.has(&|t| {
            matches!(t, Ty::Dist(_) | Ty::Event | Ty::Series(_) | Ty::Record(_) | Ty::Peek(_))
                || matches!(
                    t,
                    Ty::Strata(..)
                        | Ty::Study(_)
                        | Ty::ByPolicy(..)
                        | Ty::Table(..)
                        | Ty::Assertion
                )
        });
        if odd || self.env.usage(ty) != Usage::Unrestricted {
            let shown = self.env.show(ty);
            let d = self
                .env
                .error(
                    module,
                    Code::EType,
                    span,
                    format!("A data hook cannot hold `{shown}`."),
                    "not plain data",
                )
                .help("Store records, lists, numbers, dates and enums, then build laws or resources from them.");
            self.diagnostics.push(d);
        }
    }

    fn provide(
        &mut self,
        index: u32,
        module: ModuleId,
        hook: SymbolId,
        value: &Expr,
        scope: &Scope,
    ) {
        let Sig::Data(ty) = self.env.sig(hook).clone() else { return };
        let want = match &ty {
            Ty::Series(item) => Ty::list(Ty::Tuple(vec![
                Ty::Str,
                Ty::Date,
                Ty::Date,
                Ty::Int,
                Ty::option((**item).clone()),
            ])),
            other => other.clone(),
        };
        let mark = self.diagnostics.len();
        self.body(Owner::Provide(index), module, scope, |body| {
            body.check(value, &want);
        });
        if failed(&self.diagnostics[mark..]) {
            return;
        }
        let name = &self.env.hir.symbol(hook).id;
        let mut refuse = |message: String, label: &str, help: &str| {
            let d = self
                .env
                .error(module, Code::EData, value.span, message, label)
                .context("hook", name.clone())
                .help(help);
            self.diagnostics.push(d);
        };
        let Some(known) = self.tables[&Owner::Provide(index)].constant(value) else {
            refuse(
                format!("The fixture for `{name}` must be a constant."),
                "not a constant",
                "Write the values in place.",
            );
            return;
        };
        if let (Ty::Series(_), Const::List(records)) = (&ty, known)
            && let Some(problem) = series_problem(records)
        {
            refuse(
                format!("The series fixture for `{name}` is invalid: {problem}."),
                "invalid history",
                "Each version is `(id, event, available, revision, Some(value))`, with `None` for a deletion.",
            );
        }
    }
}

/// `guess(uniform(lo, hi), "why")` names one hidden draw, not a point.
fn range_law(value: &Expr) -> bool {
    let Some((Standing::Guess, args)) = crate::sources::marker(value) else { return false };
    matches!(&args[0].kind, ExprKind::Call { callee, .. }
        if matches!(&callee.kind, ExprKind::Builtin(b) if matches!(b.name(), "uniform" | "lognormal90")))
}

/// First violated rule of a version history.
fn series_problem(records: &[Const]) -> Option<String> {
    let mut seen: BTreeMap<String, Vec<(i64, i64, i64)>> = BTreeMap::new();
    for record in records {
        let Const::Tuple(fields) = record else { continue };
        let [Const::Str(id), Const::Date(event), Const::Date(available), revision, _] =
            fields.as_slice()
        else {
            continue;
        };
        let revision = revision.number().and_then(|n| n.to_i64()).unwrap_or_default();
        if event > available {
            return Some(format!("`{id}` is available before it happens"));
        }
        if revision < 0 {
            return Some(format!("`{id}` has a negative revision"));
        }
        seen.entry(id.clone()).or_default().push((*available, revision, *event));
    }
    for (id, mut versions) in seen {
        versions.sort_by_key(|v| v.1);
        for pair in versions.windows(2) {
            if pair[0].1 == pair[1].1 {
                return Some(format!("`{id}` has two versions with revision {}", pair[0].1));
            }
            if pair[0].0 > pair[1].0 {
                return Some(format!("a later revision of `{id}` was available earlier"));
            }
        }
    }
    None
}
