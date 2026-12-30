//! Names available in every module without an import.
//!
//! The specifications mention these names in prose. This table is the single
//! list the compiler uses, and a test keeps `omen guide std` in step with it.

use std::fmt;

/// A prelude entry. Copyable and comparable by identity.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Builtin(u16);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinKind {
    Type,
    /// A base unit. Also usable as a type.
    Unit,
    /// A nominal money basis over a unit or year index.
    UnitBasis,
    /// Constructor of a built-in sum, with its declaration index and arity.
    Constructor {
        parent: &'static str,
        index: u8,
        arity: u8,
    },
    Value,
    Function,
    Distribution,
    /// Attaches a provenance source.
    Marker,
    /// Performs an effect.
    Operation,
    /// Interprets effects of a suspended model.
    Handler,
    Theory,
    /// Lists candidate policies other than every table.
    Search,
    /// Ranks candidate policies.
    Rule,
    /// Only meaningful in checks.
    TestOperator,
}

struct Entry {
    name: &'static str,
    kind: BuiltinKind,
    /// Positions of arguments passed unevaluated.
    suspends: &'static [usize],
}

const fn entry(name: &'static str, kind: BuiltinKind) -> Entry {
    Entry { name, kind, suspends: &[] }
}

const fn handler(name: &'static str, suspends: &'static [usize]) -> Entry {
    Entry { name, kind: BuiltinKind::Handler, suspends }
}

const fn ctor(name: &'static str, parent: &'static str, index: u8, arity: u8) -> Entry {
    Entry { name, kind: BuiltinKind::Constructor { parent, index, arity }, suspends: &[] }
}

use BuiltinKind::*;

const TABLE: &[Entry] = &[
    entry("Unit", Type),
    entry("Bool", Type),
    entry("Int", Type),
    entry("Rat", Type),
    entry("Real", Type),
    entry("String", Type),
    entry("Date", Type),
    entry("Prob", Type),
    entry("Simplex", Type),
    entry("List", Type),
    entry("Map", Type),
    entry("Vec", Type),
    entry("Option", Type),
    entry("By", Type),
    entry("Dist", Type),
    entry("Series", Type),
    entry("Record", Type),
    entry("Rate", UnitBasis),
    entry("USD", Unit),
    entry("Seconds", Unit),
    entry("Minutes", Unit),
    entry("Hours", Unit),
    entry("Days", Unit),
    entry("Duration", Unit),
    entry("Weeks", Unit),
    entry("Month", Unit),
    entry("Year", Unit),
    entry("PreTax", UnitBasis),
    entry("AfterTax", UnitBasis),
    entry("RealUSD", UnitBasis),
    ctor("None", "Option", 0, 0),
    ctor("Some", "Option", 1, 1),
    ctor("Reached", "By", 0, 1),
    ctor("Pending", "By", 1, 0),
    ctor("Mon", "Weekday", 0, 0),
    ctor("Tue", "Weekday", 1, 0),
    ctor("Wed", "Weekday", 2, 0),
    ctor("Thu", "Weekday", 3, 0),
    ctor("Fri", "Weekday", 4, 0),
    ctor("Sat", "Weekday", 5, 0),
    ctor("Sun", "Weekday", 6, 0),
    entry("now", Value),
    entry("hidden", Value),
    entry("latent", Value),
    entry("pi", Value),
    entry("EULER", Value),
    entry("date", Function),
    entry("hidden_at", Function),
    entry("convert", Function),
    entry("days", Function),
    entry("weeks", Function),
    entry("after_tax", Function),
    entry("as_of_cut", Function),
    entry("peek", Function),
    entry("simplex", Function),
    entry("uniform", Function),
    entry("lognormal90", Function),
    entry("weekdays", Function),
    entry("by", Function),
    entry("reached", Function),
    entry("fold", Function),
    entry("scan", Function),
    entry("map", Function),
    entry("max", Function),
    entry("min", Function),
    entry("abs", Function),
    entry("floor", Function),
    entry("ceil", Function),
    entry("round", Function),
    entry("exp", Function),
    entry("ln", Function),
    entry("sqrt", Function),
    entry("pow", Function),
    entry("normal_cdf", Function),
    entry("normal_icdf", Function),
    entry("sum", Function),
    entry("len", Function),
    entry("concat", Function),
    entry("get", Function),
    entry("window", Function),
    entry("year", Function),
    entry("month", Function),
    entry("day", Function),
    entry("weekday", Function),
    entry("months", Function),
    entry("mean", Function),
    entry("best", Function),
    entry("value", Function),
    entry("value_of_waiting", Function),
    entry("Bernoulli", Distribution),
    entry("Categorical", Distribution),
    entry("UniformIndex", Distribution),
    entry("WeightedIndex", Distribution),
    entry("WindowStart", Distribution),
    entry("Beta", Distribution),
    entry("Uniform01", Distribution),
    entry("UniformInt", Distribution),
    entry("Normal", Distribution),
    entry("Gamma", Distribution),
    entry("Poisson", Distribution),
    entry("GaussianCopula", Distribution),
    entry("fact", Marker),
    entry("guess", Marker),
    entry("calibrated", Marker),
    entry("preference", Marker),
    entry("sample", Operation),
    entry("believe", Operation),
    entry("ar1", Operation),
    entry("bootstrap_window", Operation),
    entry("bootstrap_blocks", Operation),
    entry("scenario", Operation),
    entry("observe", Operation),
    entry("shadow", Operation),
    entry("measure", Operation),
    handler("expected", &[0]),
    handler("probability", &[0]),
    handler("variance", &[0]),
    handler("stddev", &[0]),
    handler("never", &[0]),
    handler("by_scenario", &[1]),
    handler("assume_prior", &[2]),
    handler("under", &[3]),
    handler("compare_actions", &[2]),
    handler("by_policy", &[1]),
    handler("natural", &[1]),
    handler("oracle", &[0]),
    entry("CDT", Theory),
    entry("EDT", Theory),
    entry("FDT", Theory),
    entry("Grid", Search),
    entry("EU", Rule),
    entry("CVaR", Rule),
    entry("Maximin", Rule),
    entry("MinimaxRegret", Rule),
    entry("EAdmissible", Rule),
    entry("when", TestOperator),
    entry("assert_eq", TestOperator),
    entry("within", TestOperator),
    entry("correlation", TestOperator),
    entry("monotone_increasing", TestOperator),
];

