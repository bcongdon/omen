//! The closed diagnostic registry from `docs/spec/DIAGNOSTICS.md`.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
        }
    }
}

/// Pipeline phases. The derived order is the pipeline order used for sorting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Request,
    Syntax,
    Hir,
    Types,
    Mir,
    Data,
    Vm,
    Infer,
    Test,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Request => "request",
            Phase::Syntax => "syntax",
            Phase::Hir => "hir",
            Phase::Types => "types",
            Phase::Mir => "mir",
            Phase::Data => "data",
            Phase::Vm => "vm",
            Phase::Infer => "infer",
            Phase::Test => "test",
        }
    }
}

macro_rules! registry {
    ($($variant:ident, $text:literal, [$($phase:ident),+], $summary:literal;)+) => {
        /// A registered diagnostic code. Codes sort by their wire spelling.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Code { $($variant),+ }

        impl Code {
            /// Every registered code in specification order.
            pub const ALL: &'static [Code] = &[$(Code::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self { $(Code::$variant => $text),+ }
            }

            /// Phases allowed to emit this code. The first is its usual owner.
            pub fn phases(self) -> &'static [Phase] {
                match self { $(Code::$variant => &[$(Phase::$phase),+]),+ }
            }

            /// Trigger and first repair, verbatim from the specification table.
            pub fn summary(self) -> &'static str {
                match self { $(Code::$variant => $summary),+ }
            }

            pub fn parse(text: &str) -> Option<Code> {
                match text { $($text => Some(Code::$variant),)+ _ => None }
            }
        }
    };
}

registry! {
    ESyntax, "E-SYNTAX", [Syntax],
        "Invalid token, pattern or production. Show expected tokens and smallest enclosing item.";
    EName, "E-NAME", [Hir],
        "Unknown, ambiguous, duplicate or inaccessible declaration, import escape or import cycle. Show qualified candidates.";
    EType, "E-TYPE", [Types, Vm],
        "Incompatible base type, non-exhaustive match, unknown type hole or invalid operator. Show inferred and expected signatures.";
    EUnit, "E-UNIT", [Types],
        "Dimensions or nominal money bases differ. Print normalized units and required conversion.";
    ERefinement, "E-REFINEMENT", [Types, Data],
        "Failed or unproved predicate. Give interval and missing premise or checked constructor.";
    EProvenance, "E-PROVENANCE", [Types],
        "Unmarked magnitude, missing evidence or contract violation. Trace source through control and calls. Never autofill a citation.";
    EEffect, "E-EFFECT", [Types, Infer],
        "Unhandled row, mechanism, unrecognized projection or missing provider declaration. List residual labels and handlers.";
    EScenario, "E-SCENARIO", [Types],
        "Reducer would weight an unhandled Scenario. Suggest stratification, an explicit prior or robust ranking.";
    EClairvoyance, "E-CLAIRVOYANCE", [Types],
        "A decision reads a later, hidden or incomparable input. Show partial order and guard path.";
    ELinear, "E-LINEAR", [Types, Mir, Vm],
        "Use after consumption, dropped token, divergent branches, duplicated capture or invalid checkpoint. Show first use or live set.";
    EHorizon, "E-HORIZON", [Types, Infer],
        "Censored result implicitly unwrapped, incompatible bounds or scalar reducer over By. Handle Pending explicitly.";
    EKey, "E-KEY", [Types, Mir, Vm],
        "Missing, unstable or incompatible address. Include both law sites and redacted address digest.";
    ECycle, "E-CYCLE", [Hir, Types, Mir],
        "Unbounded recursion, graph cycle or self-prediction through view. Print cycle.";
    EPolicy, "E-POLICY", [Mir, Types, Infer],
        "Missing or multiple target actions, invalid linkage, nonfinite view or unsupported intervention. Expose target sites.";
    EData, "E-DATA", [Data, Hir, Types],
        "Missing binding, invalid wire value, conflicting provider, future snapshot or failed run guard. Include field path.";
    ESupport, "E-SUPPORT", [Infer],
        "Zero total weight or unidentified conditional action. Distinguish exact impossibility from sampler failure.";
    ENumeric, "E-NUMERIC", [Vm, Types, Infer],
        "Overflow, division by zero, nonfinite result or numerical iteration failure. Identify operation.";
    EBudget, "E-BUDGET", [Infer, Vm, Types],
        "Declared world, arena, table or exact enumeration limit exceeded. Include limit and usage.";
    EReplay, "E-REPLAY", [Test, Request],
        "Malformed token, changed environment, draw drift or failure mismatch. Identify first differing field.";
    ECheck, "E-CHECK", [Test, Hir, Types, Mir],
        "Assertion failed, required site unvisited, unresolved test or incorrect expected rejection. Include check ID and evidence.";
    ERequest, "E-REQUEST", [Request],
        "Unknown flag, incompatible schema, unsupported edition or unavailable phase. Show supported range.";
    EInternal, "E-INTERNAL", [Mir, Request, Syntax, Hir, Types, Data, Vm, Infer, Test],
        "Broken compiler or VM invariant. Stop and supply redacted reproducer metadata.";
    WLowEss, "W-LOW-ESS", [Infer],
        "Sampled effective size below threshold. Show N, ESS, stage and support fraction. Improve proposal or inspect data.";
    WSurprise, "W-SURPRISE", [Infer],
        "Estimated probability of discrete evidence below 0.001. Inspect likelihood and calibration. Never compare raw continuous densities to this cutoff.";
    WStaleFact, "W-STALE-FACT", [Data],
        "Snapshot older than declared maximum age. List affected reports and source IDs.";
    WNontermination, "W-NONTERMINATION", [Infer],
        "Positive Pending mass by the bound. Report denominator and extend horizon if useful.";
    WVacuousCheck, "W-VACUOUS-CHECK", [Test],
        "Required site never reached or no positive-weight trials. Test cannot pass.";
    WInconclusive, "W-INCONCLUSIVE", [Test, Infer],
        "Unsupported comparison, unresolved statistical threshold, sparse fit or possible event missed by sampling. Show uncertainty.";
    WOracle, "W-ORACLE", [Types, Mir, Infer],
        "Informed benchmark uses unavailable information. Label every dependent ranking.";
    WDeclassify, "W-DECLASSIFY", [Types, Mir],
        "A sensor publishes hidden state. Show sensor, rationale, original epoch and release.";
    WUnpaired, "W-UNPAIRED", [Infer],
        "Different target weights or missing comparable pairs. Omit undefined statistics.";
}

impl Code {
    pub fn severity(self) -> Severity {
        if self.as_str().starts_with("W-") { Severity::Warning } else { Severity::Error }
    }

    /// The phase that usually owns this code.
    pub fn phase(self) -> Phase {
        self.phases()[0]
    }
}

impl PartialOrd for Code {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Code {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for Code {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Code {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Code::parse(&text).ok_or_else(|| {
            serde::de::Error::custom(format!("unregistered diagnostic code {text:?}"))
        })
    }
}
