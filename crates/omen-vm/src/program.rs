//! A verified module with what the machine looks up often.

use crate::facts::{Facts, Families, facts};
use crate::num::Mode;
use crate::value::Val;
use omen_mir::Module;
use std::sync::OnceLock;

pub struct Program {
    pub module: Module,
    /// By code.
    pub facts: Vec<Facts>,
    /// Sampled right operands of operations that unconditionally convert to f64.
    pub(crate) real: Vec<Option<f64>>,
    pub(crate) families: Families,
    slices: OnceLock<Vec<Option<[u8; 32]>>>,
}

impl Program {
    /// Takes a module that passed [`omen_mir::verify::module`].
    pub fn new(module: Module) -> Program {
        let families = Families::of(&module);
        let facts = facts(&module, &families);
        let real = module
            .constants
            .iter()
            .map(|value| match value {
                omen_mir::Value::Number(n) => Some(n.to_f64()),
                _ => None,
            })
            .collect();
        Program { module, facts, real, families, slices: OnceLock::new() }
    }

    /// By code: the identity of what it computes, for results kept between runs.
    pub fn slices(&self) -> &[Option<[u8; 32]>] {
        self.slices.get_or_init(|| omen_mir::slice::digests(&self.module))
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
