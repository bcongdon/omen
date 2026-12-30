//! The front-end pass: load, bind, lower, and validate roots.

use crate::graph;
use crate::hir::*;
use crate::loader::{Loaded, load, validate_entry};
use crate::lower::{Lower, Use};
use crate::scope::{Context, Want};
use omen_diag::{Code, Diagnostic, Phase, SourceMap, Span, closest, sort_diagnostics};
use omen_syntax::ast::{Ident, Item, ItemKind};
use std::collections::BTreeMap;

pub struct Checked {
    /// Present only when there are no errors.
    pub program: Option<Program>,
    pub diagnostics: Vec<Diagnostic>,
    pub sources: SourceMap,
}

/// Runs syntax and name resolution over an immutable file map.
pub fn check(entry: &str, files: &BTreeMap<String, String>) -> Checked {
    let request = validate_entry(entry).err().map(|d| *d).or_else(|| {
        (!files.contains_key(entry)).then(|| {
            Diagnostic::new(Code::ERequest, format!("The entry file `{entry}` was not supplied."))
                .context("entry", entry)
        })
    });
    if let Some(diagnostic) = request {
        return Checked { program: None, diagnostics: vec![diagnostic], sources: SourceMap::new() };
    }
    let Loaded { modules, sources, mut diagnostics } = load(entry, files);
    let (cx, items) = Context::declare(&modules, &sources);
    let mut pass = Pass {
        cx,
        uses: Vec::new(),
        groups: Vec::new(),
        requires: Vec::new(),
        provides: Vec::new(),
        roots: Vec::new(),
    };
    pass.uses.resize_with(pass.cx.symbols.len(), Vec::new);
    for (index, module) in modules.iter().enumerate() {
        pass.declarations(index, &module.tree.items, &items[index]);
    }
    for (index, module) in modules.iter().enumerate() {
        pass.roots(index, &module.tree.items);
    }
    pass.duplicate_provides();
    let order = pass.definition_cycles();
    diagnostics.append(&mut pass.cx.diagnostics);
    sort_diagnostics(&mut diagnostics);
    let entry = ModuleId(modules.len() as u32 - 1);
    let program = (!diagnostics.iter().any(Diagnostic::is_error)).then(|| Program {
        entry,
        modules: modules
            .iter()
            .map(|m| Module { path: m.path.clone(), name: m.name.clone() })
            .collect(),
        symbols: std::mem::take(&mut pass.cx.symbols),
        order,
        groups: pass.groups,
        requires: pass.requires,
        provides: pass.provides,
        roots: pass.roots,
    });
    Checked { program, diagnostics, sources }
}

struct Pass<'a> {
    cx: Context<'a>,
    /// References made by each symbol, indexed by `SymbolId`.
    uses: Vec<Vec<Use>>,
    groups: Vec<Group>,
    requires: Vec<Require>,
    provides: Vec<Provide>,
    roots: Vec<Root>,
}

