//! Surface syntax tree. Every node carries the byte span it was parsed from.
//!
//! Parentheses are explicit nodes, so the tree mirrors what was written and
//! printing never has to reason about precedence.

use omen_diag::Span;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct File {
    pub items: Vec<Item>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Ident {
    pub name: String,
    pub span: Span,
}

/// A maximal dotted name. Name resolution separates qualifiers from fields.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Path {
    pub segments: Vec<Ident>,
    pub span: Span,
}

impl Path {
    pub fn text(&self) -> String {
        self.segments.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(".")
    }

    pub fn last(&self) -> &Ident {
        self.segments.last().expect("paths are nonempty")
    }

    pub fn is_upper(&self) -> bool {
        is_upper(&self.last().name)
    }
}

/// Uppercase starts a type, constructor or policy.
pub fn is_upper(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_uppercase())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StrLit {
    /// Decoded contents.
    pub value: String,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Number {
    /// Decimal digits exactly as written, without the unit.
    pub text: String,
    /// `USD`, or `energy.MWh` for a unit of an imported module.
    pub unit: Option<Path>,
    pub span: Span,
}

impl Number {
    pub fn is_integral(&self) -> bool {
        !self.text.contains('.')
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Item {
    pub public: bool,
    pub kind: ItemKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum ItemKind {
    Import {
        path: StrLit,
        alias: Ident,
    },
    Data {
        name: Ident,
        ty: Type,
    },
    Let {
        name: Ident,
        ty: Option<Type>,
        value: Expr,
    },
    Type {
        name: Ident,
        params: Vec<Ident>,
        ty: Type,
        predicate: Option<Expr>,
    },
    /// `unit Seat;`, `unit kWh = 1000 * Wh;` or `unit Speed = Meter / Hours;`.
    Unit {
        name: Ident,
        value: Option<Expr>,
    },
    Struct {
        usage: Usage,
        name: Ident,
        fields: Vec<Field>,
    },
    Enum {
        name: Ident,
        variants: Vec<Variant>,
    },
    Fn(FnDecl),
    Policy {
        name: Ident,
        param: Field,
        ret: Type,
        body: Block,
    },
    /// `facts "citation" { let ...; }` and its siblings. Each declaration is a
    /// module constant whose whole value carries the group's standing.
    Group {
        standing: GroupKind,
        text: StrLit,
        lets: Vec<GroupLet>,
    },
    /// A named, reviewed disclosure of one hidden input.
    Sensor {
        name: Ident,
        param: Field,
        ret: Type,
        rationale: StrLit,
        body: Block,
    },
    /// `credal Name(Axis) because "why" { bound, ... }`: a set of scenario weights.
    Credal {
        name: Ident,
        axes: Vec<Path>,
        rationale: StrLit,
        bounds: Vec<Expr>,
    },
    /// `require now <= date("...");`, checked before anything runs.
    Require {
        condition: Expr,
    },
    Provide {
        hook: Path,
        value: Expr,
    },
    Report {
        name: Ident,
        value: Expr,
    },
    Xray {
        report: Ident,
    },
    Check {
        mode: CheckMode,
        name: Ident,
        body: Block,
    },
    Reject {
        code: StrLit,
        body: Block,
    },
}

impl ItemKind {
    /// Short description such as "fn payoff" for diagnostics.
    pub fn describe(&self) -> String {
        match self {
            ItemKind::Import { path, .. } => format!("import {:?}", path.value),
            ItemKind::Data { name, .. } => format!("data {}", name.name),
            ItemKind::Let { name, .. } => format!("let {}", name.name),
            ItemKind::Type { name, .. } => format!("type {}", name.name),
            ItemKind::Unit { name, .. } => format!("unit {}", name.name),
            ItemKind::Struct { name, .. } => format!("struct {}", name.name),
            ItemKind::Enum { name, .. } => format!("enum {}", name.name),
            ItemKind::Fn(f) => format!("fn {}", f.name.name),
            ItemKind::Policy { name, .. } => format!("policy {}", name.name),
            ItemKind::Group { standing, text, .. } => {
                format!("{} {:?}", standing.as_str(), text.value)
            }
            ItemKind::Sensor { name, .. } => format!("sensor {}", name.name),
            ItemKind::Credal { name, .. } => format!("credal {}", name.name),
            ItemKind::Require { .. } => "require".into(),
            ItemKind::Provide { hook, .. } => format!("provide {}", hook.text()),
            ItemKind::Report { name, .. } => format!("report {}", name.name),
            ItemKind::Xray { report } => format!("xray {}", report.name),
            ItemKind::Check { mode, name, .. } => format!("check {} {}", mode.as_str(), name.name),
            ItemKind::Reject { code, .. } => format!("reject {:?}", code.value),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Usage {
    Unrestricted,
    Affine,
    Linear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum GroupKind {
    Facts,
    Guesses,
    Preferences,
}

impl GroupKind {
    pub fn as_str(self) -> &'static str {
        match self {
            GroupKind::Facts => "facts",
            GroupKind::Guesses => "guesses",
            GroupKind::Preferences => "preferences",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GroupLet {
    pub public: bool,
    pub name: Ident,
    pub ty: Option<Type>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum CheckMode {
    Exact,
    Always,
    Possible,
    Estimate,
}

impl CheckMode {
    pub const ALL: [CheckMode; 4] =
        [CheckMode::Exact, CheckMode::Always, CheckMode::Possible, CheckMode::Estimate];

    pub fn as_str(self) -> &'static str {
        match self {
            CheckMode::Exact => "exact",
            CheckMode::Always => "always",
            CheckMode::Possible => "possible",
            CheckMode::Estimate => "estimate",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FnDecl {
    pub stochastic: bool,
    pub name: Ident,
    pub params: Vec<Field>,
    pub ret: Type,
    /// Provenance kinds the body may supply itself. `None` when omitted.
    pub introduces: Option<Vec<Ident>>,
    /// `None` when omitted, so the row is inferred. `needs {}` is an empty bound.
    pub needs: Option<Vec<Type>>,
    pub body: Block,
}

/// `name: Type` in a parameter list or struct.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Field {
    pub name: Ident,
    pub ty: Type,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Variant {
    pub name: Ident,
    pub args: Vec<Type>,
    pub span: Span,
}

/// `Path<args> * U / V @ epoch / {Standing}`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Type {
    pub path: Path,
    pub args: Vec<TypeArg>,
    pub units: Vec<UnitFactor>,
    pub epoch: Option<Box<Expr>>,
    pub standing: Option<Vec<Ident>>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UnitFactor {
    pub op: UnitOp,
    pub path: Path,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum UnitOp {
    Mul,
    Div,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum TypeArg {
    Type(Type),
    /// A natural number index such as the year in `RealUSD<2026>`.
    Nat(Number),
    /// `1/Year` and longer quotients starting from one.
    Reciprocal {
        one: Number,
        units: Vec<UnitFactor>,
        span: Span,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Block {
    pub lets: Vec<Let>,
    pub result: Box<Expr>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Let {
    pub pattern: Pattern,
    pub ty: Option<Type>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Pattern {
    pub kind: PatternKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum PatternKind {
    Wildcard,
    /// `()`.
    Unit,
    /// Grouping. Kept so that formatting preserves what was written.
    Paren(Box<Pattern>),
    /// `(a, b)`, or `(a,)` for one element.
    Tuple(Vec<Pattern>),
    Bind(Ident),
    /// A constructor with zero or more payload patterns.
    Ctor {
        path: Path,
        args: Vec<Pattern>,
    },
    /// `Lot { shares, basis }` binds each named field.
    Record {
        path: Path,
        fields: Vec<Ident>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
    /// Height of this subtree. Bounded by [`crate::MAX_DEPTH`] so later phases may recurse.
    #[serde(skip)]
    pub depth: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum ExprKind {
    Path(Path),
    Number(Number),
    Str(StrLit),
    Bool(bool),
    Unit,
    Paren(Box<Expr>),
    /// At least one element. `(x,)` is a tuple of one, `(x)` is grouping.
    Tuple(Vec<Expr>),
    List(Vec<Expr>),
    /// `Fund { cash: 1.USD }`, or `Fund { ..base, cash: 1.USD }` to change some
    /// fields of `base`.
    Record {
        path: Path,
        base: Option<Box<Expr>>,
        fields: Vec<FieldInit>,
    },
    Block(Block),
    /// A parameter named `_` fills its slot and binds nothing.
    Lambda {
        params: Vec<Ident>,
        body: Box<Expr>,
    },
    If {
        cond: Box<Expr>,
        then_block: Block,
        else_block: Block,
    },
    Match {
        scrutinee: Box<Expr>,
        arms: Vec<Arm>,
    },
    /// `decide @ epoch Policy(view)`.
    Decide {
        epoch: Box<Expr>,
        policy: Path,
        view: Box<Expr>,
    },
    /// `update prior from log using likelihood`. Only `Normal` takes a known variance.
    Update {
        prior: Path,
        log: Path,
        likelihood: Path,
        variance: Option<Box<Expr>>,
    },
    /// `belief(value | @epoch)`.
    Belief {
        value: Box<Expr>,
        epoch: Box<Expr>,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    /// `base[index]`.
    Index {
        base: Box<Expr>,
        index: Box<Expr>,
    },
    Field {
        base: Box<Expr>,
        name: Ident,
    },
    Unary {
        op: UnaryOp,
        operand: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        op_span: Span,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    /// `?`, an expression still to be written.
    Hole,
    /// Placeholder for text that did not parse. Always accompanied by a diagnostic.
    Error,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FieldInit {
    pub name: Ident,
    pub value: Expr,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Arm {
    pub pattern: Pattern,
    pub body: Expr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum UnaryOp {
    Not,
    Neg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum BinaryOp {
    Mul,
    Div,
    Add,
    Sub,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    And,
    Or,
}

impl BinaryOp {
    /// Larger binds tighter.
    pub fn precedence(self) -> u8 {
        use BinaryOp::*;
        match self {
            Or => 1,
            And => 2,
            Lt | Le | Gt | Ge | Eq | Ne => 3,
            Add | Sub => 4,
            Mul | Div => 5,
        }
    }

    pub fn is_comparison(self) -> bool {
        self.precedence() == 3
    }
}

impl Expr {
    pub fn new(kind: ExprKind, span: Span) -> Self {
        let depth = 1 + kind.child_depth();
        Expr { kind, span, depth }
    }

    /// The expression inside any number of grouping parentheses.
    pub fn unparen(&self) -> &Expr {
        let mut expr = self;
        while let ExprKind::Paren(inner) = &expr.kind {
            expr = inner;
        }
        expr
    }
}

impl Block {
    pub fn depth(&self) -> u32 {
        self.lets.iter().map(|l| l.value.depth).max().unwrap_or(0).max(self.result.depth)
    }
}

impl ExprKind {
    fn child_depth(&self) -> u32 {
        use ExprKind::*;
        let list = |items: &[Expr]| items.iter().map(|e| e.depth).max().unwrap_or(0);
        match self {
            Path(_) | Number(_) | Str(_) | Bool(_) | Unit | Hole | Error => 0,
            Update { variance, .. } => variance.as_ref().map_or(0, |v| v.depth),
            Paren(e)
            | Lambda { body: e, .. }
            | Field { base: e, .. }
            | Unary { operand: e, .. } => e.depth,
            Tuple(items) | List(items) => list(items),
            Record { base, fields, .. } => {
                let base = base.as_ref().map_or(0, |b| b.depth);
                fields.iter().map(|f| f.value.depth).max().unwrap_or(0).max(base)
            }
            Block(b) => b.depth(),
            If { cond, then_block, else_block } => {
                cond.depth.max(then_block.depth()).max(else_block.depth())
            }
            Match { scrutinee, arms } => {
                arms.iter().map(|a| a.body.depth).max().unwrap_or(0).max(scrutinee.depth)
            }
            Decide { epoch: a, view: b, .. }
            | Index { base: a, index: b }
            | Belief { value: a, epoch: b }
            | Binary { lhs: a, rhs: b, .. } => a.depth.max(b.depth),
            Call { callee, args } => callee.depth.max(list(args)),
        }
    }
}