impl Builtin {
    pub fn lookup(name: &str) -> Option<Builtin> {
        TABLE.iter().position(|e| e.name == name).map(|i| Builtin(i as u16))
    }

    pub fn all() -> impl Iterator<Item = Builtin> {
        (0..TABLE.len()).map(|i| Builtin(i as u16))
    }

    fn entry(self) -> &'static Entry {
        &TABLE[self.0 as usize]
    }

    pub fn name(self) -> &'static str {
        self.entry().name
    }

    pub fn kind(self) -> BuiltinKind {
        self.entry().kind
    }

    /// Whether argument `index` is passed unevaluated.
    pub fn suspends(self, index: usize) -> bool {
        self.entry().suspends.contains(&index)
    }

    pub fn is_type(self) -> bool {
        matches!(self.kind(), Type | Unit | UnitBasis)
    }

    pub fn describe(self) -> &'static str {
        match self.kind() {
            Type => "a type",
            Unit => "a unit",
            UnitBasis => "a basis, not a complete unit",
            Constructor { .. } => "a constructor",
            Value => "a value",
            Function | Marker | Operation | Handler | TestOperator => "a function",
            Distribution => "a distribution",
            Theory => "a decision theory",
            Search => "a candidate search",
            Rule => "a ranking rule",
        }
    }
}

impl fmt::Debug for Builtin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The spelling that replaced a removed name, to point its users there.
pub(crate) fn renamed(name: &str) -> Option<&'static str> {
    match name {
        "model" => Some("scenario"),
        "by_model" => Some("by_scenario"),
        "Model" => Some("Scenario"),
        _ => None,
    }
}

/// Labels allowed in a `needs` row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EffectLabel {
    Sample,
    Believe,
    Observe,
    Data,
    Scenario,
    Decide,
    Link,
    /// Row abbreviation for the `Data` labels of one function.
    DataOf,
}

impl EffectLabel {
    pub const ALL: [EffectLabel; 8] = [
        EffectLabel::Sample,
        EffectLabel::Believe,
        EffectLabel::Observe,
        EffectLabel::Data,
        EffectLabel::Scenario,
        EffectLabel::Decide,
        EffectLabel::Link,
        EffectLabel::DataOf,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            EffectLabel::Sample => "Sample",
            EffectLabel::Believe => "Believe",
            EffectLabel::Observe => "Observe",
            EffectLabel::Data => "Data",
            EffectLabel::Scenario => "Scenario",
            EffectLabel::Decide => "Decide",
            EffectLabel::Link => "Link",
            EffectLabel::DataOf => "DataOf",
        }
    }

    pub fn parse(name: &str) -> Option<EffectLabel> {
        Self::ALL.into_iter().find(|label| label.as_str() == name)
    }
}

/// Source kinds allowed in a provenance contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Standing {
    Fact,
    Calibrated,
    Guess,
    Preference,
    Decision,
}

impl Standing {
    pub const ALL: [Standing; 5] = [
        Standing::Fact,
        Standing::Calibrated,
        Standing::Guess,
        Standing::Preference,
        Standing::Decision,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Standing::Fact => "Fact",
            Standing::Calibrated => "Calibrated",
            Standing::Guess => "Guess",
            Standing::Preference => "Preference",
            Standing::Decision => "Decision",
        }
    }

    pub fn parse(name: &str) -> Option<Standing> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == name)
    }
}

/// Explains names a reader may expect that edition 0 does not have.
pub(crate) fn absent_hint(name: &str) -> Option<&'static str> {
    Some(match name {
        "frontier" | "solve" | "witness" | "prefer" => {
            "This belongs to the v1-solver extension, which edition 0 does not include."
        }
        "rand" | "random" | "rng" => "Draws are keyed: `sample(\"key\", Uniform01(), now)`.",
        "self" => "`self` exists only in a type's `where` clause.",
        "Fact" | "Guess" | "Calibrated" | "Preference" | "Decision" => {
            "Provenance kinds appear in type contracts such as `Prob / {Fact}`. To mark a value use the lowercase function."
        }
        "Sample" | "Believe" | "Observe" | "Data" | "Scenario" | "Decide" | "Link" | "DataOf" => {
            "Effect labels appear only in a `needs { ... }` row."
        }
        "e" => "Euler's number is `EULER`.",
        "bootstrap" => {
            "Resample a history with `bootstrap_blocks(key, xs, block, count, latent)`, or one block with `bootstrap_window(key, xs, count, latent)`."
        }
        "copula" => {
            "Draw linked inputs together with `sample(key, GaussianCopula((law, law), [[1, r], [r, 1]]), latent)`."
        }
        "assert" => "The assertion is `assert_eq(actual, expected)`, at the end of a check.",
        "True" => "Write `true`.",
        "False" => "Write `false`.",
        "Float" | "Double" | "Number" | "f64" => "Real numbers have type `Real`.",
        "Boolean" => "Truth values have type `Bool`.",
        "null" | "nil" | "none" => "Missing values are `None`.",
        "print" | "println" => "Models have no output statements. Declare a `report`.",
        _ => return None,
    })
}
