//! Module DAG loading, name resolution, stable IDs, and surface sugar lowering.
//!
//! [`check`] takes an abstract file map, so native and WASM hosts share every
//! step. It performs no I/O.

mod check;
mod graph;
pub mod hir;
mod loader;
mod lower;
mod prelude;
mod scope;

pub use check::{Checked, check};
pub use loader::{direct_imports, resolve_import, validate_entry};
pub use prelude::{Builtin, BuiltinKind, EffectLabel, Standing};
