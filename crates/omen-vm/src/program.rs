//! A verified module with what the machine looks up often.

use crate::facts::{Facts, facts};
use crate::num::Mode;
use crate::value::Val;
use omen_mir::Module;

pub struct Program {
    pub module: Module,
    /// By code.
    pub facts: Vec<Facts>,
}

impl Program {
    /// Takes a module that passed [`omen_mir::verify::module`].
    pub fn new(module: Module) -> Program {
        let facts = facts(&module);
        Program { module, facts }
    }
}

/// Everything a world may depend on besides its number.
#[derive(Clone, Debug)]
pub struct Inputs {
    /// The run date, in days since 1970-01-01.
    pub now: i64,
    pub seed: u64,
    pub mode: Mode,
    /// Frozen data, by hook.
    pub data: Vec<Option<Val>>,
}
