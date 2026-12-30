//! Typed program to verified portable code and static dependency graphs.
//!
//! [`check`] runs the whole static pipeline. A [`Compiled`] program holds a
//! [`Module`], which is all a virtual machine needs, and one verified graph per
//! root for `omen xray`. This crate performs no I/O.

mod lower;
mod module;
pub mod slice;
pub mod verify;
mod xray;

pub use lower::Location;
pub use module::*;
pub use xray::{Flip, Summary, XEdge, XNode, XRay};

use omen_diag::{Code as DiagCode, Diagnostic, Op as Request, Phase, Response, SourceMap};
use omen_hir::hir;
use omen_types::Typed;
use std::collections::BTreeMap;

/// Written into graphs and results.
pub const ENGINE: &str = concat!("omen ", env!("CARGO_PKG_VERSION"), "+rng1");

/// Ordinary v0 draws and the seekable v1 AR(1) innovation stream.
pub const RNG_BUNDLE_ID: &str = "omen/rng/1";

pub struct Checked {
    /// Present only when there are no errors.
    pub compiled: Option<Compiled>,
    pub diagnostics: Vec<Diagnostic>,
    pub sources: SourceMap,
}

pub struct Compiled {
    pub typed: Typed,
    pub module: Module,
    /// Where each of [`Module::sites`] is written.
    pub locations: Vec<Location>,
    pub digest: String,
}

/// Provenance of one root, for reports about its simulation.
pub struct Trace {
    pub sources: Vec<SourceId>,
    pub nodes: Vec<TraceNode>,
}

pub struct TraceNode {
    /// As in the exported graph.
    pub id: String,
    pub believe: bool,
    /// As in [`Module::sites`], or the ID of an uncertain constant.
    pub site: String,
    pub sources: Vec<SourceId>,
}

/// Runs every static phase over an immutable file map.
pub fn check(entry: &str, files: &BTreeMap<String, String>) -> Checked {
    check_with(entry, files, None)
}

/// [`check`] with the module and locations that lowering gave for these very
/// files before. If they do not verify, lowering runs again.
pub fn check_with(
    entry: &str,
    files: &BTreeMap<String, String>,
    known: Option<(Module, Vec<Location>)>,
) -> Checked {
    let omen_types::Checked { typed, mut diagnostics, sources } = omen_types::check(entry, files);
    let known = known.map(|(module, locations)| lower::Lowered { module, locations });
    let known = known.filter(|known| {
        known.locations.iter().all(|place| {
            let text = sources.get(&place.file).map(|file| &file.text);
            text.is_some_and(|text| text.get(place.start..place.end).is_some())
        }) && typed.as_ref().is_some_and(|typed| problems(typed, &known.module).is_empty())
    });
    let compiled = typed.and_then(|typed| match finish(typed, &sources, known) {
        Ok(compiled) => Some(compiled),
        Err(mut problems) => {
            diagnostics.append(&mut problems);
            None
        }
    });
    Checked { compiled, diagnostics, sources }
}

/// Lowers and verifies. An error here is a compiler defect, never the author's.
pub fn compile(typed: Typed, sources: &SourceMap) -> Result<Compiled, Vec<Diagnostic>> {
    finish(typed, sources, None)
}

/// Why a module is not a sound translation of a program.
fn problems(typed: &Typed, module: &Module) -> Vec<String> {
    let mut problems = verify::module(module).err().unwrap_or_default();
    for (index, graph) in typed.graphs.iter().enumerate() {
        if let Some(graph) = graph
            && let Err(problem) = xray::verify(typed, graph, module, index)
        {
            problems.push(format!("`{}`: {problem}", typed.program.roots[index].id));
        }
    }
    problems
}

/// `known` has no problems.
fn finish(
    typed: Typed,
    sources: &SourceMap,
    known: Option<lower::Lowered>,
) -> Result<Compiled, Vec<Diagnostic>> {
    let fresh = known.is_none();
    let lower::Lowered { module, locations } = match known {
        Some(known) => known,
        None => lower::lower(&typed, sources)?,
    };
    let problems = if fresh { problems(&typed, &module) } else { Vec::new() };
    if !problems.is_empty() {
        let report = |problem| {
            let message = format!("The compiler produced code that does not verify: {problem}.");
            Diagnostic::in_phase(DiagCode::EInternal, Phase::Mir, message)
        };
        return Err(problems.into_iter().map(report).collect());
    }
    let digest = module.digest();
    Ok(Compiled { typed, module, locations, digest })
}

