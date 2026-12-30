//! How the worlds of a simulation are run, which no result shows.

use crate::wide::{LANES, Stop};

/// Runs worlds of a verified module. [`Scalar`] defines every result, and any
/// other executor must give the same bytes.
pub trait WorldExecutor: Send + Sync {
    fn name(&self) -> &'static str;

    /// Worlds that run together.
    fn width(&self) -> usize;

    /// Hears how each group of worlds went: together, or one by one after the
    /// given obstacle.
    fn ran(&self, worlds: usize, outcome: Result<(), Stop>) {
        let _ = (worlds, outcome);
    }
}

/// One world at a time: the reference.
#[derive(Clone, Copy, Debug, Default)]
pub struct Scalar;

/// Up to 64 worlds at a time, one lane each.
#[derive(Clone, Copy, Debug, Default)]
pub struct Soa64;

impl WorldExecutor for Scalar {
    fn name(&self) -> &'static str {
        "scalar"
    }

    fn width(&self) -> usize {
        1
    }
}

impl WorldExecutor for Soa64 {
    fn name(&self) -> &'static str {
        "soa"
    }

    fn width(&self) -> usize {
        LANES
    }
}
