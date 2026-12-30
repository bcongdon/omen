//! A second reading of the spec. It builds the full product of every draw a
//! model can reach, evaluates the model in each such world, and applies the
//! table in "Interventions and optimization" literally. It shares no code or
//! algorithm with the VM or the inference engine.

use crate::ast::*;
use crate::rat::Rat;
use std::collections::BTreeSet;

/// Largest world product before a query is left unanswered.
const WORLD_LIMIT: usize = 20_000;

#[derive(Clone, Debug, PartialEq)]
pub enum V {
    Unit,
    Bool(bool),
    Num(Rat),
    Name(&'static str),
    Some(Box<V>),
    None,
    Tup(Vec<V>),
    Rec(bool, Rat),
    List(Vec<V>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Value(Rat),
    /// Indexes of the maximizing tables, in menu order.
    Best(Vec<usize>),
    Holds(bool),
    /// EDT has a candidate without natural support.
    Unsupported,
    /// The spec gives no verdict, or the comparison would be flaky.
    Skip(&'static str),
}

impl V {
    pub fn num(&self) -> Rat {
        match self {
            V::Num(x) => x.clone(),
            V::Bool(b) => Rat::int(i64::from(*b)),
            other => panic!("not a number: {other:?}"),
        }
    }

    fn items(self) -> Vec<V> {
        match self {
            V::List(items) => items,
            other => panic!("not a list: {other:?}"),
        }
    }

    /// A list position, counted from 0. `None` outside the list.
    fn position(&self, len: usize) -> Option<usize> {
        let n = self.num();
        (0..len).find(|i| Rat::int(*i as i64) == n)
    }

    fn truth(&self) -> bool {
        match self {
            V::Bool(b) => *b,
            other => panic!("not a Bool: {other:?}"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Address {
    Site(usize),
    /// A block of a site, by its number.
    Block(usize, usize),
    Noise(usize),
    Prior(usize),
}

/// Every address with its outcomes and masses.
struct Space {
    axes: Vec<(Address, Vec<(V, Rat)>)>,
}

struct World {
    values: Vec<(Address, V)>,
    mass: Rat,
}

impl World {
    fn get(&self, address: Address) -> &V {
        &self.values.iter().find(|(a, _)| *a == address).expect("a reachable address").1
    }
}

/// One run of a model in one world.
struct Run<'a> {
    program: &'a Program,
    world: &'a World,
    cell: [usize; 2],
    prior: Option<usize>,
    act: Option<&'a [usize]>,
    shadow: Option<&'a [usize]>,
    /// View and natural-or-replaced action, as indexes.
    acted: Option<(usize, usize)>,
    observed: bool,
}

pub fn views(ty: &Ty) -> Vec<V> {
    match ty {
        Ty::Unit => vec![V::Unit],
        Ty::Bool => vec![V::Bool(false), V::Bool(true)],
        Ty::Color => COLORS.iter().map(|c| V::Name(c)).collect(),
        other => panic!("not a finite view: {other:?}"),
    }
}

/// Every table from views to actions, first view most significant.
pub fn tables(views: usize, actions: usize) -> Vec<Vec<usize>> {
    (0..views).fold(vec![vec![]], |tables, _| {
        tables
            .iter()
            .flat_map(|t| (0..actions).map(move |a| [t.clone(), vec![a]].concat()))
            .collect()
    })
}

fn view_name(v: &V) -> String {
    match v {
        V::Bool(b) => b.to_string(),
        V::Name(n) => (*n).to_string(),
        _ => "()".into(),
    }
}

/// How a report names a candidate table.
pub fn label(policy: &Policy, table: &[usize]) -> String {
    if policy.view == Ty::Unit {
        return ACTS[table[0]].into();
    }
    let rows = views(&policy.view);
    let rows: Vec<_> =
        rows.iter().zip(table).map(|(v, a)| format!("{}: {}", view_name(v), ACTS[*a])).collect();
    rows.join(", ")
}

/// How many of the smallest unit one of this type is.
fn grain(ty: &Ty) -> Rat {
    Rat::int(if *ty == Ty::Case { 12 } else { 1 })
}

impl Run<'_> {
    fn eval(&mut self, e: &Expr, env: &mut Vec<(String, V)>) -> V {
        match &*e.kind {
            Kind::Unit => V::Unit,
            Kind::Bool(b) => V::Bool(*b),
            Kind::Small(n) => V::Num(Rat::int(*n)),
            Kind::Const(k) => V::Num(self.program.consts[*k].value.clone()),
            Kind::Now => unreachable!("the generator never reads `now` as a value"),
            Kind::Var(n) => env.iter().rev().find(|(m, _)| m == n).expect("bound").1.clone(),
            Kind::Not(a) => V::Bool(!self.eval(a, env).truth()),
            Kind::Neg(a) => V::Num(-self.eval(a, env).num()),
            Kind::Un(op, a) => {
                let x = self.eval(a, env).num();
                let zero = Rat::zero();
                let negative = x < zero;
                V::Num(match op {
                    Un::Abs => {
                        if negative {
                            -x
                        } else {
                            x
                        }
                    }
                    Un::Floor => x.floor(),
                    Un::Ceil => -(-x).floor(),
                    // Ties go away from zero.
                    Un::Round => {
                        let half = Rat::new(1, 2);
                        if negative { -(-x + half).floor() } else { (x + half).floor() }
                    }
                })
            }
            Kind::Pow(a, n) => {
                let x = self.eval(a, env).num();
                V::Num((0..*n).fold(Rat::one(), |p, _| &p * &x))
            }
            Kind::List { len, items, .. } => {
                let values: Vec<V> = items.iter().map(|x| self.eval(x, env)).collect();
                V::Num(if *len {
                    Rat::int(values.len() as i64)
                } else {
                    values.iter().fold(Rat::zero(), |s, v| s + v.num())
                })
            }
            Kind::And(a, b) => V::Bool(self.eval(a, env).truth() && self.eval(b, env).truth()),
            Kind::Or(a, b) => V::Bool(self.eval(a, env).truth() || self.eval(b, env).truth()),
            Kind::Convert(a) => V::Num(self.eval(a, env).num() * grain(&a.ty) / grain(&e.ty)),
            // Count in the smallest unit, and give the answer in the node's own.
            Kind::Bin(op, a, b) if [&a.ty, &b.ty].contains(&&Ty::Case) => {
                let x = self.eval(a, env).num() * grain(&a.ty);
                let y = self.eval(b, env).num() * grain(&b.ty);
                let number = |v: Rat| V::Num(v / grain(&e.ty));
                match op {
                    Bin::Add => number(x + y),
                    Bin::Sub => number(x - y),
                    Bin::Mul => number(x * y),
                    Bin::Div => number(x / y),
                    Bin::Max => number(x.max(y)),
                    Bin::Min => number(x.min(y)),
                    Bin::Lt => V::Bool(x < y),
                    Bin::Le => V::Bool(x <= y),
                    Bin::Gt => V::Bool(x > y),
                    Bin::Ge => V::Bool(x >= y),
                    Bin::Eq => V::Bool(x == y),
                    Bin::Ne => V::Bool(x != y),
                }
            }
            Kind::Bin(op, a, b) => {
                let (a, b) = (self.eval(a, env), self.eval(b, env));
                match op {
                    Bin::Add => V::Num(a.num() + b.num()),
                    Bin::Sub => V::Num(a.num() - b.num()),
                    Bin::Mul => V::Num(a.num() * b.num()),
                    Bin::Div => V::Num(a.num() / b.num()),
                    Bin::Max => V::Num(a.num().max(b.num())),
                    Bin::Min => V::Num(a.num().min(b.num())),
                    Bin::Lt => V::Bool(a.num() < b.num()),
                    Bin::Le => V::Bool(a.num() <= b.num()),
                    Bin::Gt => V::Bool(a.num() > b.num()),
                    Bin::Ge => V::Bool(a.num() >= b.num()),
                    Bin::Eq => V::Bool(a == b),
                    Bin::Ne => V::Bool(a != b),
                }
            }
            Kind::If(c, a, b) => {
                if self.eval(c, env).truth() {
                    self.eval(a, env)
                } else {
                    self.eval(b, env)
                }
            }
            Kind::Match(x, arms) => {
                let x = self.eval(x, env);
                let depth = env.len();
                for (pat, body) in arms {
                    if bind(pat, &x, env) {
                        let result = self.eval(body, env);
                        env.truncate(depth);
                        return result;
                    }
                    env.truncate(depth);
                }
                panic!("no arm matches {x:?}")
            }
            Kind::Let(lets, tail) => {
                let depth = env.len();
                for (pat, value) in lets {
                    let value = self.eval(value, env);
                    assert!(bind(pat, &value, env), "a refutable let");
                }
                let result = self.eval(tail, env);
                env.truncate(depth);
                result
            }
            Kind::Variant(v) => V::Name(v),
            Kind::Some(a) => V::Some(Box::new(self.eval(a, env))),
            Kind::None => V::None,
            Kind::Tup(items) => V::Tup(items.iter().map(|x| self.eval(x, env)).collect()),
            Kind::Rec(a, b) => {
                let flag = self.eval(a, env).truth();
                V::Rec(flag, self.eval(b, env).num())
            }
            Kind::Field(a, i) => match self.eval(a, env) {
                V::Rec(flag, _) if *i == 0 => V::Bool(flag),
                V::Rec(_, cash) => V::Num(cash),
                other => panic!("not a record: {other:?}"),
            },
            // `base` once, then the written fields. The rest are copied.
            Kind::Update(base, fields) => {
                let V::Rec(mut flag, mut cash) = self.eval(base, env) else {
                    panic!("not a record")
                };
                for (field, value) in fields {
                    let value = self.eval(value, env);
                    match field {
                        0 => flag = value.truth(),
                        _ => cash = value.num(),
                    }
                }
                V::Rec(flag, cash)
            }
            // Strict and left to right.
            Kind::Fold(list, init, acc, item, body) => {
                let items = self.eval(list, env).items();
                let init = self.eval(init, env);
                self.walk(items, init, acc, item, body, env).0
            }
            // The same walk, keeping every state after the first.
            Kind::Scan(list, init, acc, item, body) => {
                let items = self.eval(list, env).items();
                let init = self.eval(init, env);
                V::List(self.walk(items, init, acc, item, body, env).1)
            }
            Kind::Map(list, item, body) => {
                let items = self.eval(list, env).items();
                let each = items.into_iter().map(|value| {
                    env.push((item.clone(), value));
                    let out = self.eval(body, env);
                    env.pop();
                    out
                });
                V::List(each.collect())
            }
            Kind::ListLit(items) => V::List(items.iter().map(|x| self.eval(x, env)).collect()),
            Kind::Shelf(list, _) => {
                let program = self.program;
                self.eval(&program.lists[*list], &mut Vec::new())
            }
            Kind::Pos(n) => V::Num(Rat::int(*n)),
            Kind::At(list, i) => {
                let mut items = self.eval(list, env).items();
                let i = self.eval(i, env).position(items.len()).expect("a proven position");
                items.swap_remove(i)
            }
            Kind::Get(list, i) => {
                let mut items = self.eval(list, env).items();
                match self.eval(i, env).position(items.len()) {
                    Some(i) => V::Some(Box::new(items.swap_remove(i))),
                    None => V::None,
                }
            }
            Kind::Window(list, start, count) => {
                let items = self.eval(list, env).items();
                let start = self.eval(start, env);
                window(&items, &start, *count)
            }
            // One draw of a start, then whole consecutive items. With blocks, item
            // `i` is the one `i mod size` after the start of block `i / size`.
            Kind::Bootstrap(site) => {
                let program = self.program;
                match program.sites[*site].law {
                    crate::ast::Law::Window(list, count) => {
                        let items = self.eval(&program.lists[list], &mut Vec::new()).items();
                        window(&items, self.world.get(Address::Site(*site)), count)
                    }
                    crate::ast::Law::Blocks { list, size, count } => {
                        let items = self.eval(&program.lists[list], &mut Vec::new()).items();
                        let row = |i: usize| {
                            let start = self.world.get(Address::Block(*site, i / size));
                            let start = start.position(items.len()).expect("a drawn start");
                            items[start + i % size].clone()
                        };
                        V::List((0..count).map(row).collect())
                    }
                    _ => panic!("not a resampled history"),
                }
            }
            Kind::Pick { site, list, .. } => {
                let mut items = self.eval(list, env).items();
                let at = self.world.get(Address::Site(*site));
                items.swap_remove(at.position(items.len()).expect("a drawn position"))
            }
            Kind::Total(len, list) => {
                let items = self.eval(list, env).items();
                V::Num(if *len {
                    Rat::int(items.len() as i64)
                } else {
                    items.iter().fold(Rat::zero(), |s, v| s + v.num())
                })
            }
            Kind::Call(f, args) => {
                let program = self.program;
                let func = &program.fns[*f];
                let mut inner: Vec<(String, V)> = func
                    .params
                    .iter()
                    .zip(args)
                    .map(|((n, _), a)| (n.clone(), self.eval(a, env)))
                    .collect();
                self.eval(&func.body, &mut inner)
            }
            Kind::Draw(i) => self.world.get(Address::Site(*i)).clone(),
            Kind::Observe(a) => {
                self.observed &= self.eval(a, env).truth();
                V::Unit
            }
            Kind::Decide { view, .. } => {
                let view = self.eval(view, env);
                let policy = self.program.policy.as_ref().expect("a policy");
                let row = views(&policy.view).iter().position(|v| *v == view).expect("a view");
                let action = match self.act {
                    Some(table) => table[row],
                    None => self.natural(view),
                };
                self.acted = Some((row, action));
                V::Name(ACTS[action])
            }
            Kind::Shadow(view) => {
                let view = self.eval(view, env);
                let policy = self.program.policy.as_ref().expect("a policy");
                let action = match self.shadow {
                    Some(table) => {
                        table[views(&policy.view).iter().position(|v| *v == view).expect("a view")]
                    }
                    None => self.natural(view),
                };
                V::Name(ACTS[action])
            }
            Kind::Measure(n, hidden) => {
                let sensor = &self.program.sensors[*n];
                let k = if self.eval(hidden, env).truth() { sensor.yes } else { sensor.no };
                let cut = self.world.get(Address::Noise(*n)).num();
                V::Bool(cut < self.program.consts[k].value)
            }
            Kind::Oracle(a) => self.eval(a, env),
            Kind::Scenario(axis) => {
                let member = match self.prior {
                    Some(prior) if prior == *axis => match self.world.get(Address::Prior(*axis)) {
                        V::Num(m) => (0..3).find(|i| Rat::int(*i) == *m).unwrap() as usize,
                        _ => unreachable!(),
                    },
                    _ => self.cell[*axis],
                };
                V::Name(AXES[*axis].1[member])
            }
        }
    }

    /// The last state of a walk over `items`, and every state after `init`.
    fn walk(
        &mut self,
        items: Vec<V>,
        init: V,
        acc: &str,
        item: &str,
        body: &Expr,
        env: &mut Vec<(String, V)>,
    ) -> (V, Vec<V>) {
        let mut state = init;
        let mut states = Vec::new();
        for value in items {
            env.push((acc.to_string(), state));
            env.push((item.to_string(), value));
            state = self.eval(body, env);
            env.truncate(env.len() - 2);
            states.push(state.clone());
        }
        (state, states)
    }

    /// The procedure as written, at a view.
    fn natural(&mut self, view: V) -> usize {
        let program = self.program;
        let policy = program.policy.as_ref().expect("a policy");
        let mut env = vec![("view".to_string(), view)];
        let action = self.eval(&policy.body, &mut env);
        (0..3).find(|a| action == V::Name(ACTS[*a])).expect("an action")
    }
}

/// `count` consecutive items from `start`.
fn window(items: &[V], start: &V, count: usize) -> V {
    let places = (items.len() + 1).checked_sub(count).expect("a window that fits");
    let start = start.position(places).expect("a window inside the list");
    V::List(items[start..start + count].to_vec())
}

fn bind(pat: &Pat, value: &V, env: &mut Vec<(String, V)>) -> bool {
    match (pat, value) {
        (Pat::Wild, _) => true,
        (Pat::Var(n), v) => {
            env.push((n.clone(), v.clone()));
            true
        }
        (Pat::Variant(a), V::Name(b)) => a == b,
        (Pat::Variant(a), V::Bool(b)) => *a == if *b { "true" } else { "false" },
        (Pat::Some(p), V::Some(v)) => bind(p, v, env),
        (Pat::None, V::None) => true,
        (Pat::Tup(ps), V::Tup(vs)) => ps.iter().zip(vs).all(|(p, v)| bind(p, v, env)),
        (Pat::Rec(a, b), V::Rec(flag, cash)) => {
            env.push((a.clone(), V::Bool(*flag)));
            env.push((b.clone(), V::Num(cash.clone())));
            true
        }
        _ => false,
    }
}

/// Draws and sensors reachable from an expression.
fn reach(program: &Program, e: &Expr, out: &mut BTreeSet<Address>) {
    match &*e.kind {
        Kind::Draw(i) | Kind::Bootstrap(i) | Kind::Pick { site: i, .. } => {
            match program.sites[*i].law {
                crate::ast::Law::Blocks { size, count, .. } => {
                    out.extend((0..count).step_by(size).map(|at| Address::Block(*i, at / size)));
                }
                _ => {
                    out.insert(Address::Site(*i));
                }
            }
        }
        Kind::Measure(n, _) => {
            out.insert(Address::Noise(*n));
        }
        Kind::Call(f, _) => reach(program, &program.fns[*f].body, out),
        Kind::Decide { .. } | Kind::Shadow(_) => {
            reach(program, &program.policy.as_ref().expect("a policy").body, out)
        }
        _ => {}
    }
    for child in e.children() {
        reach(program, child, out);
    }
}

/// The integers `low..=high`, each as likely.
fn uniform(low: i64, high: i64) -> Vec<(V, Rat)> {
    (low..=high).map(|x| (V::Num(Rat::int(x)), Rat::new(1, high - low + 1))).collect()
}

pub struct Interp<'a> {
    program: &'a Program,
}

/// A normalized or unnormalized outcome law.
type Weighted = Vec<(Rat, Rat)>;

/// Mass, view and action if the decision was reached, and outcome.
type Row = (Rat, Option<(usize, usize)>, Rat);

fn mean(law: &Weighted) -> Option<Rat> {
    let total = law.iter().fold(Rat::zero(), |s, (w, _)| &s + w);
    let sum = law.iter().fold(Rat::zero(), |s, (w, y)| s + w * y);
    total.is_positive().then(|| sum / total)
}

fn width<'a>(laws: impl Iterator<Item = &'a Weighted>) -> Rat {
    let ys: Vec<&Rat> = laws.flatten().map(|a| &a.1).collect();
    match (ys.iter().max(), ys.iter().min()) {
        (Some(high), Some(low)) => *high - *low,
        _ => Rat::zero(),
    }
}

/// Mean of the lower `alpha` tail, splitting the boundary atom.
fn cvar(law: &Weighted, alpha: &Rat) -> Option<Rat> {
    let total = law.iter().fold(Rat::zero(), |s, (w, _)| &s + w);
    if !total.is_positive() {
        return None;
    }
    let mut atoms = law.clone();
    atoms.sort_by(|a, b| a.1.cmp(&b.1));
    let (mut left, mut sum) = (alpha.clone(), Rat::zero());
    for (w, y) in atoms {
        let take = (&w / &total).min(left.clone());
        sum = sum + &take * &y;
        left = left - take;
    }
    Some(sum / alpha.clone())
}

/// Whether some weighting on the simplex satisfies every `a·w >= b`. A
/// nonempty polytope has a vertex, so it tries every set of tight bounds.
fn feasible(n: usize, bounds: &[(Vec<Rat>, Rat)]) -> bool {
    let mut all = bounds.to_vec();
    for i in 0..n {
        let unit = (0..n).map(|j| Rat::int(i64::from(i == j))).collect();
        all.push((unit, Rat::zero()));
    }
    let mut chosen = Vec::new();
    vertex(n, &all, 0, &mut chosen)
}

fn vertex(n: usize, all: &[(Vec<Rat>, Rat)], from: usize, chosen: &mut Vec<usize>) -> bool {
    if chosen.len() == n - 1 {
        let mut rows: Vec<Vec<Rat>> =
            chosen.iter().map(|i| [all[*i].0.clone(), vec![all[*i].1.clone()]].concat()).collect();
        rows.push(vec![Rat::one(); n + 1]);
        let Some(w) = solve(rows) else { return false };
        return all
            .iter()
            .all(|(a, b)| a.iter().zip(&w).fold(Rat::zero(), |s, (a, w)| s + a * w) >= *b);
    }
    for i in from..all.len() {
        chosen.push(i);
        let found = vertex(n, all, i + 1, chosen);
        chosen.pop();
        if found {
            return true;
        }
    }
    false
}

/// Gauss-Jordan on a square system. `None` when singular.
fn solve(mut rows: Vec<Vec<Rat>>) -> Option<Vec<Rat>> {
    let n = rows.len();
    for col in 0..n {
        let pivot = (col..n).find(|r| !rows[*r][col].is_zero())?;
        rows.swap(col, pivot);
        for r in 0..n {
            if r == col || rows[r][col].is_zero() {
                continue;
            }
            let factor = &rows[r][col] / &rows[col][col];
            for c in col..=n {
                rows[r][c] = &rows[r][c] - &(&factor * &rows[col][c]);
            }
        }
    }
    Some((0..n).map(|r| &rows[r][n] / &rows[r][r]).collect())
}

/// Scores of a comparison, one per candidate, and what they mean.
pub struct Compared {
    pub tables: Vec<Vec<usize>>,
    /// Criterion by candidate. `None` under admissibility.
    pub scores: Vec<Option<Rat>>,
    pub best: Vec<usize>,
    /// Width of the outcome range, which bounds sampling error.
    pub range: Rat,
}

impl<'a> Interp<'a> {
    pub fn new(program: &'a Program) -> Interp<'a> {
        Interp { program }
    }

    fn space(&self, exprs: &[&Expr], prior: Option<(usize, usize)>) -> Option<Space> {
        let program = self.program;
        let mut found = BTreeSet::new();
        for e in exprs {
            reach(program, e, &mut found);
        }
        if let Some((axis, _)) = prior {
            found.insert(Address::Prior(axis));
        }
        let constant = |k: usize| program.consts[k].value.clone();
        let mut axes = Vec::new();
        let mut size = 1usize;
        for address in found {
            let outcomes: Vec<(V, Rat)> = match address {
                Address::Site(i) | Address::Block(i, _) => match &program.sites[i].law {
                    crate::ast::Law::Bernoulli(p) => {
                        let p = constant(*p);
                        vec![(V::Bool(true), p.clone()), (V::Bool(false), Rat::one() - p)]
                    }
                    crate::ast::Law::Colors(w) => {
                        let w = &program.simplexes[*w];
                        w.iter().zip(COLORS).map(|(p, c)| (V::Name(c), p.clone())).collect()
                    }
                    crate::ast::Law::Values(w, values) => {
                        let w = &program.simplexes[*w];
                        w.iter()
                            .zip(values)
                            .map(|(p, k)| (V::Num(constant(*k)), p.clone()))
                            .collect()
                    }
                    crate::ast::Law::UniformInt(a, b) => uniform(*a, *b),
                    // Positions `0..n`, whatever the items are.
                    crate::ast::Law::Position(n, None) => uniform(0, *n as i64 - 1),
                    crate::ast::Law::Position(_, Some(w)) => {
                        let w = program.simplexes[*w].iter().enumerate();
                        w.map(|(i, p)| (V::Num(Rat::int(i as i64)), p.clone())).collect()
                    }
                    // The `len - count + 1` places where a window may begin.
                    crate::ast::Law::Window(list, count)
                    | crate::ast::Law::Blocks { list, size: count, .. } => {
                        let Ty::List(_, len) = program.lists[*list].ty else {
                            panic!("not a list")
                        };
                        uniform(0, (len - count) as i64)
                    }
                },
                Address::Noise(n) => {
                    let sensor = &program.sensors[n];
                    let mut cuts =
                        [Rat::zero(), constant(sensor.yes), constant(sensor.no), Rat::one()];
                    cuts.sort();
                    cuts.windows(2).map(|w| (V::Num(w[0].clone()), &w[1] - &w[0])).collect()
                }
                Address::Prior(_) => {
                    let w = &program.simplexes[prior.expect("a prior").1];
                    w.iter()
                        .enumerate()
                        .map(|(i, p)| (V::Num(Rat::int(i as i64)), p.clone()))
                        .collect()
                }
            };
            let outcomes: Vec<_> = outcomes.into_iter().filter(|(_, m)| !m.is_zero()).collect();
            size = size.saturating_mul(outcomes.len());
            axes.push((address, outcomes));
        }
        (size <= WORLD_LIMIT).then_some(Space { axes })
    }

    fn worlds(space: &Space) -> Vec<World> {
        let start = vec![World { values: Vec::new(), mass: Rat::one() }];
        space.axes.iter().fold(start, |worlds, (address, outcomes)| {
            worlds
                .iter()
                .flat_map(|w| {
                    outcomes.iter().map(move |(v, m)| World {
                        values: [w.values.clone(), vec![(*address, v.clone())]].concat(),
                        mass: &w.mass * m,
                    })
                })
                .collect()
        })
    }

    /// Scenario cells, last axis fastest.
    fn cells(&self, prior: Option<usize>) -> Vec<[usize; 2]> {
        let count = |a: usize| {
            if prior == Some(a) { 1 } else { self.program.axes[a].max(1) }
        };
        let (n, m) = (count(0), count(1));
        (0..n).flat_map(|i| (0..m).map(move |j| [i, j])).collect()
    }

    fn run<'w>(
        &'w self,
        world: &'w World,
        cell: [usize; 2],
        prior: Option<usize>,
        act: Option<&'w [usize]>,
        shadow: Option<&'w [usize]>,
    ) -> Run<'w> {
        Run { program: self.program, world, cell, prior, act, shadow, acted: None, observed: true }
    }

    /// The natural law of a model without a decision, in one cell.
    fn natural_law(&self, model: usize) -> Option<Weighted> {
        let body = &self.program.models[model].body;
        let worlds = Self::worlds(&self.space(&[body], None)?);
        let law = worlds.iter().filter_map(|w| {
            let mut run = self.run(w, [0, 0], None, None, None);
            let y = run.eval(body, &mut Vec::new()).num();
            run.observed.then(|| (w.mass.clone(), y))
        });
        Some(law.collect())
    }

    /// Scores every candidate table of a study.
    pub fn compare(&self, study: &Study) -> Result<Compared, Answer> {
        let program = self.program;
        let policy = program.policy.as_ref().expect("a policy");
        let body = &program.models[study.model].body;
        let prior = study.prior.map(|p| p.0);
        let space = self.space(&[body], study.prior).ok_or(Answer::Skip("too many worlds"))?;
        let worlds = Self::worlds(&space);
        let cells = self.cells(prior);
        let rows = views(&policy.view).len();
        let tables = tables(rows, policy.actions);
        // laws[candidate][cell]
        let mut laws: Vec<Vec<Weighted>> = vec![Vec::new(); tables.len()];
        for cell in &cells {
            match study.theory {
                Theory::Cdt | Theory::Fdt => {
                    for (table, out) in tables.iter().zip(&mut laws) {
                        let shadow = (study.theory == Theory::Fdt).then_some(table.as_slice());
                        let law = worlds.iter().filter_map(|w| {
                            let mut run = self.run(w, *cell, prior, Some(table), shadow);
                            let y = run.eval(body, &mut Vec::new()).num();
                            run.observed.then(|| (w.mass.clone(), y))
                        });
                        out.push(law.collect());
                    }
                }
                Theory::Edt => {
                    let natural: Vec<Row> = worlds
                        .iter()
                        .filter_map(|w| {
                            let mut run = self.run(w, *cell, prior, None, None);
                            let y = run.eval(body, &mut Vec::new()).num();
                            run.observed.then(|| (w.mass.clone(), run.acted, y))
                        })
                        .collect();
                    let mass = |keep: &dyn Fn(Option<(usize, usize)>) -> bool| {
                        natural.iter().filter(|r| keep(r.1)).fold(Rat::zero(), |s, r| &s + &r.0)
                    };
                    for (table, out) in tables.iter().zip(&mut laws) {
                        let mut law: Weighted = natural
                            .iter()
                            .filter(|r| r.1.is_none())
                            .map(|r| (r.0.clone(), r.2.clone()))
                            .collect();
                        for (view, action) in table.iter().enumerate() {
                            let total = mass(&|a| a.is_some_and(|a| a.0 == view));
                            if total.is_zero() {
                                continue;
                            }
                            let wanted = Some((view, *action));
                            let matching = mass(&|a| a == wanted);
                            if matching.is_zero() {
                                return Err(Answer::Unsupported);
                            }
                            let scale = &total / &matching;
                            law.extend(
                                natural
                                    .iter()
                                    .filter(|r| r.1 == wanted)
                                    .map(|r| (&r.0 * &scale, r.2.clone())),
                            );
                        }
                        out.push(law);
                    }
                }
            }
        }
        let zero = Answer::Skip("no mass");
        let mut utility = Vec::new();
        for by_cell in &laws {
            let scored = by_cell.iter().map(|law| match study.rule {
                Rule::CVaR(k) => cvar(law, &program.consts[k].value),
                _ => mean(law),
            });
            utility.push(scored.collect::<Option<Vec<Rat>>>().ok_or(zero.clone())?);
        }
        let top: Vec<Rat> = (0..cells.len())
            .map(|s| utility.iter().map(|u| u[s].clone()).max().expect("a candidate"))
            .collect();
        let scores: Vec<Option<Rat>> = utility
            .iter()
            .map(|u| match study.rule {
                Rule::Eu | Rule::CVaR(_) => Some(u[0].clone()),
                Rule::Maximin => u.iter().cloned().min(),
                Rule::Regret => u.iter().zip(&top).map(|(u, t)| t - u).max(),
                Rule::Admissible | Rule::Credal => None,
            })
            .collect();
        let best: Vec<usize> = match study.rule {
            Rule::Admissible | Rule::Credal => {
                let n = cells.len();
                let mut fixed = Vec::new();
                if study.rule == Rule::Credal {
                    for (cell, bound) in &program.credal {
                        let unit = (0..n).map(|j| Rat::int(i64::from(*cell == j))).collect();
                        fixed.push((unit, bound.clone()));
                    }
                }
                (0..tables.len())
                    .filter(|p| {
                        let mut bounds = fixed.clone();
                        for other in &utility {
                            let gain = utility[*p].iter().zip(other).map(|(a, b)| a - b).collect();
                            bounds.push((gain, Rat::zero()));
                        }
                        feasible(n, &bounds)
                    })
                    .collect()
            }
            _ => {
                let all = scores.iter().map(|s| s.clone().expect("a score"));
                let target = if study.rule == Rule::Regret { all.min() } else { all.max() };
                (0..tables.len()).filter(|i| scores[*i] == target).collect()
            }
        };
        let range = width(laws.iter().flatten());
        Ok(Compared { tables, scores, best, range })
    }

    /// The mean of a model without a decision, and its outcome range.
    pub fn spread(&self, model: usize) -> Option<(Rat, Rat)> {
        let law = self.natural_law(model)?;
        Some((mean(&law)?, width(std::iter::once(&law))))
    }

    fn value(&self, study: &Study) -> Result<Rat, Answer> {
        let compared = self.compare(study)?;
        Ok(compared.scores[compared.best[0]].clone().expect("a scalar rule"))
    }

    /// Per cell, the masses of guard-true worlds and of those that satisfy the
    /// property.
    fn holding(&self, guard: Option<usize>, property: usize) -> Option<Vec<(Rat, Rat)>> {
        let program = self.program;
        let body = &program.models[property].body;
        let guard = guard.map(|g| &program.models[g].body);
        let exprs: Vec<&Expr> = guard.into_iter().chain([body]).collect();
        let worlds = Self::worlds(&self.space(&exprs, None)?);
        let cells = self.cells(None).into_iter().map(|cell| {
            let (mut eligible, mut hits) = (Rat::zero(), Rat::zero());
            for w in &worlds {
                let mut run = self.run(w, cell, None, None, None);
                if guard.is_some_and(|g| !run.eval(g, &mut Vec::new()).truth()) {
                    continue;
                }
                let holds = run.eval(body, &mut Vec::new()).truth();
                if run.observed {
                    eligible = &eligible + &w.mass;
                    if holds {
                        hits = &hits + &w.mass;
                    }
                }
            }
            (eligible, hits)
        });
        Some(cells.collect())
    }

    pub fn answer(&self, query: &Query) -> Answer {
        // A sampled check is only certain to see events this likely.
        let sure = Rat::new(1, 20);
        let visible = |m: &Rat| m.is_zero() || *m >= sure;
        let result = match query {
            Query::Expected(m) | Query::Probability(m) | Query::Natural(m) => self
                .natural_law(*m)
                .and_then(|law| mean(&law))
                .map(Answer::Value)
                .ok_or(Answer::Skip("no mass")),
            Query::Value(s) => self.value(s).map(Answer::Value),
            Query::Best(s) => self.compare(s).map(|c| Answer::Best(c.best)),
            Query::Waiting(a, b) => {
                self.value(a).and_then(|a| Ok(Answer::Value(self.value(b)? - a)))
            }
            Query::Holds(m) => match self.holding(None, *m) {
                Some(cells) if cells.iter().all(|c| !c.0.is_zero()) => {
                    Ok(Answer::Holds(cells.iter().all(|(e, h)| e == h)))
                }
                _ => Err(Answer::Skip("no mass")),
            },
            Query::Possible(m) => match self.holding(None, *m) {
                Some(cells) if cells.iter().all(|c| !c.0.is_zero() && visible(&c.1)) => {
                    Ok(Answer::Holds(cells.iter().all(|(_, h)| !h.is_zero())))
                }
                _ => Err(Answer::Skip("rare event")),
            },
            Query::When(g, m) => match self.holding(Some(*g), *m) {
                Some(cells) if cells.iter().all(|(e, h)| visible(e) && visible(&(e - h))) => {
                    Ok(Answer::Holds(cells.iter().all(|(e, h)| !e.is_zero() && e == h)))
                }
                _ => Err(Answer::Skip("rare event")),
            },
        };
        result.unwrap_or_else(|skip| skip)
    }
}
