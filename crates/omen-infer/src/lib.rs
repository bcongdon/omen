//! Runs compiled programs: exact enumeration, simulation, decision theories,
//! information value and checks. Hosts supply files, options and data.

mod analysis;
mod calc;
mod campaign;
mod compare;
mod engine;
mod fuzz;
mod graph;
pub mod human;
mod keep;
mod replay;
pub mod report;
mod run;
mod session;
pub mod snapshot;
mod trajectory;
mod worth;

/// For tests that no result depends on how work is divided.
#[doc(hidden)]
pub use engine::{Schedule, with_schedule};
#[doc(hidden)]
pub use fuzz::{execute, execute_on};

use engine::Means;
use omen_diag::{Code, Diagnostic, Op, Phase, Response};
use omen_mir::{Compiled, RootKind};

pub use omen_vm::{Kind, Scalar, Soa64, Stop, Store, WorldExecutor, plan};
use replay::{Token, differs};
use session::{Session, Settings};
use std::collections::BTreeMap;

pub const DEFAULT_AS_OF: &str = "2030-01-01";
pub const DEFAULT_WORLDS: u64 = 10_000;

/// Flags of `run`, `test` and weighted `xray`, as text where the wire has text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    /// `YYYY-MM-DD`. `run` and weighted `xray` require it.
    pub as_of: Option<String>,
    /// Decimal unsigned 64-bit integer.
    pub seed: Option<String>,
    pub worlds: Option<u64>,
    /// `test` only.
    pub replay: Option<String>,
    /// `xray` only.
    pub root: Option<String>,
    /// Ignores snapshot entries that no selected root reads.
    pub allow_unused_data: bool,
    /// Skip sensitivity trials while retaining the main ranking.
    pub no_sweeps: bool,
}

type Files = BTreeMap<String, String>;

/// How to run, which never changes what a run says.
#[derive(Clone, Copy)]
pub struct Host<'h> {
    /// Keeps results between runs.
    pub store: Option<&'h dyn Store>,
    /// Keeps results of repeatable calls within a run.
    pub reuse: bool,
    /// Runs the worlds of simulations.
    pub executor: &'h dyn WorldExecutor,
}

impl Default for Host<'_> {
    fn default() -> Self {
        Host { store: None, reuse: true, executor: &Soa64 }
    }
}

/// Answers `omen run`. `data` holds snapshot entries, or is empty for fixtures.
/// The envelope carries a [`report::RunReport`], and a graph when the file asks
/// for one with `xray`.
pub fn respond_run(
    entry: &str,
    files: &Files,
    options: &Options,
    data: &[serde_json::Value],
) -> Response {
    respond_run_on(entry, files, options, data, &Host::default())
}

/// [`respond_run`] with a choice of how to run.
pub fn respond_run_on(
    entry: &str,
    files: &Files,
    options: &Options,
    data: &[serde_json::Value],
    host: &Host<'_>,
) -> Response {
    let opened = Settings::read(Op::Run, options, !data.is_empty())
        .map_err(|problem| vec![*problem])
        .and_then(|settings| Session::open(entry, files, settings, data, host, reports));
    let session = match opened {
        Ok(session) => session,
        Err(diagnostics) => return Response::new(Op::Run, diagnostics, None),
    };
    let bank = session.bank(host);
    let kernels = session.kernels(host);
    let means = Means::new(bank.as_ref(), &kernels, host.executor);
    let mut diagnostics = session.warnings.clone();
    let mut report = run::header(&session);
    let mut graph = None;
    let roots = || session.program.module.roots.iter().filter(|r| r.kind == RootKind::Report);
    report.sources = run::sources(&session, roots());
    for root in roots() {
        let marked = session.compiled.typed.program.roots.iter().any(|r| {
            r.id == root.id && matches!(r.kind, omen_hir::hir::RootKind::Report { xray: true })
        });
        match run::report(&session, root, marked, means) {
            Ok(mut found) => {
                if marked {
                    graph = graph::weigh(&session, &root.id, &found);
                }
                report.outcomes.append(&mut found.outcomes);
                report.trajectories.append(&mut found.trajectories);
                report.rankings.append(&mut found.rankings);
                report.deltas.append(&mut found.deltas);
                report.variance.append(&mut found.variance);
                report.leverage.append(&mut found.leverage);
                // Roots share fits, and one row describes a fit.
                found.inference.retain(|row| !report.inference.contains(row));
                report.inference.append(&mut found.inference);
                diagnostics.append(&mut found.warnings);
            }
            Err(problem) => diagnostics.push(*problem),
        }
    }
    if let Some(bank) = &bank {
        bank.publish();
    }
    let response = Response::new(Op::Run, diagnostics, None).with_report(&report);
    match graph {
        Some(graph) => response.with_graph(&graph),
        None => response,
    }
}

fn reports(compiled: &Compiled) -> Result<Vec<String>, Box<Diagnostic>> {
    let roots = compiled.module.roots.iter().filter(|r| r.kind == RootKind::Report);
    let names: Vec<String> = roots.map(|r| r.id.clone()).collect();
    if names.is_empty() {
        let d = Diagnostic::new(Code::ERequest, "This file has no report to run.");
        return Err(Box::new(d.help("Add `report name = value;`, or run its checks with `test`.")));
    }
    Ok(names)
}

