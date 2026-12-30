//! What can go wrong while a verified program runs.

use omen_diag::{Code, Phase};
use omen_mir::SiteId;
use std::collections::BTreeMap;

/// Stops the affected root. The driver adds source locations.
#[derive(Clone, Debug, PartialEq)]
pub struct Fault {
    pub code: Code,
    pub phase: Phase,
    pub message: String,
    pub site: Option<SiteId>,
    /// A second site involved, as in a draw that conflicts with an earlier one.
    pub other: Option<SiteId>,
    pub context: BTreeMap<String, String>,
}

pub type Run<T> = Result<T, Box<Fault>>;

impl Fault {
    pub fn new(code: Code, phase: Phase, message: impl Into<String>) -> Box<Fault> {
        debug_assert!(code.phases().contains(&phase), "{code} is not emitted by {phase:?}");
        Box::new(Fault {
            code,
            phase,
            message: message.into(),
            site: None,
            other: None,
            context: BTreeMap::new(),
        })
    }

    pub fn numeric(message: impl Into<String>) -> Box<Fault> {
        Fault::new(Code::ENumeric, Phase::Vm, message)
    }

    /// The program or its operands are not what the compiler promised.
    pub fn internal(message: impl Into<String>) -> Box<Fault> {
        Fault::new(Code::EInternal, Phase::Vm, message)
    }

    pub fn at(mut self: Box<Self>, site: SiteId) -> Box<Fault> {
        self.site.get_or_insert(site);
        self
    }

    pub fn context(mut self: Box<Self>, key: &str, value: impl ToString) -> Box<Fault> {
        self.context.insert(key.into(), value.to_string());
        self
    }
}
