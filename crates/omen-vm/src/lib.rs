//! A portable virtual machine for verified modules.
//!
//! One world is a pure function of the module, the frozen data and a source of
//! randomness. There is no clock, file, network or ambient entropy here.

mod blake;
pub mod codec;
mod executor;
mod facts;
mod fault;
mod functions;
pub mod inventory;
pub mod laws;
mod machine;
pub mod math;
pub mod num;
pub mod plan;
mod program;
pub mod reuse;
pub mod rng;
mod value;
mod wide;

pub use executor::{Scalar, Soa64, WorldExecutor};
pub use facts::Facts;
pub use fault::{Fault, Run};
pub use machine::{
    Belief, Closure, Engine, Fit, FitUse, Group, Kernels, LEAF_LIMIT, Machine, Plan, Query, Role,
    Scales, Spot, Tally, Tape, Verdict,
};
pub use num::{Mode, Num};
pub use program::{Inputs, Program};
pub use reuse::{Bank, Kind, Store};
pub use rng::{Address, Key, Stream};
pub use value::{Dist, Val, Version};
pub use wide::{LANES, Stop, Wide, each};
