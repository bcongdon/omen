//! Static checking: types, units, refinements, provenance, effects, epochs,
//! policy linkage and resources.
//!
//! [`check`] takes the same file map as the front end and performs no I/O.
//! Later passes read types from per-body tables, so there is no second tree:
//!
//! 1. `infer` assigns base types, units and refinements.
//! 2. `sources`, `rows` and `linear` check whole bodies: unmarked numbers,
//!    introduced sources, effect rows, how often a policy acts, use-once values.
//! 3. `flow` evaluates each root abstractly. It tracks sources, two-coordinate
//!    epochs and policy links, and builds the dependency graph.
//! 4. `repair` describes holes and tries names that could fill them.

mod check;
mod constant;
mod correlation;
mod cover;
mod credal;
mod env;
mod feasible;
mod fixed;
mod flow;
mod graph;
mod infer;
mod linear;
mod rational;
mod repair;
mod rows;
mod sources;
mod time;
mod ty;

pub use check::{Checked, Typed, check};
pub use constant::{Const, Interval, civil_from_days, days_from_civil, parse_date, show_date};
pub use correlation::cholesky;
pub use credal::CredalSet;
pub use feasible::{Constraint, Overflow, feasible};
pub use graph::{EdgeKind, Graph, Input, Node, NodeId, NodeKind};
pub use infer::{Share, Table};
pub use rational::Rational;
pub use rows::{Label, Row};
pub use sources::{Owner, Source};
pub use ty::{Dim, Dom, Money, Study, Ty, Unit};
