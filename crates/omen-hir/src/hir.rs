//! Resolved, desugared program.
//!
//! Every name is a [`SymbolId`], [`LocalId`] or [`Builtin`]. Those indexes are
//! local to this phase. Anything that leaves the compiler uses the stable
//! strings in [`Symbol::id`], [`Root::id`] and [`Site::id`], which depend on
//! names and tree shape but never on byte offsets or trivia.

use crate::prelude::{Builtin, EffectLabel, Standing};
use omen_diag::{Code, Span};
pub use omen_syntax::ast::{CheckMode, GroupKind, UnitOp, Usage};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModuleId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SymbolId(pub u32);

/// Index into the owning [`Scope::locals`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalId(pub u32);

/// Index into the owning [`Scope::sites`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SiteId(pub u32);

#[derive(Clone, Debug)]
pub struct Program {
    pub entry: ModuleId,
    /// Dependencies come before the modules that import them.
    pub modules: Vec<Module>,
    pub symbols: Vec<Symbol>,
    /// Every declaration, dependencies first.
    pub order: Vec<SymbolId>,
    pub groups: Vec<Group>,
    /// Entry guards of every loaded module.
    pub requires: Vec<Require>,
    /// In-source fixtures from every loaded module.
    pub provides: Vec<Provide>,
    /// Reports, checks and rejects of the entry module, in source order.
    pub roots: Vec<Root>,
}

impl Program {
    pub fn symbol(&self, id: SymbolId) -> &Symbol {
        &self.symbols[id.0 as usize]
    }

    pub fn module(&self, id: ModuleId) -> &Module {
        &self.modules[id.0 as usize]
    }

    /// How a declared unit is written in types, reports and snapshots: its own
    /// name, or its stable ID when another name in the program is the same.
    pub fn unit_name(&self, id: SymbolId) -> &str {
        let symbol = self.symbol(id);
        let units = self.symbols.iter().filter(|s| s.def.kind() == SymbolKind::Unit);
        let taken = units.filter(|s| s.name == symbol.name).count() > 1;
        if taken || Builtin::lookup(&symbol.name).is_some() { &symbol.id } else { &symbol.name }
    }

    /// Finds a declaration by stable ID such as `offshore_commissioning.Outages`.
    pub fn find(&self, id: &str) -> Option<&Symbol> {
        self.symbols.iter().find(|s| s.id == id)
    }
}

#[derive(Clone, Debug)]
pub struct Module {
    /// Relative path as given in the file map.
    pub path: String,
    /// Canonical dotted stem.
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct Symbol {
    /// `module.declaration`. For `data` this is the host hook ID.
    pub id: String,
    pub name: String,
    pub module: ModuleId,
    pub public: bool,
    /// The declared name.
    pub span: Span,
    pub def: Definition,
    pub scope: Scope,
}

#[derive(Clone, Debug)]
pub enum Definition {
    /// Declared, but its body has not been lowered. Never present in a finished program.
    Pending(SymbolKind),
    Data {
        ty: Type,
    },
    Const {
        ty: Option<Type>,
        value: Expr,
        /// Index in [`Program::groups`] when a source group declares it.
        group: Option<u32>,
    },
    Alias {
        params: Vec<String>,
        ty: Type,
        predicate: Option<Predicate>,
    },
    /// `None` for a base unit, which measures something of its own.
    Unit {
        value: Option<Vec<UnitPart>>,
    },
    Struct {
        usage: Usage,
        fields: Vec<Field>,
    },
    Enum {
        variants: Vec<SymbolId>,
    },
    /// A constructor. `index` is declaration order.
    Variant {
        parent: SymbolId,
        index: u32,
        args: Vec<Type>,
    },
    Fn(Function),
    Policy(Policy),
    Sensor(Sensor),
    Credal(Credal),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolKind {
    Data,
    Const,
    Alias,
    Unit,
    Struct,
    Enum,
    Variant,
    Fn,
    Policy,
    Sensor,
    Credal,
}

impl SymbolKind {
    pub fn describe(self) -> &'static str {
        match self {
            SymbolKind::Data => "a data hook",
            SymbolKind::Const => "a constant",
            SymbolKind::Alias => "a type",
            SymbolKind::Unit => "a unit",
            SymbolKind::Struct => "a struct",
            SymbolKind::Enum => "an enum",
            SymbolKind::Variant => "a constructor",
            SymbolKind::Fn => "a function",
            SymbolKind::Policy => "a policy",
            SymbolKind::Sensor => "a sensor",
            SymbolKind::Credal => "a credal set",
        }
    }

