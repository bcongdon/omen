//! A portable virtual machine for verified modules.
//!
//! One world is a pure function of the module, the frozen data and a source of
//! randomness. There is no clock, file, network or ambient entropy here.

pub mod codec;
mod facts;
mod fault;
mod functions;
pub mod inventory;
pub mod laws;
mod machine;
pub mod math;
pub mod num;
mod program;
pub mod reuse;
pub mod rng;
mod value;

pub use facts::Facts;
pub use fault::{Fault, Run};
pub use machine::{
    Belief, Closure, Engine, Fit, FitUse, Group, LEAF_LIMIT, Machine, Plan, Query, Role, Scales,
    Spot, Tally, Tape, Verdict,
};
pub use num::{Mode, Num};
pub use program::{Inputs, Program};
pub use reuse::{Bank, Kind, Store};
pub use rng::{Address, Key, Stream};
pub use value::{Dist, Val, Version};