/// A number that a source marks.
pub struct Constant {
    pub value: omen_types::Rational,
    /// Its type, which is `Prob` for whatever serves as one.
    pub schema: String,
    /// Where all its uses allow it to lie.
    pub limits: omen_types::Interval,
}

impl Compiled {
    /// The dependency graph of a report or check, by its full ID.
    pub fn xray(&self, root: &str) -> Option<XRay> {
        let index = self.typed.program.roots.iter().position(|r| r.id == root)?;
        let graph = self.typed.graphs[index].as_ref()?;
        Some(xray::export(&self.typed, graph, &self.digest, root))
    }

    /// Ledger entries behind a root's result, and the raw site of each node in
    /// its exported graph. The site of an uncertain constant is its own ID.
    pub fn trace(&self, root: &str) -> Option<Trace> {
        let index = self.typed.program.roots.iter().position(|r| r.id == root)?;
        let graph = self.typed.graphs[index].as_ref()?;
        let sources = graph.node(graph.root?).sources.iter().map(|s| SourceId(*s)).collect();
        let ids = xray::ids(&self.typed, graph);
        let nodes = ids.into_iter().zip(&graph.nodes).map(|(id, node)| {
            let latent = self.module.latents.iter().any(|l| l.id == node.symbol);
            let believe = node.kind == omen_types::NodeKind::Believe;
            let site = if latent && believe { &node.symbol } else { &node.site };
            let sources = node.sources.iter().map(|s| SourceId(*s)).collect();
            TraceNode { id, believe, site: site.clone(), sources }
        });
        Some(Trace { sources, nodes: nodes.collect() })
    }

    /// The number a source marks, when it marks a plain constant.
    pub fn constant(&self, source: SourceId) -> Option<Constant> {
        use omen_types::{Interval, Owner, Share};
        let typed = &self.typed;
        let program = &typed.program;
        // A number that serves as a probability stays one, whatever its type.
        let found = |value, ty: &omen_types::Ty, share: bool, limits: Interval| {
            let schema = if share { "Prob".to_string() } else { ty.schema(program) };
            let own = if schema == "Prob" { Interval::unit() } else { Interval::default() };
            Constant { value, schema, limits: limits.meet(own) }
        };
        let named = |id| typed.tables.values().any(|t| t.shares.contains(&Share::Constant(id)));
        let uses = |id| {
            let limits = typed.tables.values().filter_map(|t| t.limits.get(&Share::Constant(id)));
            limits.fold(Interval::default(), |all, own| all.meet(*own))
        };
        if let Some((symbol, _)) = typed.declared.iter().find(|(_, s)| **s == source.0) {
            let hir::Definition::Const { value, .. } = &program.symbol(*symbol).def else {
                return None;
            };
            let table = typed.tables.get(&Owner::Symbol(*symbol))?;
            let number = table.constant(value)?.number()?;
            let own = table.limits.get(&Share::Site(value.site)).copied().unwrap_or_default();
            return Some(found(number, table.ty(value), named(*symbol), uses(*symbol).meet(own)));
        }
        let ((owner, site), _) = typed.marked.iter().find(|(_, s)| **s == source.0)?;
        let body = match owner {
            Owner::Root(index) => &program.roots[*index as usize].value,
            Owner::Symbol(id) => match &program.symbol(*id).def {
                hir::Definition::Const { value, .. } => value,
                hir::Definition::Fn(f) => &f.body,
                hir::Definition::Policy(p) => &p.body,
                hir::Definition::Sensor(s) => &s.body,
                _ => return None,
            },
            _ => return None,
        };
        let table = typed.tables.get(owner)?;
        let mut queue = vec![body];
        while let Some(expr) = queue.pop() {
            if expr.site == *site {
                let hir::ExprKind::Call { args, .. } = &expr.kind else { return None };
                let value = table.constant(args.first()?)?.number()?;
                let whole =
                    matches!(owner, Owner::Symbol(id) if expr.site == body.site && named(*id));
                let share = whole || table.shares.contains(&Share::Site(*site));
                let mut limits = table.limits.get(&Share::Site(*site)).copied().unwrap_or_default();
                if let Owner::Symbol(id) = owner
                    && expr.site == body.site
                {
                    limits = limits.meet(uses(*id));
                }
                return Some(found(value, table.ty(expr), share, limits));
            }
            queue.extend(expr.children());
        }
        None
    }

