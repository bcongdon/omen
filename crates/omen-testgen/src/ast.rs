//! The generator's own typed syntax tree and its printer. Every node carries its
//! type, which is all the shrinker needs to know.

use crate::rat::Rat;
use std::collections::BTreeSet;
use std::fmt::Write;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ty {
    Unit,
    Bool,
    Int,
    Rat,
    Usd,
    Share,
    /// `unit Case = 12 * Share;`.
    Case,
    /// `USD/Share`.
    Price,
    Color,
    Act,
    Opt(Box<Ty>),
    Tup(Vec<Ty>),
    /// `struct Rec { flag: Bool, cash: USD }`.
    Rec,
    /// A list whose length the checker knows. A signature shows only the item.
    List(Box<Ty>, usize),
}

pub const COLORS: [&str; 3] = ["Red", "Green", "Blue"];
pub const ACTS: [&str; 3] = ["A0", "A1", "A2"];
pub const AXES: [(&str, [&str; 3]); 2] = [("Ax0", ["P0", "Q0", "R0"]), ("Ax1", ["P1", "Q1", "R1"])];

impl Ty {
    pub fn print(&self) -> String {
        match self {
            Ty::Unit => "Unit".into(),
            Ty::Bool => "Bool".into(),
            Ty::Int => "Int".into(),
            Ty::Rat => "Rat".into(),
            Ty::Usd => "USD".into(),
            Ty::Share => "Share".into(),
            Ty::Case => "Case".into(),
            Ty::Price => "USD/Share".into(),
            Ty::Color => "Color".into(),
            Ty::Act => "Act".into(),
            Ty::Opt(a) => format!("Option<{}>", a.print()),
            Ty::Tup(items) => {
                let items: Vec<_> = items.iter().map(Ty::print).collect();
                format!("({})", items.join(", "))
            }
            Ty::Rec => "Rec".into(),
            Ty::List(a, _) => format!("List<{}>", a.print()),
        }
    }

