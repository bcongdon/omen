//! Diagnostics registry, spans, renderers, guide cards, and wire schemas for Omen.
//!
//! This crate is the bottom of the pipeline: every phase reports through it and
//! it depends on none of them. It performs no I/O.

mod code;
mod diagnostic;
pub mod guide;
mod render;
mod source;
mod suggest;
mod wire;

pub use code::{Code, Phase, Severity};
pub use diagnostic::{DiagSpan, Diagnostic, Edit, Fix, sort_diagnostics};
pub use render::{render_human, render_human_all, render_json};
pub use source::{LineIndex, Position, SourceFile, SourceMap, Span};
pub use suggest::{closest, edit_distance};
pub use wire::{Exit, Op, Response};

pub const ABI_VERSION: &str = "omen/0";

/// The normative `Diagnostic.schema.json` from `docs/spec/DIAGNOSTICS.md`.
pub const DIAGNOSTIC_SCHEMA: &str = include_str!("../schema/Diagnostic.schema.json");

/// The normative `RunReport.schema.json` from `docs/spec/HOST_ABI.md`.
pub const RUN_REPORT_SCHEMA: &str = include_str!("../schema/RunReport.schema.json");

/// The normative `XRay.schema.json` from `docs/spec/HOST_ABI.md`.
pub const XRAY_SCHEMA: &str = include_str!("../schema/XRay.schema.json");
