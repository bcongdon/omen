//! `RunReport.schema.json` from `docs/spec/HOST_ABI.md`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

macro_rules! wire {
    ($($(#[$doc:meta])* $name:ident { $($(#[$inner:meta])* $field:ident: $ty:ty,)* })*) => {$(
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        pub struct $name { $($(#[$inner])* pub $field: $ty,)* }
    )*};
}

wire! {
    RunReport {
        abi: String,
        engine: String,
        model_digest: String,
        data_digest: Option<String>,
        as_of: Option<String>,
        seed: Option<String>,
        worlds: u64,
        sources: Vec<SourceRow>,
        outcomes: Vec<Outcome>,
        trajectories: Vec<Trajectory>,
        rankings: Vec<Ranking>,
        deltas: Vec<Delta>,
        variance: Vec<Variance>,
        leverage: Vec<Leverage>,
        checks: Vec<CheckRow>,
        inference: Vec<Inference>,
    }
    SourceRow {
        id: String,
        /// `Fact`, `Guess`, `Calibrated`, `Preference` or `Decision`.
        kind: String,
        detail: String,
        source_uri: Option<String>,
        synced_at: Option<String>,
        n: Option<u64>,
        stale: bool,
    }
    Quantile {
        p: f64,
        /// A number, or text for dates and enum members.
        value: Value,
        pending: bool,
        /// Whether the denominator is the completed mass alone.
        conditional: bool,
    }
    Outcome {
        root: String,
        /// Such as `Growth=Down`.
        stratum: Vec<String>,
        policy: Option<String>,
        unit: String,
        horizon: Option<String>,
        completed_mass: Option<f64>,
        pending: Option<f64>,
        mean: Option<f64>,
        se: Option<f64>,
        quantiles: Vec<Quantile>,
        /// Null for a truth value, whose mean says it all, and for a value without order.
        distribution: Option<Distribution>,
        sources: Vec<String>,
    }
    /// The shape of an outcome, fine enough to draw and to ask for any probability.
    Distribution {
        /// Values that hold at least one percent of all weight, in order.
        atoms: Vec<Atom>,
        /// The quantiles at 0, 0.01, ... 1 over all weight, pending worlds last.
        /// Null where one is pending, or where a law has no end.
        cdf: Vec<Value>,
    }
    Atom {
        /// A number, or text for dates and enum members.
        value: Value,
        mass: f64,
    }
    /// A quantity over time, in place of an outcome.
    Trajectory {
        root: String,
        stratum: Vec<String>,
        policy: Option<String>,
        unit: String,
        steps: Vec<Step>,
        /// Whole worlds. One number names the same world in every trajectory.
        paths: Vec<SamplePath>,
    }
    /// The spread over all worlds at one time. A quantile that falls among
    /// pending worlds is null, and so is the mean while any world is pending.
    Step {
        /// An ISO date or an integer.
        at: Value,
        p05: Option<f64>,
        p25: Option<f64>,
        p50: Option<f64>,
        p75: Option<f64>,
        p95: Option<f64>,
        mean: Option<f64>,
        pending: f64,
    }
    SamplePath {
        world: u64,
        /// One entry per step, null while pending.
        values: Vec<Option<f64>>,
    }
    Ranking {
        root: String,
        /// The scenario the ranking holds in. Empty for a robust rule.
        stratum: Vec<String>,
        theory: String,
        rule: String,
        best: Vec<String>,
        scores: Vec<Score>,
    }
    Score {
        policy: String,
        score: Option<f64>,
        dominated: bool,
    }
    Delta {
        root: String,
        stratum: Vec<String>,
        a: String,
        b: String,
        mean: Option<f64>,
        se: Option<f64>,
        win: Option<f64>,
        tie: Option<f64>,
        pairs: u64,
        method: String,
    }
    Variance {
        root: String,
        stratum: Vec<String>,
        policy: Option<String>,
        group: String,
        sources: Vec<String>,
        estimate: Option<f64>,
        se: Option<f64>,
        method: String,
    }
    Leverage {
        root: String,
        stratum: Vec<String>,
        source: String,
        rank: Option<u64>,
        /// `Research`, `Reflect`, `Ignore` or `Unresolved`.
        action: String,
        evpi: Option<f64>,
        lower: Option<f64>,
        upper: Option<f64>,
        unit: String,
        flips: Vec<Flip>,
        /// Why an input has no information value, where it has none.
        reason: Option<String>,
        /// Null unless this row is a constant that a sweep could move.
        sweep: Option<Sweep>,
    }
    Sweep {
        /// `flips`, `stable`, `skipped`, `disagreed` or `failed`.
        status: String,
        /// The least and greatest factor of the constant that was tried.
        lo: Option<f64>,
        hi: Option<f64>,
        worlds: u64,
        reason: Option<String>,
    }
    Flip {
        a: String,
        b: String,
        lo: f64,
        hi: f64,
        unit: String,
        /// The constant as it is now.
        value: f64,
    }
    CheckRow {
        root: String,
        stratum: Vec<String>,
        policy: Option<String>,
        mode: String,
        /// `pass`, `fail` or `inconclusive`.
        status: String,
        visits: u64,
        eligible: u64,
        hits: u64,
        violations: u64,
        replay: Option<String>,
    }
    Inference {
        site: String,
        stratum: Vec<String>,
        method: String,
        ess: Option<f64>,
        particles: u64,
        /// Log probability of the evidence. Null unless every factor is a
        /// normalized likelihood.
        log_evidence: Option<f64>,
        /// Log of the mean weight when some factor is an arbitrary score. It
        /// depends on the scale of the scores and is not evidence.
        log_normalizer: Option<f64>,
        survival: Option<f64>,
        resampled: bool,
    }
}
