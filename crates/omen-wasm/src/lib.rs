//! `omen/0` request handling for WebAssembly hosts.
//!
//! [`handle`] maps request bytes to response bytes with the same functions the
//! native command line uses. On `wasm32` the `alloc`/`invoke`/`free` exports of
//! `docs/spec/HOST_ABI.md` wrap it, over the checked buffers in [`Memory`].

#[cfg(target_arch = "wasm32")]
mod exports;
mod memory;

pub use memory::Memory;

use omen_diag::{ABI_VERSION, Code, Diagnostic, Op, Phase, Response, guide};
use omen_infer::snapshot::{check_options, parse_strict};
use serde::Deserialize;
use std::collections::BTreeMap;

/// Largest accepted request.
pub const MAX_REQUEST: usize = 16 << 20;

pub fn abi_version() -> &'static str {
    ABI_VERSION
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    abi: String,
    op: Op,
    entry: Option<String>,
    files: BTreeMap<String, String>,
    options: Options,
    data: Vec<serde_json::Value>,
}

/// Flag names in camelCase.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
struct Options {
    check: Option<bool>,
    topic: Option<String>,
    root: Option<String>,
    as_of: Option<String>,
    seed: Option<String>,
    worlds: Option<u64>,
    replay: Option<String>,
    allow_unused_data: Option<bool>,
    no_sweeps: Option<bool>,
}

/// Answers one request. Always returns a complete response object.
pub fn handle(request: &[u8]) -> Vec<u8> {
    respond(request).to_json().into_bytes()
}

/// A request-level refusal. Before the operation is known, errors are answered
/// as `guide`.
fn refused(op: Op, message: impl Into<String>) -> Response {
    let d = Diagnostic::new(Code::ERequest, message).context("abi", ABI_VERSION);
    Response::new(op, vec![d], None)
}

fn refusal(message: &str) -> Vec<u8> {
    refused(Op::Guide, message).to_json().into_bytes()
}

/// The answer to a request that panicked.
fn broken() -> Vec<u8> {
    let message = "The compiler broke an internal invariant.";
    let d = Diagnostic::in_phase(Code::EInternal, Phase::Request, message)
        .context("engine", env!("CARGO_PKG_VERSION"))
        .help("Reduce the model to the smallest file that still fails and report it.");
    Response::new(Op::Guide, vec![d], None).to_json().into_bytes()
}

fn respond(bytes: &[u8]) -> Response {
    if bytes.len() > MAX_REQUEST {
        return refused(Op::Guide, "The request is larger than 16 MiB.");
    }
    let parsed = parse_strict(bytes)
        .and_then(|value| serde_json::from_value(value).map_err(|e| e.to_string()));
    let request: Request = match parsed {
        Ok(request) => request,
        Err(error) => return refused(Op::Guide, format!("The request is not valid: {error}.")),
    };
    let Request { abi, op, entry, files, options, data } = request;
    if abi != ABI_VERSION {
        return refused(op, format!("This engine speaks `{ABI_VERSION}`, not `{abi}`."));
    }
    let simulates = matches!(op, Op::Run | Op::Test | Op::Xray);
    let flags = omen_infer::Options {
        as_of: options.as_of,
        seed: options.seed,
        worlds: options.worlds,
        replay: options.replay,
        root: options.root,
        no_sweeps: options.no_sweeps.unwrap_or(false),
        allow_unused_data: options.allow_unused_data.unwrap_or(false),
    };
    let foreign = options.no_sweeps.is_some() && !matches!(op, Op::Run | Op::Xray)
        || options.check.is_some() && op != Op::Fmt
        || options.topic.is_some() && op != Op::Guide
        || options.allow_unused_data.is_some() && !simulates
        || !simulates && (flags != omen_infer::Options::default() || !data.is_empty());
    if foreign {
        let message = format!("`{}` does not take one of the supplied options.", op.as_str());
        return refused(op, message);
    }
    if simulates && let Err(diagnostic) = check_options(op, &flags, !data.is_empty()) {
        return Response::new(op, vec![*diagnostic], None);
    }
    if op == Op::Guide {
        return guide::respond(options.topic.as_deref());
    }
    for path in files.keys() {
        if let Err(diagnostic) = omen_hir::validate_entry(path) {
            return Response::new(op, vec![*diagnostic], None);
        }
    }
    let Some(entry) = entry else {
        return refused(op, format!("`{}` needs an entry file.", op.as_str()));
    };
    match op {
        Op::Fmt => omen_syntax::respond(&entry, &files, options.check.unwrap_or(false)),
        Op::Run => omen_infer::respond_run(&entry, &files, &flags, &data),
        Op::Test => omen_infer::respond_test(&entry, &files, &flags, &data),
        Op::Xray => omen_infer::respond_xray(&entry, &files, &flags, &data),
        _ => omen_mir::respond(&entry, &files),
    }
}