/// Answers `omen test`. The envelope carries a [`report::RunReport`] whose
/// `checks` has one row per check and stratum.
pub fn respond_test(
    entry: &str,
    files: &Files,
    options: &Options,
    data: &[serde_json::Value],
) -> Response {
    respond_test_on(entry, files, options, data, &Host::default())
}

/// [`respond_test`] with a choice of how to run.
pub fn respond_test_on(
    entry: &str,
    files: &Files,
    options: &Options,
    data: &[serde_json::Value],
    host: &Host<'_>,
) -> Response {
    test(entry, files, options, data, host)
        .unwrap_or_else(|diagnostics| Response::new(Op::Test, diagnostics, None))
}

fn test(
    entry: &str,
    files: &Files,
    options: &Options,
    data: &[serde_json::Value],
    host: &Host<'_>,
) -> Result<Response, Vec<Diagnostic>> {
    let one = |problem: Box<Diagnostic>| vec![*problem];
    let asked = Settings::read(Op::Test, options, !data.is_empty()).map_err(one)?;
    let token = options.replay.as_deref().map(Token::decode).transpose().map_err(one)?;
    let settings = match &token {
        None => asked,
        Some(token) => {
            // Flags may repeat what a token says but never change it.
            let flags = [
                ("asOf", &token.as_of, options.as_of.clone()),
                ("seed", &token.seed, options.seed.clone()),
                ("worlds", &token.worlds.to_string(), options.worlds.map(|n| n.to_string())),
            ];
            for (field, recorded, flag) in flags {
                differs(field, recorded, flag.as_ref().unwrap_or(recorded)).map_err(one)?;
            }
            // Tokens do not record it: it changes no frozen input.
            Settings {
                allow_unused_data: asked.allow_unused_data,
                ..token.settings().map_err(one)?
            }
        }
    };
    let checks = |compiled: &Compiled| {
        let roots = compiled.module.roots.iter().filter(|r| r.kind != RootKind::Report);
        Ok(roots.map(|r| r.id.clone()).collect())
    };
    let session = Session::open(entry, files, settings, data, host, checks)?;
    let bank = session.bank(host);
    let kernels = session.kernels(host);
    let means = Means::new(bank.as_ref(), &kernels, host.executor);
    let campaign = match &token {
        None => campaign::all(&session, means),
        Some(token) => campaign::replay(&session, token, means).map_err(one)?,
    };
    if let Some(bank) = &bank {
        bank.publish();
    }
    let mut report = run::header(&session);
    let roots = session.program.module.roots.iter().filter(|r| r.kind != RootKind::Report);
    report.sources = run::sources(&session, roots);
    report.checks = campaign.rows;
    report.inference = campaign.inference;
    let diagnostics = [session.warnings, campaign.diagnostics].concat();
    Ok(Response::new(Op::Test, diagnostics, None).with_report(&report))
}

/// Answers `omen xray` with a simulation behind the graph. Without `as_of`,
/// `seed`, `worlds` and data it is the static graph.
pub fn respond_xray(
    entry: &str,
    files: &Files,
    options: &Options,
    data: &[serde_json::Value],
) -> Response {
    respond_xray_on(entry, files, options, data, &Host::default())
}

/// [`respond_xray`] with a choice of how to run.
pub fn respond_xray_on(
    entry: &str,
    files: &Files,
    options: &Options,
    data: &[serde_json::Value],
    host: &Host<'_>,
) -> Response {
    let settings = match Settings::read(Op::Xray, options, !data.is_empty()) {
        Ok(settings) => settings,
        Err(problem) => return Response::new(Op::Xray, vec![*problem], None),
    };
    if options.as_of.is_none() {
        return omen_mir::respond_xray(entry, options.root.as_deref(), files);
    }
    let wanted = |compiled: &Compiled| {
        compiled.report(options.root.as_deref()).map(|id| vec![id.to_string()])
    };
    let session = match Session::open(entry, files, settings, data, host, wanted) {
        Ok(session) => session,
        Err(diagnostics) => return Response::new(Op::Xray, diagnostics, None),
    };
    let bank = session.bank(host);
    let kernels = session.kernels(host);
    let means = Means::new(bank.as_ref(), &kernels, host.executor);
    let mut diagnostics = session.warnings.clone();
    let id = session.compiled.report(options.root.as_deref()).map(str::to_string);
    let root = id.ok().and_then(|id| session.program.module.roots.iter().find(|r| r.id == id));
    let mut graph = None;
    if let Some(root) = root {
        match run::report(&session, root, true, means) {
            Ok(mut found) => {
                diagnostics.append(&mut found.warnings);
                graph = graph::weigh(&session, &root.id, &found);
            }
            Err(problem) => diagnostics.push(*problem),
        }
    }
    if let Some(bank) = &bank {
        bank.publish();
    }
    let invalid = graph.as_ref().and_then(|g| g.validate().err());
    if let Some(problem) = invalid {
        let message = format!("The dependency graph does not verify: {problem}.");
        diagnostics.push(Diagnostic::in_phase(Code::EInternal, Phase::Mir, message));
        graph = None;
    }
    let response = Response::new(Op::Xray, diagnostics, None);
    match graph {
        Some(graph) => response.with_graph(&graph),
        None => response,
    }
}