impl Pass<'_> {
    fn declarations(&mut self, module: usize, items: &[Item], symbols: &[Vec<SymbolId>]) {
        for (item, ids) in items.iter().zip(symbols) {
            if let ItemKind::Group { standing, text, lets } = &item.kind {
                let group = self.groups.len() as u32;
                self.groups.push(Group {
                    kind: *standing,
                    text: text.value.clone(),
                    module: ModuleId(module as u32),
                    text_span: text.span,
                });
                for (item, id) in lets.iter().zip(ids) {
                    let owner = self.cx.symbols[id.0 as usize].id.clone();
                    let mut lower = Lower::new(&mut self.cx, module, owner);
                    let def = lower.constant(&item.ty, &item.value, Some(group));
                    let finished = lower.finish();
                    self.define(*id, def, finished);
                }
                continue;
            }
            let [id] = ids[..] else { continue };
            let index = id.0 as usize;
            let owner = self.cx.symbols[index].id.clone();
            let variants = match &self.cx.symbols[index].def {
                Definition::Enum { variants } => variants.clone(),
                _ => Vec::new(),
            };
            let mut lower = Lower::new(&mut self.cx, module, owner);
            let mut payloads = Vec::new();
            let def = match &item.kind {
                ItemKind::Data { ty, .. } => lower.data(ty),
                ItemKind::Let { ty, value, .. } => lower.constant(ty, value, None),
                ItemKind::Type { name, params, ty, predicate } => {
                    lower.alias(params, ty, predicate, name)
                }
                ItemKind::Unit { value, .. } => lower.unit(value),
                ItemKind::Struct { usage, fields, .. } => lower.structure(*usage, fields),
                ItemKind::Enum { variants: declared, .. } => {
                    payloads = declared.iter().map(|v| lower.variant_args(v)).collect();
                    Definition::Enum { variants: variants.clone() }
                }
                ItemKind::Fn(decl) => lower.function(decl),
                ItemKind::Policy { param, ret, body, .. } => lower.policy(param, ret, body),
                ItemKind::Sensor { param, ret, rationale, body, .. } => {
                    lower.sensor(param, ret, rationale, body)
                }
                ItemKind::Credal { axes, rationale, bounds, .. } => {
                    lower.credal(axes, rationale, bounds)
                }
                _ => continue,
            };
            let mut finished = lower.finish();
            // Whoever needs an enum needs its constructors first.
            finished.1.extend(variants.iter().map(|v| (*v, item.span)));
            for (order, (variant, args)) in variants.into_iter().zip(payloads).enumerate() {
                self.cx.symbols[variant.0 as usize].def =
                    Definition::Variant { parent: id, index: order as u32, args };
            }
            self.define(id, def, finished);
        }
    }

    fn define(&mut self, id: SymbolId, def: Definition, (scope, uses): (Scope, Vec<Use>)) {
        let index = id.0 as usize;
        self.uses[index] = uses;
        self.cx.symbols[index].def = def;
        self.cx.symbols[index].scope = scope;
    }

    /// Lowers provides, reports, checks and rejects. Imported modules are still
    /// resolved, but only the entry contributes roots.
    fn roots(&mut self, module: usize, items: &[Item]) {
        let entry = module + 1 == self.cx.modules.len();
        let name = self.cx.modules[module].name.clone();
        let mut reports: BTreeMap<String, Span> = BTreeMap::new();
        let mut checks: BTreeMap<String, Span> = BTreeMap::new();
        let mut rejects = 0;
        let mut roots = Vec::new();
        for item in items {
            let (id, kind, value, scope) = match &item.kind {
                ItemKind::Provide { hook, value } => {
                    let mut lower =
                        Lower::new(&mut self.cx, module, format!("provide:{name}.{}", hook.text()));
                    let target = lower.find_symbol(hook, Want::Hook);
                    let value = lower.expr("value", value);
                    let (scope, _) = lower.finish();
                    if let Some(hook) = target {
                        let module = ModuleId(module as u32);
                        self.provides.push(Provide { hook, module, value, scope, span: item.span });
                    }
                    continue;
                }
                ItemKind::Require { condition } => {
                    let owner = format!("require:{name}.{}", self.requires.len());
                    let mut lower = Lower::new(&mut self.cx, module, owner);
                    let value = lower.expr("value", condition);
                    let (scope, _) = lower.finish();
                    let module = ModuleId(module as u32);
                    self.requires.push(Require { module, value, scope, span: item.span });
                    continue;
                }
                ItemKind::Report { name: report, value } => {
                    self.unique_root(module, &mut reports, report, "a report in this module");
                    let mut lower =
                        Lower::new(&mut self.cx, module, format!("report:{name}.{}", report.name));
                    let value = lower.expr("value", value);
                    (
                        format!("report:{name}.{}", report.name),
                        RootKind::Report { xray: false },
                        value,
                        lower.finish().0,
                    )
                }
                ItemKind::Check { mode, name: check, body } => {
                    self.unique_root(module, &mut checks, check, "a check in this module");
                    let mut lower =
                        Lower::new(&mut self.cx, module, format!("check:{name}.{}", check.name));
                    let value = lower.root_block(body);
                    (
                        format!("check:{name}.{}", check.name),
                        RootKind::Check(*mode),
                        value,
                        lower.finish().0,
                    )
                }
                ItemKind::Reject { code, body } => {
                    let root_name = format!("reject:{name}.{rejects}");
                    rejects += 1;
                    // The block's own errors are evidence, not problems, until judged.
                    let outside = std::mem::take(&mut self.cx.diagnostics);
                    let mut lower = Lower::new(&mut self.cx, module, root_name.clone());
                    let value = lower.root_block(body);
                    let scope = lower.finish().0;
                    let inside = std::mem::replace(&mut self.cx.diagnostics, outside);
                    let Some(kind) =
                        self.judge(module, code.value.as_str(), code.span, inside, entry)
                    else {
                        continue;
                    };
                    (root_name, kind, value, scope)
                }
                _ => continue,
            };
            roots.push(Root {
                id,
                module: ModuleId(module as u32),
                kind,
                value,
                scope,
                span: item.span,
            });
        }
        for item in items {
            let ItemKind::Xray { report } = &item.kind else { continue };
            let id = format!("report:{name}.{}", report.name);
            if reports.contains_key(&report.name) {
                for root in &mut roots {
                    if root.id == id {
                        root.kind = RootKind::Report { xray: true };
                    }
                }
            } else if !self.cx.modules[module].broken {
                let near = closest(&report.name, reports.keys().map(String::as_str));
                let mut d = self
                    .cx
                    .error(
                        module,
                        report.span,
                        format!("This file has no report named `{}`.", report.name),
                        "not a report",
                    )
                    .context("name", report.name.clone());
                if let Some(near) = near.first() {
                    d = d.context("candidates", *near).help(format!("Did you mean `{near}`?"));
                }
                self.cx
                    .diagnostics
                    .push(d.help("`xray` names a `report` declared in the same file."));
            }
        }
        if entry {
            self.roots = roots;
        }
    }

    fn unique_root(
        &mut self,
        module: usize,
        seen: &mut BTreeMap<String, Span>,
        name: &Ident,
        place: &str,
    ) {
        match seen.get(&name.name) {
            Some(first) => {
                let source = self.cx.source(module);
                let d = self
                    .cx
                    .error(
                        module,
                        name.span,
                        format!("`{}` already names {place}.", name.name),
                        "declared again",
                    )
                    .related(source, *first, "first declared here")
                    .context("name", name.name.clone())
                    .help("Rename one of them.");
                self.cx.diagnostics.push(d);
            }
            None => {
                seen.insert(name.name.clone(), name.span);
            }
        }
    }

    /// Compares a reject block's expectation with the errors found so far.
    fn judge(
        &mut self,
        module: usize,
        expected: &str,
        span: Span,
        mut inside: Vec<Diagnostic>,
        entry: bool,
    ) -> Option<RootKind> {
        let source = self.cx.source(module);
        let failure = |message: String, label: &str| {
            Diagnostic::in_phase(Code::ECheck, Phase::Hir, message)
                .at(source, span, label)
                .context("expected", expected)
        };
        let testable = |code: &Code| {
            // Malformed source has no fragment to test, and check never executes one.
            let phases = code.phases();
            code.severity() == omen_diag::Severity::Error
                && !phases.contains(&Phase::Syntax)
                && phases.iter().any(|p| matches!(p, Phase::Hir | Phase::Types | Phase::Mir))
        };
        let parsed = Code::parse(expected);
        if let Some(code) = parsed.filter(|c| !testable(c)) {
            let d = failure(format!("A reject block cannot expect {code}."), "not a possible target")
                .help("It asserts one error from name resolution, types or lowering. The block never runs.");
            self.cx.diagnostics.push(d);
            self.cx.diagnostics.append(&mut inside);
            return None;
        }
        let Some(code) = parsed else {
            let errors = Code::ALL.iter().map(|c| c.as_str()).filter(|c| c.starts_with("E-"));
            let mut d =
                failure(format!("`{expected}` is not a registered error code."), "unknown code");
            if let Some(near) = closest(expected, errors).first() {
                d = d.context("candidates", *near).help(format!("Did you mean `{near}`?"));
            }
            self.cx.diagnostics.push(d);
            self.cx.diagnostics.append(&mut inside);
            return None;
        };
        if let [only] = inside.as_slice()
            && only.code == code
        {
            return Some(RootKind::Reject { code, satisfied: true });
        }
        if inside.is_empty() {
            // Later phases cannot produce these, so waiting would hide the failure.
            let finished = code.phases().iter().all(|p| *p == Phase::Hir);
            if finished && entry {
                let d = failure(
                    format!("This block was expected to fail with {code}, but it did not."),
                    "no such error",
                );
                self.cx.diagnostics.push(d);
                return None;
            }
            return Some(RootKind::Reject { code, satisfied: false });
        }
        if entry && inside.iter().any(|d| d.code == code) {
            let d = failure(
                format!(
                    "This block fails with {} errors. Exactly one {code} was expected.",
                    inside.len()
                ),
                "too many errors",
            )
            .context("errors", inside.len().to_string());
            self.cx.diagnostics.push(d);
        }
        self.cx.diagnostics.append(&mut inside);
        None
    }

    fn duplicate_provides(&mut self) {
        let mut first: BTreeMap<SymbolId, usize> = BTreeMap::new();
        for (index, provide) in self.provides.iter().enumerate() {
            let Some(earlier) = first.get(&provide.hook) else {
                first.insert(provide.hook, index);
                continue;
            };
            let earlier = &self.provides[*earlier];
            let hook = &self.cx.symbols[provide.hook.0 as usize].id;
            let source = |p: &Provide| self.cx.source(p.module.0 as usize);
            let d = Diagnostic::in_phase(
                Code::EData,
                Phase::Hir,
                format!("`{hook}` already has a fixture."),
            )
            .at(source(provide), provide.span, "second provider")
            .related(source(earlier), earlier.span, "first provider")
            .context("hook", hook.clone())
            .help("Keep one `provide`. To vary the data, pass a host snapshot with `--data`.");
            self.cx.diagnostics.push(d);
        }
    }

    /// Reports cycles and returns every symbol, dependencies first.
    fn definition_cycles(&mut self) -> Vec<SymbolId> {
        let edges: Vec<Vec<usize>> = self
            .uses
            .iter()
            .map(|uses| uses.iter().map(|(id, _)| id.0 as usize).collect())
            .collect();
        let (order, cycles) = graph::visit(0..edges.len(), &edges);
        for cycle in cycles {
            let hop = |from: usize, to: usize| {
                let span = self.uses[from]
                    .iter()
                    .find(|(id, _)| id.0 as usize == to)
                    .map_or(Span::default(), |u| u.1);
                (self.cx.source(self.cx.symbols[from].module.0 as usize), span)
            };
            let symbol = |i: usize| &self.cx.symbols[i];
            let mut names: Vec<&str> = cycle.iter().map(|i| symbol(*i).name.as_str()).collect();
            names.push(names[0]);
            let path = names.join(" -> ");
            let kind = symbol(cycle[0]).def.kind();
            let help = if kind == SymbolKind::Unit {
                "Define units from others, down to one that stands alone, such as `unit Wh;`."
            } else if kind.is_type() {
                "Types cannot contain themselves. Keep a flat list and refer to entries by index or date."
            } else if matches!(kind, SymbolKind::Fn | SymbolKind::Policy) {
                "There is no recursion. Repeat a step a bounded number of times with `fold`."
            } else {
                "Give one of these constants a value that does not depend on the others."
            };
            let (file, span) = hop(cycle[cycle.len() - 1], cycle[0]);
            let mut d = Diagnostic::in_phase(
                Code::ECycle,
                Phase::Hir,
                format!("`{}` depends on itself: {path}.", names[0]),
            )
            .at(file, span, "closes the cycle")
            .context("path", path.clone())
            .help(help);
            for pair in cycle.windows(2) {
                let (file, span) = hop(pair[0], pair[1]);
                d = d.related(
                    file,
                    span,
                    format!("`{}` uses `{}`", symbol(pair[0]).name, symbol(pair[1]).name),
                );
            }
            self.cx.diagnostics.push(d);
        }
        order.into_iter().map(|i| SymbolId(i as u32)).collect()
    }
}
