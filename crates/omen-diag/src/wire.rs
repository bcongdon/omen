//! The `omen/0` response envelope from `docs/spec/HOST_ABI.md`.

use crate::{ABI_VERSION, Code, Diagnostic, sort_diagnostics};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Check,
    Run,
    Test,
    Xray,
    Guide,
    Fmt,
}

impl Op {
    pub const ALL: &'static [Op] = &[Op::Check, Op::Run, Op::Test, Op::Xray, Op::Guide, Op::Fmt];

    pub fn as_str(self) -> &'static str {
        match self {
            Op::Check => "check",
            Op::Run => "run",
            Op::Test => "test",
            Op::Xray => "xray",
            Op::Guide => "guide",
            Op::Fmt => "fmt",
        }
    }

    pub fn parse(text: &str) -> Option<Op> {
        Op::ALL.iter().copied().find(|op| op.as_str() == text)
    }
}

/// Process exit status, also carried in the envelope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Exit {
    Success = 0,
    /// Model, test or format mismatch.
    Mismatch = 1,
    /// Request, data or replay failure.
    Request = 2,
    Internal = 3,
}

impl Exit {
    /// The most severe exit implied by a diagnostic list.
    pub fn from_diagnostics(diagnostics: &[Diagnostic]) -> Exit {
        diagnostics
            .iter()
            .filter(|d| d.is_error())
            .map(|d| match d.code {
                Code::EInternal => Exit::Internal,
                Code::ERequest | Code::EData | Code::EReplay => Exit::Request,
                _ => Exit::Mismatch,
            })
            .max()
            .unwrap_or(Exit::Success)
    }
}

impl Serialize for Exit {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(*self as u8)
    }
}

/// Every key is always present. Unused payloads are null.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Response {
    pub abi: &'static str,
    pub op: Op,
    pub exit: Exit,
    pub diagnostics: Vec<Diagnostic>,
    pub report: Option<Value>,
    pub graph: Option<Value>,
    pub text: Option<String>,
}

impl Response {
    /// Builds an envelope, ordering diagnostics and deriving the exit status.
    pub fn new(op: Op, mut diagnostics: Vec<Diagnostic>, text: Option<String>) -> Self {
        sort_diagnostics(&mut diagnostics);
        let exit = Exit::from_diagnostics(&diagnostics);
        Response { abi: ABI_VERSION, op, exit, diagnostics, report: None, graph: None, text }
    }

    /// Attaches a run report.
    pub fn with_report(mut self, report: &impl Serialize) -> Self {
        self.report = Some(serde_json::to_value(report).expect("a report is plain data"));
        self
    }

    /// Attaches a dependency graph.
    pub fn with_graph(mut self, graph: &impl Serialize) -> Self {
        self.graph = Some(serde_json::to_value(graph).expect("a graph is plain data"));
        self
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("the envelope contains only JSON-safe values")
    }
}