    /// The smallest closed value.
    pub fn least(&self) -> Expr {
        let kind = match self {
            Ty::Unit => Kind::Unit,
            Ty::Bool => Kind::Bool(false),
            Ty::Int | Ty::Rat | Ty::Usd | Ty::Share | Ty::Case | Ty::Price => Kind::Small(0),
            Ty::Color => Kind::Variant(COLORS[0]),
            Ty::Act => Kind::Variant(ACTS[0]),
            Ty::Opt(_) => Kind::None,
            Ty::Tup(items) => Kind::Tup(items.iter().map(Ty::least).collect()),
            Ty::Rec => Kind::Rec(Box::new(Ty::Bool.least()), Box::new(Ty::Usd.least())),
            Ty::List(item, n) => Kind::ListLit(vec![item.least(); *n]),
        };
        Expr::new(self.clone(), kind)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bin {
    Add,
    Sub,
    Mul,
    Div,
    Max,
    Min,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Un {
    Abs,
    /// The rounding functions give an `Int` for a plain number.
    Floor,
    Ceil,
    Round,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pat {
    Wild,
    Var(String),
    Variant(&'static str),
    Some(Box<Pat>),
    None,
    Tup(Vec<Pat>),
    Rec(String, String),
}

impl Pat {
    pub fn names(&self, out: &mut Vec<String>) {
        match self {
            Pat::Var(n) => out.push(n.clone()),
            Pat::Some(p) => p.names(out),
            Pat::Tup(ps) => ps.iter().for_each(|p| p.names(out)),
            Pat::Rec(a, b) => out.extend([a.clone(), b.clone()]),
            _ => {}
        }
    }

    fn print(&self) -> String {
        match self {
            Pat::Wild => "_".into(),
            Pat::Var(n) => n.clone(),
            Pat::Variant(v) => (*v).into(),
            Pat::Some(p) => format!("Some({})", p.print()),
            Pat::None => "None".into(),
            Pat::Tup(ps) => {
                let ps: Vec<_> = ps.iter().map(Pat::print).collect();
                format!("({})", ps.join(", "))
            }
            Pat::Rec(a, b) => format!("Rec {{ {a}, {b} }}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    pub ty: Ty,
    pub kind: Box<Kind>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Unit,
    Bool(bool),
    /// 0, 1 or 2 in the node's unit. Only 0 for money.
    Small(i64),
    Const(usize),
    Now,
    Var(String),
    Not(Expr),
    Neg(Expr),
    Un(Un, Expr),
    /// `convert(x, U)`, where `U` is the type of the node.
    Convert(Expr),
    /// `pow(x, n)` with `n` written in place.
    Pow(Expr, u32),
    /// `sum` or `len` of a list, joined from two halves when `split` is inside it.
    List {
        len: bool,
        items: Vec<Expr>,
        split: usize,
    },
    And(Expr, Expr),
    Or(Expr, Expr),
    Bin(Bin, Expr, Expr),
    If(Expr, Expr, Expr),
    Match(Expr, Vec<(Pat, Expr)>),
    Let(Vec<(Pat, Expr)>, Expr),
    Variant(&'static str),
    Some(Expr),
    None,
    Tup(Vec<Expr>),
    Rec(Box<Expr>, Box<Expr>),
    /// Field 0 is `flag`, 1 is `cash`.
    Field(Expr, usize),
    /// `T { ..base, field: value }`, with fields numbered as for `Field`.
    Update(Expr, Vec<(usize, Expr)>),
    /// `fold(list, init, |acc, item| body)`.
    Fold(Expr, Expr, String, String, Expr),
    /// `scan(list, init, |acc, item| body)`.
    Scan(Expr, Expr, String, String, Expr),
    /// `map(list, |item| body)`.
    Map(Expr, String, Expr),
    ListLit(Vec<Expr>),
    /// A module list by name. When hidden it is read through a function, whose
    /// result has no known length.
    Shelf(usize, bool),
    /// An integer written in place as a list position.
    Pos(i64),
    /// `list[index]`.
    At(Expr, Expr),
    /// `get(list, index)`.
    Get(Expr, Expr),
    /// `window(list, start, count)`.
    Window(Expr, Expr, usize),
    /// `bootstrap_window` or `bootstrap_blocks`, by the law of the site.
    Bootstrap(usize),
    /// The item of `list` at a position drawn over the same name.
    Pick {
        site: usize,
        list: Expr,
        name: String,
        /// The name of the position, when it has one.
        index: Option<String>,
    },
    /// `sum` or `len` of a list expression.
    Total(bool, Expr),
    Call(usize, Vec<Expr>),
    Draw(usize),
    Observe(Expr),
    Decide {
        later: bool,
        view: Expr,
    },
    Shadow(Expr),
    /// Sensor site and hidden input.
    Measure(usize, Expr),
    Oracle(Expr),
    Scenario(usize),
}

impl Expr {
    pub fn new(ty: Ty, kind: Kind) -> Expr {
        Expr { ty, kind: Box::new(kind) }
    }

    pub fn children(&self) -> Vec<&Expr> {
        match &*self.kind {
            Kind::Not(a) | Kind::Neg(a) | Kind::Some(a) | Kind::Field(a, _) => vec![a],
            Kind::Un(_, a) | Kind::Pow(a, _) | Kind::Convert(a) => vec![a],
            Kind::Observe(a) | Kind::Shadow(a) | Kind::Oracle(a) | Kind::Measure(_, a) => vec![a],
            Kind::Decide { view, .. } => vec![view],
            Kind::And(a, b) | Kind::Or(a, b) | Kind::Bin(_, a, b) => vec![a, b],
            Kind::Rec(a, b) => vec![a, b],
            Kind::If(a, b, c) => vec![a, b, c],
            Kind::Match(a, arms) => std::iter::once(a).chain(arms.iter().map(|x| &x.1)).collect(),
            Kind::Let(lets, tail) => lets.iter().map(|x| &x.1).chain([tail]).collect(),
            Kind::Tup(items) | Kind::Call(_, items) => items.iter().collect(),
            Kind::List { items, .. } => items.iter().collect(),
            Kind::Fold(list, init, _, _, body) | Kind::Scan(list, init, _, _, body) => {
                vec![list, init, body]
            }
            Kind::Map(a, _, b) | Kind::At(a, b) | Kind::Get(a, b) | Kind::Window(a, b, _) => {
                vec![a, b]
            }
            Kind::Pick { list, .. } | Kind::Total(_, list) => vec![list],
            Kind::Update(base, fields) => {
                std::iter::once(base).chain(fields.iter().map(|f| &f.1)).collect()
            }
            Kind::ListLit(items) => items.iter().collect(),
            _ => Vec::new(),
        }
    }

    pub fn children_mut(&mut self) -> Vec<&mut Expr> {
        match &mut *self.kind {
            Kind::Not(a) | Kind::Neg(a) | Kind::Some(a) | Kind::Field(a, _) => vec![a],
            Kind::Un(_, a) | Kind::Pow(a, _) | Kind::Convert(a) => vec![a],
            Kind::Observe(a) | Kind::Shadow(a) | Kind::Oracle(a) | Kind::Measure(_, a) => vec![a],
            Kind::Decide { view, .. } => vec![view],
            Kind::And(a, b) | Kind::Or(a, b) | Kind::Bin(_, a, b) => vec![a, b],
            Kind::Rec(a, b) => vec![a, b],
            Kind::If(a, b, c) => vec![a, b, c],
            Kind::Match(a, arms) => {
                std::iter::once(a).chain(arms.iter_mut().map(|x| &mut x.1)).collect()
            }
            Kind::Let(lets, tail) => lets.iter_mut().map(|x| &mut x.1).chain([tail]).collect(),
            Kind::Tup(items) | Kind::Call(_, items) => items.iter_mut().collect(),
            Kind::List { items, .. } => items.iter_mut().collect(),
            Kind::Fold(list, init, _, _, body) | Kind::Scan(list, init, _, _, body) => {
                vec![list, init, body]
            }
            Kind::Map(a, _, b) | Kind::At(a, b) | Kind::Get(a, b) | Kind::Window(a, b, _) => {
                vec![a, b]
            }
            Kind::Pick { list, .. } | Kind::Total(_, list) => vec![list],
            Kind::Update(base, fields) => {
                std::iter::once(base).chain(fields.iter_mut().map(|f| &mut f.1)).collect()
            }
            Kind::ListLit(items) => items.iter_mut().collect(),
            _ => Vec::new(),
        }
    }

    pub fn uses(&self, name: &str) -> bool {
        matches!(&*self.kind, Kind::Var(n) if n == name)
            || self.children().iter().any(|c| c.uses(name))
    }
}

/// A named number. It prints in a `facts` group, so it has a source.
#[derive(Clone, Debug)]
pub struct Const {
    pub ty: Ty,
    /// The type annotation, when it is not the value's own type.
    pub prob: bool,
    pub value: Rat,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Law {
    /// Constant index of the probability.
    Bernoulli(usize),
    /// Simplex index. Outcomes are the first colors.
    Colors(usize),
    /// Simplex index and constant indexes of rational outcomes.
    Values(usize, Vec<usize>),
    UniformInt(i64, i64),
    /// A position among `n` items: uniform, or weighted by a simplex.
    Position(usize, Option<usize>),
    /// The start of `count` consecutive items of a module list.
    Window(usize, usize),
    /// The starts of blocks of `size` items of a module list, `count` items in all.
    Blocks {
        list: usize,
        size: usize,
        count: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    Now,
    Later,
    Latent,
    Believe,
}

#[derive(Clone, Debug)]
pub struct Site {
    /// Source text of the key.
    pub key: String,
    /// The stochastic function that owns the draw, or the module.
    pub namespace: Option<usize>,
    pub law: Law,
    pub when: When,
}

/// A sensor with a Bool input and reading.
#[derive(Clone, Debug)]
pub struct Sensor {
    /// Probability constants for a true and a false input.
    pub yes: usize,
    pub no: usize,
}

#[derive(Clone, Debug)]
pub struct Func {
    pub stochastic: bool,
    pub params: Vec<(String, Ty)>,
    pub body: Expr,
}

#[derive(Clone, Debug)]
pub struct Policy {
    pub view: Ty,
    pub actions: usize,
    pub body: Expr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theory {
    Cdt,
    Edt,
    Fdt,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Rule {
    Eu,
    /// Probability constant of the tail share.
    CVaR(usize),
    Maximin,
    Regret,
    Admissible,
    /// Admissible within the program's credal set.
    Credal,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Study {
    pub theory: Theory,
    pub rule: Rule,
    pub model: usize,
    /// Axis to give a prior, with its simplex.
    pub prior: Option<(usize, usize)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Query {
    /// `expected(model())`.
    Expected(usize),
    /// `probability(model())`.
    Probability(usize),
    /// `expected(natural(P, model()))`.
    Natural(usize),
    Value(Study),
    /// `best(study) == [...]`, for a policy without a view.
    Best(Study),
    Waiting(Study, Study),
    /// `check exact { model() }`.
    Holds(usize),
    /// `check possible { model() }`.
    Possible(usize),
    /// `check always { when(guard(), property()) }`, by model index.
    When(usize, usize),
}

#[derive(Clone, Debug)]
pub struct Model {
    pub body: Expr,
}

#[derive(Clone, Debug, Default)]
pub struct Program {
    pub consts: Vec<Const>,
    pub simplexes: Vec<Vec<Rat>>,
    pub sites: Vec<Site>,
    /// Module lists, each a `Kind::ListLit` of constants.
    pub lists: Vec<Expr>,
    pub sensors: Vec<Sensor>,
    pub fns: Vec<Func>,
    pub policy: Option<Policy>,
    /// Members of each axis. An absent axis has none.
    pub axes: [usize; 2],
    /// Lower bounds `cell >= weight` of the credal set, by cell index.
    pub credal: Vec<(usize, Rat)>,
    pub models: Vec<Model>,
    pub queries: Vec<Query>,
}

/// What each query becomes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Roots<'a> {
    /// One check per query, asserting equality with the given text.
    Checks(&'a [String]),
    /// One report per query that has a value to report.
    Reports,
}

impl Program {
    /// The list forms and record updates that some query can reach.
    pub fn forms(&self) -> BTreeSet<&'static str> {
        let mut todo: Vec<&Expr> = Vec::new();
        for q in &self.queries {
            let models = match q {
                Query::Expected(m)
                | Query::Probability(m)
                | Query::Natural(m)
                | Query::Holds(m)
                | Query::Possible(m) => vec![*m],
                Query::Value(s) | Query::Best(s) => vec![s.model],
                Query::Waiting(a, b) => vec![a.model, b.model],
                Query::When(g, m) => vec![*g, *m],
            };
            todo.extend(models.into_iter().map(|m| &self.models[m].body));
        }
        let mut out = BTreeSet::new();
        let mut seen = BTreeSet::new();
        while let Some(e) = todo.pop() {
            let form = match &*e.kind {
                Kind::Update(..) => "record update",
                Kind::At(..) => "xs[i]",
                Kind::Get(..) => "get",
                Kind::Scan(..) => "scan",
                Kind::Map(..) => "map",
                Kind::Window(..) => "window",
                Kind::Bootstrap(site) => match self.sites[*site].law {
                    Law::Blocks { .. } => "bootstrap_blocks",
                    _ => "bootstrap_window",
                },
                Kind::Pick { site, .. } => match self.sites[*site].law {
                    Law::Position(_, Some(_)) => "WeightedIndex",
                    _ => "UniformIndex",
                },
                _ => "",
            };
            if !form.is_empty() {
                out.insert(form);
            }
            match &*e.kind {
                Kind::Call(f, _) if seen.insert(Some(*f)) => todo.push(&self.fns[*f].body),
                Kind::Decide { .. } | Kind::Shadow(_) if seen.insert(None) => {
                    todo.extend(self.policy.as_ref().map(|p| &p.body));
                }
                _ => {}
            }
            todo.extend(e.children());
        }
        out
    }

    pub fn has_axes(&self) -> bool {
        self.axes.iter().any(|n| *n > 0)
    }

    /// Cells of the joint scenario space, as names.
    pub fn cells(&self) -> Vec<String> {
        let open: Vec<usize> = (0..2).filter(|a| self.axes[*a] > 0).collect();
        let member = |a: usize, m: usize| AXES[a].1[m].to_string();
        match open.as_slice() {
            [] => vec![],
            [a] => (0..self.axes[*a]).map(|m| member(*a, m)).collect(),
            _ => (0..self.axes[0])
                .flat_map(|m| {
                    (0..self.axes[1]).map(move |n| format!("({}, {})", member(0, m), member(1, n)))
                })
                .collect(),
        }
    }

    pub fn print(&self, roots: Roots<'_>) -> String {
        let mut s = String::new();
        let p = Printer(self);
        s.push_str("require now <= date(\"2030-02-01\");\nenum Color { Red, Green, Blue }\n");
        if let Some(policy) = &self.policy {
            let _ = writeln!(s, "enum Act {{ {} }}", ACTS[..policy.actions].join(", "));
        }
        for (a, n) in self.axes.iter().enumerate() {
            if *n > 0 {
                let _ = writeln!(s, "enum {} {{ {} }}", AXES[a].0, AXES[a].1[..*n].join(", "));
            }
        }
        s.push_str("unit Share;\nunit Case = 12 * Share;\nstruct Rec { flag: Bool, cash: USD }\n");
        if !self.consts.is_empty() {
            s.push_str("facts \"generated\" {\n");
        }
        for (i, c) in self.consts.iter().enumerate() {
            let (ty, value) = match c.ty {
                Ty::Rat if c.prob => ("Prob".to_string(), c.value.to_string()),
                Ty::Usd => ("USD".to_string(), format!("{}.USD", c.value.decimal())),
                Ty::Share => ("Share".to_string(), format!("{}.Share", c.value.decimal())),
                Ty::Case => ("Case".to_string(), format!("{}.Case", c.value.decimal())),
                Ty::Price => {
                    let value = format!("{}.USD / 1.Share", c.value.decimal());
                    ("USD/Share".to_string(), value)
                }
                _ => (c.ty.print(), c.value.to_string()),
            };
            let value = match value.strip_prefix('-') {
                Some(rest) => format!("-{rest}"),
                None => value,
            };
            let _ = writeln!(s, "    let k{i}: {ty} = {value};");
        }
        if !self.consts.is_empty() {
            s.push_str("}\n");
        }
        for (i, w) in self.simplexes.iter().enumerate() {
            let w: Vec<_> = w.iter().map(Rat::to_string).collect();
            let _ = writeln!(s, "let w{i} = guess(simplex([{}]), \"generated\");", w.join(", "));
        }
        for (i, x) in self.sensors.iter().enumerate() {
            let _ = writeln!(
                s,
                "sensor n{i}(x: Bool) -> Bool because \"generated\" {{ Bernoulli(if x {{ k{} }} else {{ k{} }}) }}",
                x.yes, x.no
            );
        }
        for (i, list) in self.lists.iter().enumerate() {
            let _ = writeln!(s, "let l{i} = {};", p.expr(list));
            let _ = writeln!(s, "fn r{i}() -> {} {{ l{i} }}", list.ty.print());
        }
        if let Some(policy) = &self.policy {
            let _ = writeln!(
                s,
                "policy Q(view: {}) -> Act {{ {} }}",
                policy.view.print(),
                p.expr(&policy.body)
            );
        }
        for (i, f) in self.fns.iter().enumerate() {
            let params: Vec<_> =
                f.params.iter().map(|(n, t)| format!("{n}: {}", t.print())).collect();
            let _ = writeln!(
                s,
                "{}fn h{i}({}) -> {} {{ {} }}",
                if f.stochastic { "stochastic " } else { "" },
                params.join(", "),
                f.body.ty.print(),
                p.expr(&f.body)
            );
        }
        for (i, m) in self.models.iter().enumerate() {
            let _ = writeln!(s, "fn m{i}() -> {} {{ {} }}", m.body.ty.print(), p.expr(&m.body));
        }
        if !self.credal.is_empty() {
            let axes: Vec<_> = (0..2).filter(|a| self.axes[*a] > 0).map(|a| AXES[a].0).collect();
            let cells = self.cells();
            let bounds: Vec<_> =
                self.credal.iter().map(|(c, w)| format!("{} >= {w}", cells[*c])).collect();
            let _ = writeln!(
                s,
                "credal K({}) because \"generated\" {{ {} }}",
                axes.join(", "),
                bounds.join(", ")
            );
        }
        for (i, q) in self.queries.iter().enumerate() {
            match roots {
                Roots::Checks(expected) => {
                    let e = expected.get(i).map_or("0", String::as_str);
                    let _ = match q {
                        Query::Holds(m) => writeln!(s, "check exact c{i} {{ m{m}() }}"),
                        Query::Possible(m) => writeln!(s, "check possible c{i} {{ m{m}() }}"),
                        Query::When(g, m) => {
                            writeln!(s, "check always c{i} {{ when(m{g}(), m{m}()) }}")
                        }
                        Query::Best(_) => {
                            writeln!(s, "check exact c{i} {{ {} == {e} }}", p.query(q))
                        }
                        _ => writeln!(s, "check exact c{i} {{ assert_eq({}, {e}) }}", p.query(q)),
                    };
                }
                Roots::Reports => {
                    let body = match q {
                        Query::Value(st) | Query::Best(st) => p.study(st),
                        Query::Holds(m) | Query::Possible(m) => format!("probability(m{m}())"),
                        Query::Waiting(..) | Query::When(..) => continue,
                        _ => p.query(q),
                    };
                    let _ = writeln!(s, "report c{i} = {body};");
                }
            }
        }
        s
    }
}

struct Printer<'a>(&'a Program);

impl Printer<'_> {
    fn study(&self, s: &Study) -> String {
        let theory = match s.theory {
            Theory::Cdt => "CDT",
            Theory::Edt => "EDT",
            Theory::Fdt => "FDT",
        };
        let rule = match s.rule {
            Rule::Eu => "EU".into(),
            Rule::CVaR(k) => format!("CVaR(k{k})"),
            Rule::Maximin => "Maximin".into(),
            Rule::Regret => "MinimaxRegret".into(),
            Rule::Admissible => "EAdmissible".into(),
            Rule::Credal => "EAdmissible(K)".into(),
        };
        let mut model = format!("m{}()", s.model);
        if let Some((axis, w)) = s.prior {
            model = format!("assume_prior({}, w{w}, {model})", AXES[axis].0);
        }
        format!("under({theory}, {rule}, Q, {model})")
    }

    fn query(&self, q: &Query) -> String {
        match q {
            Query::Expected(m) => format!("expected(m{m}())"),
            Query::Probability(m) => format!("probability(m{m}())"),
            Query::Natural(m) => format!("expected(natural(Q, m{m}()))"),
            Query::Value(s) => format!("value({})", self.study(s)),
            Query::Best(s) => format!("best({})", self.study(s)),
            Query::Waiting(a, b) => {
                format!("value_of_waiting({}, {})", self.study(a), self.study(b))
            }
            Query::Holds(m) | Query::Possible(m) | Query::When(_, m) => format!("m{m}()"),
        }
    }

    fn list(&self, items: &[Expr]) -> String {
        items.iter().map(|e| self.expr(e)).collect::<Vec<_>>().join(", ")
    }

    fn expr(&self, e: &Expr) -> String {
        match &*e.kind {
            Kind::Unit => "()".into(),
            Kind::Bool(b) => b.to_string(),
            Kind::Small(n) => match e.ty {
                Ty::Usd => format!("{n}.USD"),
                Ty::Share => format!("{n}.Share"),
                Ty::Case => format!("{n}.Case"),
                Ty::Price => format!("({n}.USD / 1.Share)"),
                _ => n.to_string(),
            },
            Kind::Const(k) => format!("k{k}"),
            Kind::Now => "now".into(),
            Kind::Var(n) => n.clone(),
            Kind::Not(a) => format!("!({})", self.expr(a)),
            Kind::Neg(a) => format!("(-{})", self.expr(a)),
            Kind::And(a, b) => format!("({} && {})", self.expr(a), self.expr(b)),
            Kind::Or(a, b) => format!("({} || {})", self.expr(a), self.expr(b)),
            Kind::Bin(Bin::Max, a, b) => format!("max({}, {})", self.expr(a), self.expr(b)),
            Kind::Bin(Bin::Min, a, b) => format!("min({}, {})", self.expr(a), self.expr(b)),
            Kind::Un(op, a) => {
                let name = match op {
                    Un::Abs => "abs",
                    Un::Floor => "floor",
                    Un::Ceil => "ceil",
                    Un::Round => "round",
                };
                format!("{name}({})", self.expr(a))
            }
            Kind::Convert(a) => format!("convert({}, {})", self.expr(a), e.ty.print()),
            Kind::Pow(a, n) => format!("pow({}, {n})", self.expr(a)),
            Kind::List { len, items, split } => {
                let list = if *split > 0 && *split < items.len() {
                    let (a, b) = items.split_at(*split);
                    format!("concat([{}], [{}])", self.list(a), self.list(b))
                } else {
                    format!("[{}]", self.list(items))
                };
                format!("{}({list})", if *len { "len" } else { "sum" })
            }
            Kind::Bin(op, a, b) => {
                let op = match op {
                    Bin::Add => "+",
                    Bin::Sub => "-",
                    Bin::Mul => "*",
                    Bin::Div => "/",
                    Bin::Lt => "<",
                    Bin::Le => "<=",
                    Bin::Gt => ">",
                    Bin::Ge => ">=",
                    Bin::Eq => "==",
                    Bin::Ne | Bin::Max | Bin::Min => "!=",
                };
                format!("({} {op} {})", self.expr(a), self.expr(b))
            }
            Kind::If(..) => format!("({})", self.chain(e)),
            Kind::Match(x, arms) => {
                let arms: Vec<_> = arms
                    .iter()
                    .map(|(p, e)| format!("{} => {}", p.print(), self.expr(e)))
                    .collect();
                format!("(match {} {{ {} }})", self.expr(x), arms.join(", "))
            }
            Kind::Let(lets, tail) => {
                let mut s = "{".to_string();
                for (p, v) in lets {
                    let _ = write!(s, " let {} = {};", p.print(), self.expr(v));
                }
                let _ = write!(s, " {} }}", self.expr(tail));
                s
            }
            Kind::Variant(v) => (*v).into(),
            Kind::Some(a) => format!("Some({})", self.expr(a)),
            Kind::None => "None".into(),
            Kind::Tup(items) => format!("({})", self.list(items)),
            Kind::Rec(a, b) => {
                format!("Rec {{ flag: {}, cash: {} }}", self.expr(a), self.expr(b))
            }
            Kind::Field(a, i) => format!("({}).{}", self.expr(a), ["flag", "cash"][*i]),
            Kind::Fold(list, init, acc, item, body) => format!(
                "fold({}, {}, |{acc}, {item}| {{ {} }})",
                self.expr(list),
                self.expr(init),
                self.expr(body)
            ),
            Kind::Scan(list, init, acc, item, body) => format!(
                "scan({}, {}, |{acc}, {item}| {{ {} }})",
                self.expr(list),
                self.expr(init),
                self.expr(body)
            ),
            Kind::Map(list, item, body) => {
                format!("map({}, |{item}| {{ {} }})", self.expr(list), self.expr(body))
            }
            Kind::Update(base, fields) => {
                let fields: Vec<_> = fields
                    .iter()
                    .map(|(i, v)| format!("{}: {}", ["flag", "cash"][*i], self.expr(v)))
                    .collect();
                format!("Rec {{ ..{}, {} }}", self.expr(base), fields.join(", "))
            }
            Kind::ListLit(items) => format!("[{}]", self.list(items)),
            Kind::Shelf(i, false) => format!("l{i}"),
            Kind::Shelf(i, true) => format!("r{i}()"),
            Kind::Pos(n) if *n < 0 => format!("({n})"),
            Kind::Pos(n) => n.to_string(),
            Kind::At(list, i) => format!("({})[{}]", self.expr(list), self.expr(i)),
            Kind::Get(list, i) => format!("get({}, {})", self.expr(list), self.expr(i)),
            Kind::Window(list, start, count) => {
                format!("window({}, {}, {count})", self.expr(list), self.expr(start))
            }
            Kind::Bootstrap(i) => self.draw(*i, ""),
            Kind::Pick { site, list, name, index } => {
                let (list, draw) = (self.expr(list), self.draw(*site, name));
                match index {
                    Some(j) => {
                        format!("{{ let {name} = {list}; let {j} = {draw}; {name}[{j}] }}")
                    }
                    None => format!("{{ let {name} = {list}; {name}[{draw}] }}"),
                }
            }
            Kind::Total(len, list) => {
                format!("{}({})", if *len { "len" } else { "sum" }, self.expr(list))
            }
            Kind::Call(f, args) => format!("h{f}({})", self.list(args)),
            Kind::Draw(i) => self.draw(*i, ""),
            Kind::Observe(a) => format!("observe({})", self.expr(a)),
            Kind::Decide { later, view } => {
                let day = if *later { "(date(\"2030-02-01\"))" } else { "now" };
                format!("decide @ {day} Q({})", self.expr(view))
            }
            Kind::Shadow(v) => format!("shadow(Q, {})", self.expr(v)),
            Kind::Measure(n, v) => {
                format!("measure(n{n}, \"sense{n}\", {}, now)", self.expr(v))
            }
            Kind::Oracle(a) => format!("oracle({})", self.expr(a)),
            Kind::Scenario(a) => format!("scenario({})", AXES[*a].0),
        }
    }

    /// An `if` whose `else` is another `if` prints as `else if`.
    fn chain(&self, e: &Expr) -> String {
        let Kind::If(c, a, b) = &*e.kind else { unreachable!("an if") };
        let other = match &*b.kind {
            Kind::If(..) => self.chain(b),
            _ => format!("{{ {} }}", self.expr(b)),
        };
        format!("if {} {{ {} }} else {other}", self.expr(c), self.expr(a))
    }

    /// The draw at a site. `over` names the list of a position.
    fn draw(&self, i: usize, over: &str) -> String {
        let site = &self.0.sites[i];
        let law = match &site.law {
            Law::Bernoulli(p) => format!("Bernoulli(k{p})"),
            Law::Colors(w) => {
                let n = self.0.simplexes[*w].len();
                format!("Categorical([{}], w{w})", COLORS[..n].join(", "))
            }
            Law::Values(w, values) => {
                let values: Vec<_> = values.iter().map(|k| format!("k{k}")).collect();
                format!("Categorical([{}], w{w})", values.join(", "))
            }
            Law::UniformInt(a, b) => format!("UniformInt({a}, {b})"),
            Law::Position(_, None) => format!("UniformIndex({over})"),
            Law::Position(_, Some(w)) => format!("WeightedIndex({over}, w{w})"),
            Law::Window(..) | Law::Blocks { .. } => {
                let day = match site.when {
                    When::Later => "date(\"2030-02-01\")",
                    When::Latent => "latent",
                    _ => "now",
                };
                return match &site.law {
                    Law::Blocks { list, size, count } => {
                        // Larger numbers need a source.
                        let count = match count {
                            0..=2 => count.to_string(),
                            _ => format!("fact({count}, \"steps\")"),
                        };
                        format!("bootstrap_blocks({}, l{list}, {size}, {count}, {day})", site.key)
                    }
                    Law::Window(list, count) => {
                        format!("bootstrap_window({}, l{list}, {count}, {day})", site.key)
                    }
                    _ => unreachable!("a resampled history"),
                };
            }
        };
        match site.when {
            When::Now => format!("sample({}, {law}, now)", site.key),
            When::Later => format!("sample({}, {law}, date(\"2030-02-01\"))", site.key),
            When::Latent => format!("sample({}, {law}, latent)", site.key),
            When::Believe => format!("believe({}, {law})", site.key),
        }
    }
}
