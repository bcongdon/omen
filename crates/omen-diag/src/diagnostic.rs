//! The diagnostic record. Field names and order match `Diagnostic.schema.json`.

use crate::{Code, Phase, Severity, SourceFile, Span};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Diagnostic {
    pub code: Code,
    pub severity: Severity,
    pub phase: Phase,
    pub message: String,
    /// `None` for request-level errors.
    pub primary: Option<DiagSpan>,
    pub related: Vec<DiagSpan>,
    pub context: BTreeMap<String, String>,
    pub fixes: Vec<Fix>,
    pub guide: String,
    pub replay: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagSpan {
    pub file: String,
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub column: usize,
    pub label: String,
}

/// A titled repair. `safe` is reserved for syntax-preserving edits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fix {
    pub title: String,
    pub safe: bool,
    pub edits: Vec<Edit>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub file: String,
    pub start: usize,
    pub end: usize,
    pub text: String,
}

impl DiagSpan {
    pub fn new(file: &SourceFile, span: Span, label: impl Into<String>) -> Self {
        let position = file.position(span.start);
        DiagSpan {
            file: file.path.clone(),
            start: span.start,
            end: span.end,
            line: position.line,
            column: position.column,
            label: label.into(),
        }
    }
}

impl Edit {
    pub fn new(file: &SourceFile, span: Span, text: impl Into<String>) -> Self {
        Edit { file: file.path.clone(), start: span.start, end: span.end, text: text.into() }
    }
}

impl Fix {
    /// Advice, or an edit that changes what the program means.
    pub fn suggest(title: impl Into<String>, edits: Vec<Edit>) -> Self {
        Fix { title: title.into(), safe: false, edits }
    }

    /// A syntax-preserving edit a tool may apply unattended.
    pub fn safe(title: impl Into<String>, edits: Vec<Edit>) -> Self {
        Fix { title: title.into(), safe: true, edits }
    }
}

impl Diagnostic {
    /// A diagnostic in the code's usual phase.
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Self::in_phase(code, code.phase(), message)
    }

    pub fn in_phase(code: Code, phase: Phase, message: impl Into<String>) -> Self {
        debug_assert!(code.phases().contains(&phase), "{code} is not emitted by {phase:?}");
        Diagnostic {
            code,
            severity: code.severity(),
            phase,
            message: message.into(),
            primary: None,
            related: Vec::new(),
            context: BTreeMap::new(),
            fixes: Vec::new(),
            guide: code.as_str().to_string(),
            replay: None,
        }
    }

    pub fn at(mut self, file: &SourceFile, span: Span, label: impl Into<String>) -> Self {
        self.primary = Some(DiagSpan::new(file, span, label));
        self
    }

    /// Whether two findings are one mistake, seen through different calls.
    pub fn repeats(&self, other: &Diagnostic) -> bool {
        let place = |d: &Diagnostic| d.primary.as_ref().map(|p| (p.file.clone(), p.start, p.end));
        self.code == other.code && place(self) == place(other)
    }

    pub fn related(mut self, file: &SourceFile, span: Span, label: impl Into<String>) -> Self {
        self.related.push(DiagSpan::new(file, span, label));
        self
    }

    pub fn context(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.context.insert(key.into(), value.into());
        self
    }

    pub fn fix(mut self, fix: Fix) -> Self {
        self.fixes.push(fix);
        self
    }

    pub fn help(self, title: impl Into<String>) -> Self {
        self.fix(Fix::suggest(title, Vec::new()))
    }

    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }

    fn cmp_order(&self, other: &Self) -> Ordering {
        fn site(d: &Diagnostic) -> (&str, usize) {
            d.primary.as_ref().map_or(("", 0), |p| (p.file.as_str(), p.start))
        }
        (site(self), self.phase, self.code)
            .cmp(&(site(other), other.phase, other.code))
            // Not in the specified key, but keeps exact ties deterministic.
            .then_with(|| self.message.cmp(&other.message))
    }
}

/// Orders by relative path, start byte, phase, then code. Request-level
/// diagnostics without a span come first.
pub fn sort_diagnostics(diagnostics: &mut [Diagnostic]) {
    diagnostics.sort_by(Diagnostic::cmp_order);
}