    pub fn is_type(self) -> bool {
        matches!(self, SymbolKind::Alias | SymbolKind::Unit | SymbolKind::Struct | SymbolKind::Enum)
    }
}

impl Definition {
    pub fn kind(&self) -> SymbolKind {
        match self {
            Definition::Pending(kind) => *kind,
            Definition::Data { .. } => SymbolKind::Data,
            Definition::Const { .. } => SymbolKind::Const,
            Definition::Alias { .. } => SymbolKind::Alias,
            Definition::Unit { .. } => SymbolKind::Unit,
            Definition::Struct { .. } => SymbolKind::Struct,
            Definition::Enum { .. } => SymbolKind::Enum,
            Definition::Variant { .. } => SymbolKind::Variant,
            Definition::Fn(_) => SymbolKind::Fn,
            Definition::Policy(_) => SymbolKind::Policy,
            Definition::Sensor(_) => SymbolKind::Sensor,
            Definition::Credal(_) => SymbolKind::Credal,
        }
    }
}

/// A named set of scenario weights.
#[derive(Clone, Debug)]
pub struct Credal {
    /// Scenario enums, in the order a cell lists their variants.
    pub axes: Vec<(SymbolId, Span)>,
    pub rationale: String,
    /// Comparisons over cell weights, still as written.
    pub bounds: Vec<Expr>,
}

/// One factor of a unit written as an expression, as in `1000 * Wh / Hours`.
#[derive(Clone, Debug)]
pub struct UnitPart {
    pub op: UnitOp,
    pub kind: UnitPartKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum UnitPartKind {
    /// Exact decimal text without a unit.
    Number(String),
    Unit(TypeHead),
    /// Anything else, which is an error.
    Other,
}

/// `where` clause of a refinement, with `this` bound to `self`.
#[derive(Clone, Debug)]
pub struct Predicate {
    pub this: LocalId,
    pub value: Expr,
}

#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    pub ty: Type,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Function {
    pub stochastic: bool,
    pub params: Vec<Param>,
    pub ret: Type,
    /// Declared bound on the source kinds the body adds. `None` means inferred.
    pub introduces: Option<Vec<Standing>>,
    /// Declared bound on the effect row. `None` means inferred.
    pub needs: Option<Vec<Effect>>,
    /// Namespace of draw addresses in this body: the module path, followed by
    /// `::name` for a `stochastic fn`.
    pub draw_namespace: String,
    pub body: Expr,
}

#[derive(Clone, Debug)]
pub struct Policy {
    pub param: Param,
    pub ret: Type,
    pub draw_namespace: String,
    pub body: Expr,
}

/// A named, reviewed disclosure of one hidden input.
#[derive(Clone, Debug)]
pub struct Sensor {
    pub param: Param,
    pub ret: Type,
    pub rationale: String,
    /// The law of the observation, given the hidden input.
    pub body: Expr,
}

/// `facts "citation" { ... }` and its siblings.
#[derive(Clone, Debug)]
pub struct Group {
    pub kind: GroupKind,
    pub text: String,
    pub module: ModuleId,
    pub text_span: Span,
}

/// `require condition;`.
#[derive(Clone, Debug)]
pub struct Require {
    pub module: ModuleId,
    pub value: Expr,
    pub scope: Scope,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub local: LocalId,
    pub ty: Type,
}

/// One label in a `needs` row.
#[derive(Clone, Debug)]
pub struct Effect {
    pub label: EffectLabel,
    /// The hook, enum, policy or function that the label is about.
    pub index: Option<SymbolId>,
    pub span: Span,
}

/// `provide hook = value`: a deterministic fixture under the root snapshot handler.
#[derive(Clone, Debug)]
pub struct Provide {
    pub hook: SymbolId,
    pub module: ModuleId,
    pub value: Expr,
    pub scope: Scope,
    pub span: Span,
}

/// An independent query. Nothing outside roots is ever executed.
#[derive(Clone, Debug)]
pub struct Root {
    /// `report:module.name`, `check:module.name`, or `reject:module.N` for the
    /// Nth anonymous reject block.
    pub id: String,
    pub module: ModuleId,
    pub kind: RootKind,
    pub value: Expr,
    pub scope: Scope,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootKind {
    /// `xray` is set when the file requests a graph of this report.
    Report {
        xray: bool,
    },
    Check(CheckMode),
    /// `satisfied` is set when name resolution already produced exactly the
    /// expected error. Otherwise a later phase must.
    Reject {
        code: Code,
        satisfied: bool,
    },
}

/// Locals and sites of one declaration or root.
#[derive(Clone, Debug, Default)]
pub struct Scope {
    pub locals: Vec<Local>,
    pub sites: Vec<Site>,
}

impl Scope {
    pub fn local(&self, id: LocalId) -> &Local {
        &self.locals[id.0 as usize]
    }

