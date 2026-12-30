//! `omen`: the native command line. Reads files, then calls the same functions
//! as the WASM adapter. Nothing below this crate touches the filesystem.

mod args;
mod files;

use args::{Command, Format};
use omen_diag::{Code, Diagnostic, Op, Phase, Response, SourceMap, guide, render_human_all};
use omen_infer::{human, report::RunReport, snapshot::parse_strict};
use serde_json::Value;
use std::io::Write;
use std::process::ExitCode;

fn main() -> ExitCode {
    let raw: Vec<String> =
        std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let format = args::format(&raw);
    // A bug must still produce a well-formed response.
    std::panic::set_hook(Box::new(|_| {}));
    let (response, sources) = std::panic::catch_unwind(|| run(&raw)).unwrap_or_else(|_| {
        let message = "The compiler broke an internal invariant.";
        let diagnostic = Diagnostic::in_phase(Code::EInternal, Phase::Request, message)
            .context("engine", env!("CARGO_PKG_VERSION"))
            .help("Reduce the model to the smallest file that still fails and report it.");
        (Response::new(args::op(&raw), vec![diagnostic], None), SourceMap::new())
    });
    emit(&response, &sources, format);
    ExitCode::from(response.exit as u8)
}

fn run(raw: &[String]) -> (Response, SourceMap) {
    let none = SourceMap::new();
    match args::parse(raw) {
        Err(diagnostic) => (Response::new(args::op(raw), vec![*diagnostic], None), none),
        Ok(Command::Version) => {
            let text = format!("omen {} ({})\n", env!("CARGO_PKG_VERSION"), omen_diag::ABI_VERSION);
            (Response::new(Op::Guide, Vec::new(), Some(text)), none)
        }
        Ok(Command::Guide { topic }) => (guide::respond(topic.as_deref()), none),
        Ok(Command::Fmt { entry, check }) => match files::entry_only(&entry) {
            Err(diagnostic) => (Response::new(Op::Fmt, vec![*diagnostic], None), none),
            Ok(project) => (
                omen_syntax::respond(&project.entry, &project.files, check),
                SourceMap::from_files(&project.files),
            ),
        },
        Ok(Command::Simulate { op, entry, options, data }) => {
            simulate(op, &entry, &options, data.as_deref())
        }
        Ok(Command::Check { entry }) => match files::with_imports(&entry) {
            Err(diagnostic) => (Response::new(Op::Check, vec![*diagnostic], None), none),
            Ok(project) => (
                omen_mir::respond(&project.entry, &project.files),
                SourceMap::from_files(&project.files),
            ),
        },
    }
}

fn simulate(
    op: Op,
    entry: &str,
    options: &omen_infer::Options,
    data: Option<&str>,
) -> (Response, SourceMap) {
    let loaded = files::with_imports(entry)
        .and_then(|project| Ok((project, data.map(snapshot).transpose()?.unwrap_or_default())));
    let (project, data) = match loaded {
        Ok(loaded) => loaded,
        Err(diagnostic) => {
            return (Response::new(op, vec![*diagnostic], None), SourceMap::new());
        }
    };
    let respond = match op {
        Op::Run => omen_infer::respond_run,
        Op::Test => omen_infer::respond_test,
        _ => omen_infer::respond_xray,
    };
    let response = respond(&project.entry, &project.files, options, &data);
    (response, SourceMap::from_files(&project.files))
}

/// Reads the `--data` file: one JSON array of snapshot entries.
fn snapshot(path: &str) -> Result<Vec<Value>, Box<Diagnostic>> {
    let bytes = std::fs::read(path).map_err(|error| {
        let message = format!("Cannot read `{path}`: {}.", error.kind());
        Box::new(Diagnostic::new(Code::ERequest, message).context("path", path))
    })?;
    let invalid = |message: String| {
        let d = Diagnostic::in_phase(Code::EData, Phase::Data, message).context("path", "");
        Box::new(d.context("file", path))
    };
    match parse_strict(&bytes) {
        Ok(Value::Array(entries)) => Ok(entries),
        Ok(_) => Err(invalid("The data file holds an array of snapshot entries.".into())),
        Err(error) => Err(invalid(format!("The data file is not valid JSON: {error}."))),
    }
}

/// The terminal form of a report. `None` when the response carries none.
fn report_text(response: &Response) -> Option<String> {
    let report: RunReport = serde_json::from_value(response.report.clone()?).ok()?;
    Some(match response.op {
        Op::Test => human::test(&report),
        _ => human::run(&report),
    })
}

/// JSON puts exactly the response on stdout. Human output keeps text and problems apart.
fn emit(response: &Response, sources: &SourceMap, format: Format) {
    // A closed pipe is the reader's choice, not an error.
    match format {
        Format::Json => {
            let _ = writeln!(std::io::stdout(), "{}", response.to_json());
        }
        Format::Human => {
            if let Some(text) = report_text(response).as_ref().or(response.text.as_ref()) {
                let _ = std::io::stdout().write_all(text.as_bytes());
            }
            // A run prints its report. Its graph has a command of its own.
            let graph = response.graph.clone().filter(|_| response.op == Op::Xray);
            let graph = graph.and_then(|g| serde_json::from_value(g).ok());
            if let Some(graph) = graph.as_ref().map(omen_mir::XRay::render) {
                let _ = std::io::stdout().write_all(graph.as_bytes());
            }
            let _ = std::io::stderr()
                .write_all(render_human_all(&response.diagnostics, sources).as_bytes());
        }
    }
}