    /// Finds a report by name or full ID. Without a name, takes the one marked
    /// with `xray`, or the only one there is.
    pub fn report(&self, name: Option<&str>) -> Result<&str, Box<Diagnostic>> {
        let program = &self.typed.program;
        let reports: Vec<(&hir::Root, bool)> = program
            .roots
            .iter()
            .filter_map(|r| match r.kind {
                hir::RootKind::Report { xray } => Some((r, xray)),
                _ => None,
            })
            .collect();
        let short = |r: &hir::Root| r.id.rsplit('.').next().unwrap_or_default().to_string();
        let names: Vec<String> = reports.iter().map(|(r, _)| short(r)).collect();
        let marked: Vec<_> = reports.iter().filter(|(_, xray)| *xray).collect();
        let found = match (name, marked.as_slice(), reports.as_slice()) {
            (Some(name), ..) => reports.iter().find(|(r, _)| r.id == name || short(r) == name),
            (None, [only], _) => Some(*only),
            (None, [], [only]) => Some(only),
            _ => None,
        };
        if let Some((root, _)) = found {
            return Ok(&root.id);
        }
        let message = match (name, reports.len()) {
            (_, 0) => "This file has no report to draw.".to_string(),
            (Some(name), _) => format!("This file has no report named `{name}`."),
            (None, _) => "Several reports could be drawn.".to_string(),
        };
        let mut d = Diagnostic::new(DiagCode::ERequest, message);
        if !names.is_empty() {
            d = d
                .context("candidates", names.join(", "))
                .help(format!("Choose one: `--root {}`.", names[0]));
        }
        Err(Box::new(d))
    }
}

/// Answers `omen check`.
pub fn respond(entry: &str, files: &BTreeMap<String, String>) -> Response {
    let checked = check(entry, files);
    let text = checked.compiled.as_ref().map(|compiled| summary(entry, compiled));
    Response::new(Request::Check, checked.diagnostics, text)
}

/// Answers `omen xray` without running the model.
pub fn respond_xray(entry: &str, root: Option<&str>, files: &BTreeMap<String, String>) -> Response {
    let Checked { compiled, mut diagnostics, .. } = check(entry, files);
    let graph = compiled.and_then(|compiled| {
        let found = compiled.report(root).map(|id| compiled.xray(id).expect("reports have graphs"));
        let problem = match found {
            Ok(graph) => match graph.validate() {
                Ok(()) => return Some(graph),
                Err(problem) => {
                    let message = format!("The dependency graph does not verify: {problem}.");
                    Diagnostic::in_phase(DiagCode::EInternal, Phase::Mir, message)
                }
            },
            Err(problem) => *problem,
        };
        diagnostics.push(problem);
        None
    });
    let response = Response::new(Request::Xray, diagnostics, None);
    match graph {
        Some(graph) => response.with_graph(&graph),
        None => response,
    }
}

fn summary(entry: &str, compiled: &Compiled) -> String {
    let program = &compiled.typed.program;
    let count = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    let kinds =
        |test: fn(&hir::RootKind) -> bool| program.roots.iter().filter(|r| test(&r.kind)).count();
    let rejects = kinds(|k| matches!(k, hir::RootKind::Reject { .. }));
    let mut text = format!(
        "{entry}: valid ({}, {}, {}).\n",
        count(program.modules.len(), "module"),
        count(kinds(|k| matches!(k, hir::RootKind::Report { .. })), "report"),
        count(kinds(|k| matches!(k, hir::RootKind::Check(_))), "check"),
    );
    if rejects > 0 {
        text += &format!("{} failed as expected.\n", count(rejects, "reject block"));
    }
    text
}