    pub fn site(&self, id: SiteId) -> &Site {
        &self.sites[id.0 as usize]
    }
}

#[derive(Clone, Debug)]
pub struct Local {
    pub name: String,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Site {
    /// Owner, `#`, then the normalized path of named bindings and child roles.
    pub id: String,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Type {
    pub head: TypeHead,
    pub args: Vec<TypeArg>,
    pub units: Vec<(UnitOp, TypeHead)>,
    pub epoch: Option<Box<Expr>>,
    pub standing: Option<Vec<Standing>>,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeHead {
    Builtin(Builtin),
    /// A struct, enum, unit or alias.
    Symbol(SymbolId),
    /// A parameter of the enclosing alias.
    Param(u32),
    /// Already reported.
    Error,
}

#[derive(Clone, Debug)]
pub enum TypeArg {
    Type(Type),
    Nat(String),
    /// `1/Year`.
    Reciprocal(Vec<(UnitOp, TypeHead)>),
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub site: SiteId,
    pub span: Span,
}

impl Expr {
    /// Direct subexpressions in evaluation order, without written types.
    pub fn children(&self) -> Vec<&Expr> {
        use ExprKind::*;
        match &self.kind {
            Unit
            | Bool(_)
            | Number { .. }
            | Str(_)
            | Local(_)
            | Symbol(_)
            | Builtin(_)
            | ReadData(_)
            | CheckedNarrow(_)
            | Convert(_)
            | Hole
            | Error => Vec::new(),
            Field { base, .. } => vec![base],
            Call { callee, args } => std::iter::once(&**callee).chain(args).collect(),
            Perform { args, .. } | Handle { args, .. } | Prim { args, .. } => args.iter().collect(),
            Decide { epoch, view, .. } => vec![epoch, view],
            Update { prior, log, likelihood, variance } => {
                let mut all = vec![&**prior, &**log, &**likelihood];
                all.extend(variance.as_deref());
                all
            }
            Belief { value, epoch } => vec![value, epoch],
            Case { scrutinee, arms, .. } => {
                std::iter::once(&**scrutinee).chain(arms.iter().map(|a| &a.body)).collect()
            }
            Block { lets, result } => {
                lets.iter().map(|l| &l.value).chain(std::iter::once(&**result)).collect()
            }
            Lambda { body, .. } => vec![body],
            Tuple(items) | List(items) => items.iter().collect(),
            Record { fields, .. } => fields.iter().map(|(_, e)| e).collect(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum ExprKind {
    Unit,
    Bool(bool),
    /// Exact decimal text. `unit` is the contiguous suffix.
    Number {
        text: String,
        unit: Option<TypeHead>,
    },
    Str(String),
    Local(LocalId),
    /// A constant, function, policy, constructor or type.
    Symbol(SymbolId),
    Builtin(Builtin),
    /// Reads a data hook: `perform Data<h>.read(())`.
    ReadData(SymbolId),
    /// `T.check`, the checked narrowing of a refinement.
    CheckedNarrow(TypeHead),
    /// `convert(_, U)`, which is only ever called.
    Convert(Vec<UnitPart>),
    Field {
        base: Box<Expr>,
        name: String,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    /// A built-in effect operation such as `sample` or `shadow`.
    Perform {
        op: Builtin,
        args: Vec<Expr>,
    },
    /// A built-in handler. [`Builtin::suspends`] tells which arguments are unevaluated.
    Handle {
        handler: Builtin,
        args: Vec<Expr>,
    },
    /// The act site of `policy` at `epoch`.
    Decide {
        epoch: Box<Expr>,
        policy: SymbolId,
        view: Box<Expr>,
    },
    /// `handle Learn(likelihood) in perform Believe.fit(prior, log)`.
    Update {
        prior: Box<Expr>,
        log: Box<Expr>,
        likelihood: Box<Expr>,
        /// The known variance in `using Normal(r)`.
        variance: Option<Box<Expr>>,
    },
    Belief {
        value: Box<Expr>,
        epoch: Box<Expr>,
    },
    Prim {
        op: Prim,
        args: Vec<Expr>,
    },
    /// `if`, `match`, `&&` and `||`. The scrutinee is evaluated once.
    Case {
        scrutinee: Box<Expr>,
        arms: Vec<Arm>,
        origin: CaseOrigin,
    },
    Block {
        lets: Vec<Let>,
        result: Box<Expr>,
    },
    Lambda {
        params: Vec<LocalId>,
        body: Box<Expr>,
    },
    Tuple(Vec<Expr>),
    List(Vec<Expr>),
    Record {
        ty: SymbolId,
        fields: Vec<(String, Expr)>,
        /// The result of a block that takes `base` apart in `T { ..base, .. }`.
        update: bool,
    },
    /// `?`. Its type, timing and other limits come from its place.
    Hole,
    /// Already reported.
    Error,
}

/// Strict primitive operators. Lazy `&&` and `||` lower to [`ExprKind::Case`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Prim {
    Not,
    Neg,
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
    /// `list[index]`, proved to be inside the list.
    Index,
    /// `count, size`. The numbers from 0 of the blocks that cover `count` items.
    Blocks,
    /// `lists, count`. The first `count` items of the lists laid end to end.
    Joined,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaseOrigin {
    If,
    Match,
    And,
    Or,
}

#[derive(Clone, Debug)]
pub struct Arm {
    pub pattern: Pattern,
    pub body: Expr,
}

#[derive(Clone, Debug)]
pub struct Let {
    pub pattern: Pattern,
    pub ty: Option<Type>,
    pub value: Expr,
}

#[derive(Clone, Debug)]
pub struct Pattern {
    pub kind: PatternKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum PatternKind {
    Wildcard,
    Bind(LocalId),
    Unit,
    Tuple(Vec<Pattern>),
    /// Only from desugared branches.
    Bool(bool),
    Variant {
        variant: SymbolId,
        args: Vec<Pattern>,
    },
    /// `Some`, `None`, `Reached`, `Pending` or a weekday.
    BuiltinVariant {
        variant: Builtin,
        args: Vec<Pattern>,
    },
    Record {
        ty: SymbolId,
        fields: Vec<(String, LocalId)>,
    },
    /// Already reported.
    Error,
}
