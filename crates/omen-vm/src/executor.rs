//! How the worlds of a simulation are run, which no result shows.

use crate::plan::{Kernel, Loops, Plan};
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

    /// Makes a plan ready to run. `None` leaves its code to the interpreter.
    fn compile(&self, plan: &Plan) -> Option<Box<dyn Kernel>> {
        let _ = plan;
        None
    }

    /// What there is to say about its own work, for a log.
    fn note(&self) -> String {
        String::new()
    }

    /// How many groups of worlds have to pass before a plan is worth making.
    fn patience(&self) -> u32 {
        16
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

    fn compile(&self, plan: &Plan) -> Option<Box<dyn Kernel>> {
        Some(Box::new(Loops(plan.clone())))
    }
}
