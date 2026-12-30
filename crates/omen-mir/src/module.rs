//! The portable program format.
//!
//! A [`Module`] is self-contained: a virtual machine needs nothing else. It
//! refers to its own tables by index, and carries the stable names behind them
//! for draw addresses, provenance and reports. Code is a stack machine with
//! forward jumps only, so every body terminates in one pass. Loops and replayed
//! models are separate [`Code`] blocks named by the instruction that runs them.

use omen_types::Rational;
use serde::{Deserialize, Serialize};

/// Changes whenever the meaning or encoding of a module does.
pub const FORMAT: u32 = 3;

macro_rules! index {
    ($($(#[$doc:meta])* $name:ident),*) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        pub struct $name(pub u32);

        impl $name {
            pub fn index(self) -> usize {
                self.0 as usize
            }
        }
    )*};
}

index!(
    /// Index in [`Module::codes`]. Code refers only to smaller indexes.
    CodeId,
    TypeId,
    ConstId,
    PolicyId,
    SensorId,
    HookId,
    AxisId,
    LatentId,
    ComparisonId,
    SourceId,
    CredalId,
    SiteId,
    /// A local of the current code.
    Slot
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Module {
    pub format: u32,
    pub types: Vec<Type>,
    pub constants: Vec<Value>,
    pub codes: Vec<Code>,
    pub policies: Vec<Policy>,
    pub sensors: Vec<Sensor>,
    pub hooks: Vec<Hook>,
    pub axes: Vec<Axis>,
    pub latents: Vec<Latent>,
    pub comparisons: Vec<Comparison>,
    pub credals: Vec<Credal>,
    /// The provenance ledger.
    pub sources: Vec<Source>,
    /// Stable IDs of effects, handlers and fits.
    pub sites: Vec<String>,
    /// Key type of each draw site, and `None` for every other site. Values do
    /// not carry the name of their enum, which a draw address includes.
    pub keys: Vec<Option<TypeId>>,
    /// Conditions on the run date, each a code that returns `Bool`.
    pub guards: Vec<CodeId>,
    pub roots: Vec<Root>,
}

/// How often a value may be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Use {
    Free,
    /// At most once.
    Affine,
    /// Exactly once.
    Linear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Domain {
    Int,
    Rat,
    Real,
    /// Exact under an exact root and binary64 otherwise.
    Open,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Type {
    /// Canonical text, as in host schemas.
    pub schema: String,
    pub usage: Use,
    pub layout: Layout,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    Unit,
    Bool,
    Int,
    Str,
    Date,
    Weekday,
    Event,
    Number(Domain),
    Prob(Domain),
    /// `predicate` takes a base value and returns `Bool`.
    Refined {
        base: TypeId,
        predicate: CodeId,
    },
    List(TypeId),
    Map(TypeId, TypeId),
    Vec(TypeId, u32),
    Simplex(u32),
    Option(TypeId),
    By(TypeId, TypeId),
    Dist(TypeId),
    Series(TypeId),
    /// One visible version from a series.
    Record(TypeId),
    Tuple(Vec<TypeId>),
    Struct {
        name: String,
        fields: Vec<(String, TypeId)>,
    },
    Enum {
        name: String,
        variants: Vec<(String, Vec<TypeId>)>,
    },
    /// Readable fields of a resource, in the layout of its struct.
    Peek(TypeId),
    Strata(AxisId, TypeId),
    Study(PolicyId),
    Table(PolicyId),
    /// One result per candidate.
    ByPolicy(PolicyId, TypeId),
}

/// A constant. Integers and quantities are both numbers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Value {
    Unit,
    Bool(bool),
    Number(Rational),
    /// Days since 1970-01-01.
    Date(i64),
    Str(String),
    /// Declaration index and payload, for every sum.
    Variant(u32, Vec<Value>),
    /// Structs and tuples.
    Product(Vec<Value>),
    List(Vec<Value>),
    Law(Law, Vec<Value>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Code {
    /// Qualified declaration, or the site of a block.
    pub name: String,
    /// Prefix of every draw address made here.
    pub namespace: String,
    /// Parameters fill the first slots.
    pub params: u32,
    /// Slots filled from the enclosing code when a block starts.
    pub captures: Vec<Capture>,
    pub slots: Vec<Use>,
    /// `None` for checks, which end in assertions.
    pub result: Option<Use>,
    /// Deepest operand stack.
    pub stack: u32,
    pub ops: Vec<Op>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capture {
    pub outer: Slot,
    pub inner: Slot,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    /// Nominal identity, stable across imports.
    pub id: String,
    /// The procedure as written.
    pub natural: CodeId,
    pub view: TypeId,
    pub action: TypeId,
    pub source: SourceId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sensor {
    pub id: String,
    pub rationale: String,
    /// Maps the hidden input to a law.
    pub kernel: CodeId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hook {
    pub id: String,
    pub ty: TypeId,
    pub source: SourceId,
    /// In-source fixture.
    pub fixture: Option<ConstId>,
}

/// A scenario enum. Its members have no weights.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Axis {
    pub id: String,
    pub members: Vec<String>,
}

/// A constant that names one hidden draw per world, keyed by its ID.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Latent {
    pub id: String,
    pub law: CodeId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// Stable ledger ID.
    pub id: String,
    pub kind: SourceKind,
    pub detail: String,
    pub n: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceKind {
    Fact,
    Calibrated,
    Guess,
    Preference,
    Decision,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theory {
    Cdt,
    Edt,
    Fdt,
}

/// The intervention half of `under`: which outcome laws to build.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comparison {
    pub site: SiteId,
    pub theory: Theory,
    pub policy: PolicyId,
    pub search: Search,
    /// The closed model, replayed for every world and candidate.
    pub model: CodeId,
    /// Type of the model's outcome.
    pub outcome: TypeId,
    /// Sites in the model where the policy acts. At most one runs per world.
    pub acts: Vec<SiteId>,
    /// Sites in the model that read the linked policy.
    pub shadows: Vec<SiteId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Search {
    /// Every function from views to actions, in declaration order.
    Tables,
    /// A listed parameter set. `candidate` takes a parameter and a view.
    Grid { candidate: CodeId, param: TypeId },
}

/// A named set of scenario weights, used by `EAdmissible`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Credal {
    pub id: String,
    /// Axes in declared order. A cell picks one member of each, and the last
    /// axis varies fastest.
    pub axes: Vec<AxisId>,
    /// Bounds that hold together, besides nonnegative weights summing to one.
    pub bounds: Vec<Bound>,
    pub source: SourceId,
}

/// `coefficients . weights + constant >= 0`, or `== 0`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bound {
    /// One per cell.
    pub coefficients: Vec<Rational>,
    pub constant: Rational,
    pub equal: bool,
}

/// The scoring half of `under`: how to order those laws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rank {
    ExpectedUtility,
    /// Takes the tail share from the stack.
    CVaR,
    Maximin,
    MinimaxRegret,
    /// Over every scenario weighting, or those of a credal set.
    EAdmissible(Option<CredalId>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Root {
    pub id: String,
    pub kind: RootKind,
    pub code: CodeId,
    /// Result type of a report.
    pub result: Option<TypeId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RootKind {
    Report,
    Exact,
    Always,
    Possible,
    Estimate,
}

/// Laws and range descriptors, by constructor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Law {
    Bernoulli,
    Categorical,
    Beta,
    Uniform01,
    UniformInt,
    Normal,
    Gamma,
    Poisson,
    Uniform,
    LogNormal90,
    /// `list, count`. A start of `count` consecutive items, each as likely. The
    /// list is part of the law, so one address never serves two histories.
    WindowStart,
    /// `laws, correlations`. A tuple with these marginal laws, whose normal
    /// scores have these correlations.
    GaussianCopula,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Binary {
    Add,
    Sub,
    Mul,
    Div,
    Max,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    Min,
    /// The second operand is the exponent.
    Pow,
}

/// Functions of their operands alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pure {
    /// Shift a date by days, which must be integral.
    DateAdd,
    DateSub,
    DateDiff,
    /// Structural equality of first-order values.
    Same,
    Differs,
    /// Date order.
    Before,
    NotAfter,
    LaterDate,
    AfterTax,
    Weekdays,
    By,
    Reached,
    AsOfCut,
    Simplex,
    Mean,
    Best,
    ScoreOf,
    ValueOfWaiting,
    Exp,
    Ln,
    Sqrt,
    NormalCdf,
    NormalIcdf,
    Abs,
    Floor,
    Ceil,
    /// Ties go away from zero.
    Round,
    /// Requires an integer in the range of `Int`.
    ToInt,
    Sum,
    Len,
    Year,
    Month,
    Day,
    Weekday,
    /// First days of the months in a date range.
    Months,
    Concat,
    /// `list, index`. An option.
    Get,
    /// `list, index`. Fails outside the list.
    At,
    /// `list, start, count`. Fails unless all of it is inside the list.
    Window,
    /// `list`. A law over its positions.
    UniformIndex,
    /// `list, weights`. A law over its positions.
    WeightedIndex,
    /// `count, size`. The numbers from 0 of the blocks of `size` items that
    /// cover `count` of them. Fails unless `0 < size <= count`.
    Blocks,
    /// `lists, count`. The first `count` items of the lists laid end to end.
    Joined,
}

impl Pure {
    pub fn operands(self) -> u32 {
        match self {
            Pure::Weekdays | Pure::Window => 3,
            Pure::Reached | Pure::Simplex => 1,
            Pure::Mean | Pure::Best | Pure::ScoreOf => 1,
            Pure::Exp | Pure::Ln | Pure::Sqrt | Pure::NormalCdf | Pure::NormalIcdf => 1,
            Pure::Abs | Pure::Floor | Pure::Ceil | Pure::Round | Pure::ToInt => 1,
            Pure::Sum | Pure::Len | Pure::UniformIndex => 1,
            Pure::Year | Pure::Month | Pure::Day | Pure::Weekday => 1,
            _ => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Timing {
    /// Public from the date on the stack.
    At,
    /// Happens on the date on the stack and stays hidden.
    HiddenAt,
    /// Undated and hidden. Takes nothing.
    Latent,
}

/// Results computed over all worlds of a model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reducer {
    Expected,
    Probability,
    /// Share of worlds that end `Pending`.
    Never,
    /// Of a pair.
    Correlation,
    /// Weighted population variance.
    Variance,
    Stddev,
}

/// One instruction. Operands are listed bottom to top.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
    // ---- values ----
    Const(ConstId),
    Now,
    Pi,
    Euler,
    /// Reads a reusable local.
    Copy(Slot),
    /// Takes a resource out of its local.
    Move(Slot),
    Store(Slot),
    /// Discards a value that is not a linear resource.
    Drop,
    /// Readable fields of the resource in a local, which keeps it.
    Peek(Slot),
    Field(u32),
    /// Builds a struct or tuple. A resource struct starts a new resource even
    /// when its fields are plain.
    Product {
        count: u32,
        usage: Use,
    },
    List(u32),
    Variant {
        tag: u32,
        count: u32,
    },
    /// Takes a product or sum apart. The last part ends on top.
    Unpack(Vec<Use>),
    /// Compares the tag at a path inside a local, without consuming it.
    Test {
        slot: Slot,
        path: Vec<u32>,
        tag: u32,
    },
    /// Continues later in this code.
    Jump(u32),
    JumpUnless(u32),
    /// Runs a function or reads a constant.
    Call(CodeId),
    Not,
    Negate(Domain),
    Binary(Binary, Domain),
    Pure(Pure),
    Law(Law, u32),
    Event(Timing),
    /// `T.check`: `Some(x)` if the value satisfies the type.
    Narrow(TypeId),
    /// Attaches a ledger entry to the value on top.
    Mark(SourceId),
    /// `list, start`. The step takes the accumulator and an item.
    Fold(CodeId),
    /// `grid`. Whether results rise strictly along it.
    Monotone(CodeId),
    // ---- effects ----
    Data(HookId),
    /// `key, law, event`.
    Sample(SiteId),
    /// `key, law`.
    Believe(SiteId),
    /// `key, start, day, persistence`.
    Ar1(SiteId),
    /// `key, hidden input, release`.
    Measure(SensorId, SiteId),
    Latent(LatentId),
    Scenario(AxisId, SiteId),
    /// `weight`. Leaves `Unit`.
    Observe(SiteId),
    /// `day, view`.
    Act(PolicyId, SiteId),
    /// `view`.
    Shadow(PolicyId, SiteId),
    /// `prior, log`, and a variance for `Normal`.
    Update(Law, SiteId),
    // ---- handlers ----
    Reduce(Reducer, CodeId, SiteId),
    /// `day`. The law of a block's result given what is public by then.
    Belief(CodeId, SiteId),
    Stratify(AxisId, CodeId, SiteId),
    /// `weights`.
    Prior(AxisId, CodeId, SiteId),
    Natural(PolicyId, CodeId),
    Oracle(CodeId, SiteId),
    /// Leaves one outcome law per candidate and scenario. A grid takes its
    /// parameter list from the stack.
    Compare(ComparisonId),
    /// `laws`, above the tail share for CVaR.
    Rank(Rank),
    // ---- assertions, which end a check ----
    Assert,
    AssertEq(ConstId),
    /// `actual`, then each operand that is not a constant.
    AssertWithin {
        target: Option<ConstId>,
        tolerance: Option<ConstId>,
    },
    /// The premise of `when` is false.
    Vacuous,
    // Later additions go last. The place of an instruction is part of every
    // digest, and so of every replay token.
    /// `list, start`. The state after each item, as a list.
    Scan(CodeId),
    /// `list`. The result for each item, as a list.
    Map(CodeId),
    /// Suspends the model of a comparison, for a report to run once per
    /// candidate. Takes what `Compare` takes and is never followed by a rank.
    ByPolicy(ComparisonId),
}

impl Op {
    /// The effect, handler or fit site this instruction implements.
    pub fn site(&self) -> Option<SiteId> {
        Some(match self {
            Op::Sample(s) | Op::Believe(s) | Op::Ar1(s) | Op::Observe(s) => *s,
            Op::Measure(_, s) | Op::Scenario(_, s) | Op::Act(_, s) | Op::Shadow(_, s) => *s,
            Op::Update(_, s) | Op::Belief(_, s) | Op::Oracle(_, s) => *s,
            Op::Reduce(_, _, s) | Op::Stratify(_, _, s) | Op::Prior(_, _, s) => *s,
            _ => return None,
        })
    }

    /// The block this instruction runs, and how many values it passes.
    pub fn block(&self) -> Option<(CodeId, u32)> {
        Some(match self {
            Op::Fold(code) | Op::Scan(code) => (*code, 2),
            Op::Map(code) | Op::Monotone(code) => (*code, 1),
            Op::Reduce(_, code, _) | Op::Belief(code, _) | Op::Oracle(code, _) => (*code, 0),
            Op::Stratify(_, code, _) | Op::Prior(_, code, _) | Op::Natural(_, code) => (*code, 0),
            _ => return None,
        })
    }
}

impl Module {
    /// Compact binary form.
    pub fn encode(&self) -> Vec<u8> {
        postcard::to_allocvec(self).expect("a module holds only plain data")
    }

    /// Reads and verifies a module. Never trust one that skipped this.
    pub fn decode(bytes: &[u8]) -> Result<Module, Vec<String>> {
        let (module, rest): (Module, _) =
            postcard::take_from_bytes(bytes).map_err(|e| vec![format!("malformed module: {e}")])?;
        if !rest.is_empty() {
            return Err(vec!["trailing bytes after the module".into()]);
        }
        crate::verify::module(&module)?;
        Ok(module)
    }

    /// Identity of the program, independent of comments and layout.
    pub fn digest(&self) -> String {
        blake3::hash(&self.encode()).to_hex().to_string()
    }
}
