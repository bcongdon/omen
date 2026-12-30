//! Graded evaluation: which sources, times and nodes each value depends on.
//!
//! A program has no recursion, so a root is evaluated by entering every call
//! with the grades of its actual arguments. That is what makes a schedule's
//! result carry the caller's uncertainty, and what settles an act's timing at
//! the call rather than in the helper. Calls with equal arguments are reused.

use crate::constant::Const;
use crate::env::{Env, Sig};
use crate::graph::{EdgeKind, Graph, Input, Node, NodeId, NodeKind};
use crate::infer::Table;
use crate::repair::Need;
use crate::rows::{credal_of, policy_of, rule_name};
use crate::sources::{Ledger, Owner, marker, uncertain};
use crate::time::{Base, Clock, Order, Origin, Symbol, Term, Time};
use crate::ty::{Dom, Ty};
use omen_diag::{Code, Diagnostic, Span};
use omen_hir::hir::{
    self, Definition, Expr, ExprKind, LocalId, ModuleId, Param, Pattern, PatternKind, Prim, Scope,
    SiteId, SymbolId,
};
use omen_hir::{Builtin, Standing};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Dependencies and availability of one scalar.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Grade {
    pub sources: BTreeSet<u32>,
    pub phys: Time,
    pub public: Time,
    pub deps: BTreeSet<NodeId>,
    /// Nodes that chose this value without being part of it.
    pub control: BTreeSet<NodeId>,
    /// Revealed early by `oracle`.
    pub oracle: bool,
    /// Computed in binary64, so unusable where exact numbers are declared.
    pub real: bool,
    /// Depends on a formal parameter, whose sources only a caller knows.
    pub open: bool,
}

impl Grade {
    fn join(&mut self, other: &Grade) {
        self.sources.extend(&other.sources);
        self.phys.join(&other.phys);
        self.public.join(&other.public);
        self.deps.extend(&other.deps);
        self.control.extend(&other.control);
        self.oracle |= other.oracle;
        self.real |= other.real;
        self.open |= other.open;
    }

    fn with(mut self, other: &Grade) -> Grade {
        self.join(other);
        self
    }

    /// The same dependencies, as a guard.
    fn as_control(&self) -> Grade {
        let mut guard = self.clone();
        guard.control.append(&mut guard.deps);
        guard.real = false;
        guard
    }

    fn at(mut self, phys: Time, public: Time) -> Grade {
        self.phys = phys;
        self.public = public;
        self
    }

    fn through(mut self, node: NodeId) -> Grade {
        self.deps = BTreeSet::from([node]);
        self.control.clear();
        self
    }
}

/// An abstract value. Products and sums keep separate grades per part.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Val {
    Leaf {
        grade: Grade,
        /// The date this is, when known.
        term: Option<Term>,
    },
    Product(Vec<Val>),
    Sum {
        tag: Grade,
        arms: BTreeMap<String, Vec<Val>>,
        /// Horizon of a `By`.
        bound: Option<Term>,
    },
    List {
        length: Grade,
        item: Box<Val>,
        /// First and last possible date of an increasing list of dates.
        range: Option<(Term, Term)>,
    },
    Event {
        grade: Grade,
        phys: Time,
        public: Time,
    },
}

/// The three ways to go through a list.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Loop {
    /// The last state.
    Fold,
    /// Every state after the start.
    Scan,
    /// One result per item, without a state.
    Map,
}

impl Loop {
    fn name(self) -> &'static str {
        match self {
            Loop::Fold => "fold",
            Loop::Scan => "scan",
            Loop::Map => "map",
        }
    }
}

impl Val {
    fn leaf(grade: Grade) -> Val {
        Val::Leaf { grade, term: None }
    }

    fn total(&self) -> Grade {
        let mut grade = Grade::default();
        self.each(&mut |g| grade.join(g));
        grade
    }

    fn each(&self, visit: &mut impl FnMut(&Grade)) {
        match self {
            Val::Leaf { grade, .. } | Val::Event { grade, .. } => visit(grade),
            Val::Product(items) => items.iter().for_each(|v| v.each(visit)),
            Val::Sum { tag, arms, .. } => {
                visit(tag);
                arms.values().flatten().for_each(|v| v.each(visit));
            }
            Val::List { length, item, .. } => {
                visit(length);
                item.each(visit);
            }
        }
    }

    fn map(&mut self, change: &mut impl FnMut(&mut Grade)) {
        match self {
            Val::Leaf { grade, .. } | Val::Event { grade, .. } => change(grade),
            Val::Product(items) => items.iter_mut().for_each(|v| v.map(change)),
            Val::Sum { tag, arms, .. } => {
                change(tag);
                arms.values_mut().flatten().for_each(|v| v.map(change));
            }
            Val::List { length, item, .. } => {
                change(length);
                item.map(change);
            }
        }
    }

    fn joined(mut self, guard: &Grade) -> Val {
        if *guard != Grade::default() {
            self.map(&mut |g| g.join(guard));
        }
        self
    }

    fn term(&self) -> Option<Term> {
        match self {
            Val::Leaf { term, .. } => *term,
            _ => None,
        }
    }

    /// Grade of everything a pattern looks at to decide whether it matches.
    fn tested(&self, pattern: &Pattern, hir: &hir::Program) -> Grade {
        let nested = |name: &str, args: &[Pattern]| {
            let known = match self {
                Val::Sum { arms, .. } => arms.get(name),
                _ => None,
            };
            let mut grade = self.tag();
            for (i, arg) in args.iter().enumerate() {
                if let Some(part) = known.and_then(|k| k.get(i)) {
                    grade.join(&part.tested(arg, hir));
                }
            }
            grade
        };
        match &pattern.kind {
            PatternKind::Variant { variant, args } => nested(&hir.symbol(*variant).id, args),
            PatternKind::BuiltinVariant { variant, args } => nested(variant.name(), args),
            PatternKind::Tuple(items) => {
                let mut grade = Grade::default();
                for (i, item) in items.iter().enumerate() {
                    grade.join(&self.part(i).tested(item, hir));
                }
                grade
            }
            PatternKind::Bool(_) => self.tag(),
            _ => Grade::default(),
        }
    }

    /// Grade of the outermost choice a value makes.
    fn tag(&self) -> Grade {
        match self {
            Val::Sum { tag, .. } => tag.clone(),
            other => other.total(),
        }
    }

    fn part(&self, index: usize) -> Val {
        match self {
            Val::Product(items) if index < items.len() => items[index].clone(),
            other => Val::leaf(other.total()),
        }
    }

    fn join(a: Val, b: Val) -> Val {
        match (a, b) {
            (Val::Leaf { mut grade, term }, Val::Leaf { grade: other, term: second }) => {
                grade.join(&other);
                Val::Leaf { grade, term: term.filter(|t| Some(*t) == second) }
            }
            (Val::Product(a), Val::Product(b)) if a.len() == b.len() => {
                Val::Product(a.into_iter().zip(b).map(|(a, b)| Val::join(a, b)).collect())
            }
            (
                Val::Sum { mut tag, mut arms, bound },
                Val::Sum { tag: other, arms: more, bound: second },
            ) => {
                tag.join(&other);
                for (name, args) in more {
                    match arms.remove(&name) {
                        Some(known) if known.len() == args.len() => {
                            let joined =
                                known.into_iter().zip(args).map(|(a, b)| Val::join(a, b)).collect();
                            arms.insert(name, joined);
                        }
                        _ => {
                            arms.insert(name, args);
                        }
                    }
                }
                Val::Sum { tag, arms, bound: if bound == second { bound } else { None } }
            }
            (
                Val::List { mut length, item, range },
                Val::List { length: other, item: second, range: more },
            ) => {
                length.join(&other);
                let item = Box::new(Val::join(*item, *second));
                Val::List { length, item, range: if range == more { range } else { None } }
            }
            (
                Val::Event { mut grade, mut phys, mut public },
                Val::Event { grade: g, phys: p, public: q },
            ) => {
                grade.join(&g);
                phys.join(&p);
                public.join(&q);
                Val::Event { grade, phys, public }
            }
            (a, b) => Val::leaf(a.total().with(&b.total())),
        }
    }
}

/// Prepared inputs shared by every evaluation.
pub(crate) struct Tables<'c, 'a> {
    pub env: &'c Env<'a>,
    pub ledger: &'c Ledger,
    pub tables: &'c BTreeMap<Owner, Table>,
    pub now_lo: Option<i64>,
    pub now_hi: Option<i64>,
}

#[derive(Clone)]
struct Frame<'c> {
    owner: Owner,
    module: ModuleId,
    scope: &'c Scope,
    table: &'c Table,
    locals: Vec<Option<Val>>,
}

type Called = (Val, BTreeSet<NodeId>);

pub(crate) struct Flow<'c, 'a> {
    cx: &'c Tables<'c, 'a>,
    pub graph: Graph,
    clock: Clock,
    frame: Frame<'c>,
    memo: HashMap<(SymbolId, Vec<Val>, Grade), Called>,
    /// Priors bound around the current expression, innermost last.
    priors: Vec<(SymbolId, Grade)>,
    /// Observations made so far, which condition the final result.
    observed: BTreeSet<NodeId>,
    /// Laws and events already drawn at each closed address.
    drawn: BTreeMap<String, (Const, String, ModuleId, Span)>,
    /// What each hole met here has to satisfy.
    pub needs: BTreeMap<(Owner, SiteId), Need>,
    /// The key and the two unknown dates of each hole, by index.
    holes: Vec<((Owner, SiteId), [Term; 2])>,
    /// An exact check, where everything must stay rational and finite.
    exact: bool,
    depth: u32,
    steps: u32,
    pub diagnostics: Vec<Diagnostic>,
}

/// Limits on nesting through calls and on total work.
const MAX_NESTING: u32 = 400;
const MAX_STEPS: u32 = 2_000_000;
/// Rounds a fold may take to settle. Each one adds a dependency to some part
/// of the state, so only a very wide state needs many.
const MAX_ROUNDS: u32 = 1_000;

impl<'c, 'a> Flow<'c, 'a> {
    pub fn new(
        cx: &'c Tables<'c, 'a>,
        owner: Owner,
        module: ModuleId,
        scope: &'c Scope,
        exact: bool,
    ) -> Self {
        let clock = Clock { now_lo: cx.now_lo, now_hi: cx.now_hi, ..Clock::default() };
        let mut flow = Flow {
            cx,
            graph: Graph::default(),
            clock,
            frame: Frame {
                owner,
                module,
                scope,
                table: &cx.tables[&owner],
                locals: vec![None; scope.locals.len()],
            },
            memo: HashMap::new(),
            priors: Vec::new(),
            observed: BTreeSet::new(),
            drawn: BTreeMap::new(),
            needs: BTreeMap::new(),
            holes: Vec::new(),
            exact,
            depth: 0,
            steps: 0,
            diagnostics: Vec::new(),
        };
        flow.frame.locals.truncate(scope.locals.len());
        flow
    }

    // ---- diagnostics --------------------------------------------------

    fn report(
        &mut self,
        code: Code,
        span: Span,
        message: impl Into<String>,
        label: impl Into<String>,
        extend: impl FnOnce(Diagnostic) -> Diagnostic,
    ) {
        let d = extend(self.cx.env.error(self.frame.module, code, span, message, label));
        let repeated = self.diagnostics.iter().any(|o| o.repeats(&d));
        if !repeated {
            self.diagnostics.push(d);
        }
    }

    /// Requires `time` to be settled by `limit`, or explains what is late.
    fn settled(
        &mut self,
        grade: &Grade,
        coordinate: &Time,
        limit: Term,
        span: Span,
        message: &str,
        help: &[&str],
    ) -> bool {
        for atom in &coordinate.atoms {
            if let (Some((hole, public)), false) =
                (self.clock.hole(*atom), self.clock.no_later(*atom, limit))
            {
                let need = self.needs.entry(self.holes[hole as usize].0).or_default();
                let limits = if public { &mut need.public } else { &mut need.happened };
                limits.insert(self.clock.show_term(limit));
            }
        }
        if self.clock.by(coordinate, limit) != Order::Unproved {
            return true;
        }
        let available = self.clock.show(coordinate);
        let required = self.clock.show_term(limit);
        let culprit = self.culprit(grade, limit);
        let proof = if coordinate.hidden {
            "Nothing makes it public.".to_string()
        } else {
            format!("Cannot prove {available} <= {required}.")
        };
        let undated_now = !coordinate.hidden
            && (coordinate.atoms.iter().any(|t| *t == Term::NOW) || limit == Term::NOW);
        let related = culprit.map(|id| {
            let node = self.graph.node(id);
            (self.cx.env.source(node.module), node.span, node.symbol.clone())
        });
        self.report(
            Code::EClairvoyance,
            span,
            format!("{message} {proof}"),
            if coordinate.hidden { "hidden".into() } else { format!("available at {available}") },
            |mut d| {
                d = d.context("required", required).context("available", available);
                if let Some((file, span, symbol)) = related {
                    d = d.related(file, span, format!("depends on `{symbol}`"));
                    d = d.context("path", symbol);
                }
                for line in help {
                    d = d.help(*line);
                }
                if undated_now {
                    d = d.help(
                        "If the run date bounds this, say so: `require now <= date(\"...\");`.",
                    );
                }
                d
            },
        );
        false
    }

    /// The nearest node that is not public by `limit`.
    fn culprit(&self, grade: &Grade, _limit: Term) -> Option<NodeId> {
        let direct = grade.deps.iter().chain(&grade.control);
        let all = self.graph.ancestors(direct.copied());
        let rank = |id: &NodeId| match self.graph.node(*id).kind {
            NodeKind::Sample | NodeKind::Shadow | NodeKind::Scenario => 0,
            NodeKind::Believe => 1,
            NodeKind::Reducer | NodeKind::Data | NodeKind::Measure => 2,
            _ => 9,
        };
        all.into_iter()
            .filter(|id| rank(id) < 9 && self.graph.node(*id).epoch != "static")
            .min_by_key(|id| (rank(id), std::cmp::Reverse(*id)))
    }

    // ---- graph --------------------------------------------------------

    fn show(&self, ty: &Ty) -> String {
        ty.schema(self.cx.env.hir)
    }

    #[allow(clippy::too_many_arguments)]
    fn node(
        &mut self,
        kind: NodeKind,
        expr: &Expr,
        symbol: impl Into<String>,
        grade: &Grade,
        inputs: BTreeSet<Input>,
        effects: &[&str],
        policy: Option<SymbolId>,
    ) -> NodeId {
        let node = Node {
            kind,
            site: self.frame.scope.site(expr.site).id.clone(),
            symbol: symbol.into(),
            module: self.frame.module,
            span: expr.span,
            owner: Some(self.frame.owner),
            unit: self.show(self.frame.table.ty(expr)),
            epoch: self.clock.show_epoch(&grade.phys, &grade.public),
            sources: grade.sources.clone(),
            effects: effects.iter().map(|e| e.to_string()).collect(),
            policy,
            inputs,
        };
        self.graph.intern(node)
    }

    fn inputs(parts: &[(&Grade, &'static str, EdgeKind)]) -> BTreeSet<Input> {
        let mut inputs = BTreeSet::new();
        for (grade, port, kind) in parts {
            inputs.extend(grade.deps.iter().map(|n| Input { from: *n, port, kind: *kind }));
            // What an agent sees includes how it was selected.
            let (port, kind) = match kind {
                EdgeKind::Information => (*port, *kind),
                _ => ("guard", EdgeKind::Control),
            };
            let guard = |n: &NodeId| Input { from: *n, port, kind };
            inputs.extend(grade.control.iter().map(guard));
        }
        inputs
    }

    fn declared(&mut self, id: SymbolId, kind: NodeKind, unit: String) -> NodeId {
        let symbol = self.cx.env.hir.symbol(id);
        let sources = match kind {
            NodeKind::Source(_) | NodeKind::Data => {
                self.cx.ledger.symbols.get(&id).copied().into_iter().collect()
            }
            _ => BTreeSet::new(),
        };
        let data = kind == NodeKind::Data;
        let inputs = if data { self.source_inputs(&sources) } else { BTreeSet::new() };
        self.graph.intern(Node {
            kind,
            site: symbol.id.clone(),
            symbol: symbol.id.clone(),
            module: symbol.module,
            span: symbol.span,
            owner: None,
            unit,
            epoch: if data { "now".into() } else { "static".into() },
            sources,
            effects: if data { vec![format!("Data<{}>", symbol.id)] } else { Vec::new() },
            policy: (kind == NodeKind::Policy).then_some(id),
            inputs,
        })
    }

    fn source_inputs(&mut self, sources: &BTreeSet<u32>) -> BTreeSet<Input> {
        let nodes: Vec<NodeId> = sources.iter().map(|s| self.source(*s)).collect();
        nodes
            .into_iter()
            .map(|from| Input { from, port: "source", kind: EdgeKind::Evidence })
            .collect()
    }

    fn source(&mut self, index: u32) -> NodeId {
        let source = &self.cx.ledger.sources[index as usize];
        self.graph.intern(Node {
            kind: NodeKind::Source(index),
            site: source.id.clone(),
            symbol: source.id.clone(),
            module: source.module,
            span: source.span,
            owner: None,
            unit: source.kind.as_str().into(),
            epoch: "static".into(),
            sources: BTreeSet::from([index]),
            effects: Vec::new(),
            policy: None,
            inputs: BTreeSet::new(),
        })
    }

    fn marked(&mut self, value: Val, source: u32) -> Val {
        let node = self.source(source);
        let mut added = Grade::default();
        added.sources.insert(source);
        added.deps.insert(node);
        value.joined(&added)
    }

    // ---- entry points -------------------------------------------------

    /// Checks a definition by itself, with inputs that callers will supply.
    pub fn isolated(&mut self, params: &[Param], body: &Expr, ret: Option<&hir::Type>) {
        let open = || Grade { open: true, ..Grade::default() };
        let mut symbols = Vec::new();
        for param in params {
            let ty = self.frame.table.local(param.local).clone();
            let mut value = Val::leaf(open());
            if ty.base() == Ty::Date {
                let name = self.frame.scope.local(param.local).name.clone();
                let symbol = Symbol { name, origin: Origin::Param, lo: None, hi: None };
                value = Val::Leaf { grade: open(), term: Some(self.clock.symbol(symbol)) };
            }
            symbols.push(value);
        }
        for (param, value) in params.iter().zip(symbols) {
            self.frame.locals[param.local.0 as usize] = Some(value);
        }
        for param in params {
            if let Some((phys, public)) = self.written_epoch(&param.ty, &Grade::default()) {
                let slot = &mut self.frame.locals[param.local.0 as usize];
                if let Some(value) = slot.take() {
                    let declared = Grade::default().at(phys, public);
                    *slot = Some(value.joined(&declared));
                }
            }
        }
        let value = self.eval(body, &Grade::default());
        if let Some(ret) = ret {
            self.contract(ret, &value, &Grade::default(), None);
        }
    }

    /// Evaluates a query and closes the graph with one final node.
    pub fn root(&mut self, expr: &Expr, name: &str) {
        let value = self.eval(expr, &Grade::default());
        let mut grade = value.total();
        if (grade.oracle || !self.observed.is_empty()) && !self.compared(&grade) {
            self.report(
                Code::EClairvoyance,
                expr.span,
                "`oracle` reveals the future, so it works only inside a comparison.",
                "outside a comparison",
                |d| d.help("Measure what the information is worth: compare `under(...)` with and without it."),
            );
        }
        let mut inputs = Self::inputs(&[(&grade, "value", EdgeKind::Value)]);
        inputs.extend(self.evidence(&mut grade));
        let node = self.node(NodeKind::Report, expr, name, &grade, inputs, &[], None);
        self.graph.root = Some(node);
        self.graph.prune();
    }

    /// Comparisons discharge the oracles they contain.
    fn compared(&self, grade: &Grade) -> bool {
        // Walk back without passing through reducers.
        let mut queue: Vec<NodeId> =
            grade.deps.iter().chain(&grade.control).chain(&self.observed).copied().collect();
        let mut seen = BTreeSet::new();
        while let Some(id) = queue.pop() {
            let node = self.graph.node(id);
            if node.kind == NodeKind::Oracle {
                return false;
            }
            if node.kind == NodeKind::Reducer && node.policy.is_some() || !seen.insert(id) {
                continue;
            }
            queue.extend(node.inputs.iter().map(|i| i.from));
        }
        true
    }

    /// Hands the observations so far to the reducer they condition, together
    /// with everything they were made from.
    fn evidence(&mut self, grade: &mut Grade) -> BTreeSet<Input> {
        let observed = std::mem::take(&mut self.observed);
        for id in &observed {
            grade.sources.extend(&self.graph.node(*id).sources);
        }
        observed
            .into_iter()
            .map(|from| Input { from, port: "evidence", kind: EdgeKind::Evidence })
            .collect()
    }

    // ---- contracts ----------------------------------------------------

    /// Coordinates a written `@ epoch` stands for.
    fn written_epoch(&mut self, ty: &hir::Type, pc: &Grade) -> Option<(Time, Time)> {
        let epoch = ty.epoch.as_ref()?;
        if matches!(&epoch.kind, ExprKind::Builtin(b) if b.name() == "hidden") {
            return Some((Time::default(), Time::hidden()));
        }
        match self.event(epoch, pc) {
            Val::Event { phys, public, .. } => Some((phys, public)),
            _ => None,
        }
    }

    /// Enforces the epoch, provenance and domain written on a boundary.
    fn contract(
        &mut self,
        ty: &hir::Type,
        value: &Val,
        pc: &Grade,
        call: Option<(ModuleId, Span)>,
    ) {
        let grade = value.total().with(&pc.as_control());
        let call = call.map(|(module, span)| (self.cx.env.source(module), span));
        if let Some((_, public)) = self.written_epoch(ty, pc) {
            let limit = public.atoms.iter().next_back().copied();
            if let (false, Some(limit)) = (public.hidden, limit) {
                let message = "This value is promised by a date it does not meet.";
                self.settled(
                    &grade,
                    &grade.public.clone(),
                    limit,
                    ty.span,
                    message,
                    &["Promise a later date, or depend only on information available by then."],
                );
            }
        }
        if let Some(allowed) = &ty.standing {
            let atoms = grade.public.atoms.iter();
            let holes: BTreeSet<u32> =
                atoms.filter_map(|t| self.clock.hole(*t)).map(|(hole, _)| hole).collect();
            for hole in holes {
                let key = self.holes[hole as usize].0;
                self.needs.entry(key).or_default().only(allowed);
            }
            let source = grade
                .sources
                .iter()
                .map(|s| &self.cx.ledger.sources[*s as usize])
                .find(|s| !allowed.contains(&s.kind));
            if let Some(source) = source {
                let kind = source.kind.as_str();
                let kinds = allowed.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(", ");
                let (id, file, at) =
                    (source.id.clone(), self.cx.env.source(source.module), source.span);
                self.report(
                    Code::EProvenance,
                    ty.span,
                    format!("This value must rest only on {{{kinds}}}, but it depends on a {kind}."),
                    format!("depends on a {kind}"),
                    |mut d| {
                        d = d
                            .related(file, at, format!("this {kind}"))
                            .context("source", id)
                            .context("allowed", kinds);
                        if let Some((file, span)) = call {
                            d = d.related(file, span, "called with these inputs");
                        }
                        d.help("The choice between results counts too. Widen the set, or use `introduces` to limit only what the function adds.")
                    },
                );
            }
        }
        let declared = self.cx.env.resolve(self.frame.module, ty, true, &mut Vec::new());
        self.domain(&declared, &grade, ty.span);
    }

    /// Stops binary64 values where exact ones are declared or required.
    fn domain(&mut self, declared: &Ty, grade: &Grade, span: Span) {
        let has =
            |dom: Dom| declared.has(&|t| matches!(t, Ty::Num(d, _) | Ty::Prob(d) if *d == dom));
        if self.exact && has(Dom::Real) {
            self.simulated(span, "`Real` is binary64");
        } else if has(Dom::Rat) && grade.real {
            self.report(
                Code::EType,
                span,
                "This is declared exact, but its value comes from binary64 arithmetic.",
                "not exact",
                |d| {
                    d.context("expected", "Rat").context("found", "Real").help(
                        "Declare it `Real`, or leave out the process or law that needs simulation.",
                    )
                },
            );
        }
    }

    fn simulated(&mut self, span: Span, what: &str) {
        self.report(
            Code::EType,
            span,
            format!("An exact check cannot use this: {what}."),
            "needs simulation",
            |d| {
                d.context("expected", "Rat").help(
                    "Use `check estimate` or `check always`, or declare the numbers `Rat` and draw from finite laws.",
                )
            },
        );
    }

    // ---- evaluation ---------------------------------------------------

    fn eval(&mut self, expr: &Expr, pc: &Grade) -> Val {
        self.steps += 1;
        if self.depth >= MAX_NESTING || self.steps >= MAX_STEPS {
            let (limit, usage) = if self.depth >= MAX_NESTING {
                (MAX_NESTING, "nesting")
            } else {
                (MAX_STEPS, "steps")
            };
            // Report once: every enclosing call would only repeat it.
            if !self.diagnostics.iter().any(|d| d.code == Code::EBudget) {
                self.report(
                    Code::EBudget,
                    expr.span,
                    "This model calls through too many levels to analyze.",
                    "analysis stopped here",
                    |d| {
                        d.context("limit", limit.to_string())
                            .context("usage", usage)
                            .help("Merge some of the small functions along this path.")
                    },
                );
            }
            return Val::leaf(Grade::default());
        }
        self.depth += 1;
        let value = self.eval_inner(expr, pc);
        self.depth -= 1;
        value
    }

    fn eval_all(&mut self, args: &[Expr], pc: &Grade) -> Vec<Val> {
        args.iter().map(|a| self.eval(a, pc)).collect()
    }

    fn constant_date(&self, expr: &Expr) -> Option<Term> {
        match self.frame.table.constant(expr) {
            Some(Const::Date(day)) => Some(Term::date(*day)),
            _ => None,
        }
    }

    fn eval_inner(&mut self, expr: &Expr, pc: &Grade) -> Val {
        match &expr.kind {
            ExprKind::Local(id) => self.frame.locals[id.0 as usize]
                .clone()
                .unwrap_or_else(|| Val::leaf(Grade::default())),
            ExprKind::Symbol(id) => self.symbol(*id, expr),
            ExprKind::Builtin(b) => match b.name() {
                "now" => Val::Leaf { grade: Grade::default(), term: Some(Term::NOW) },
                "latent" | "hidden" => self.event(expr, pc),
                "None" => Val::Sum {
                    tag: Grade::default(),
                    arms: BTreeMap::from([("None".into(), Vec::new())]),
                    bound: None,
                },
                "pi" | "EULER" => {
                    if self.exact {
                        self.simulated(expr.span, "this constant is irrational");
                    }
                    Val::leaf(Grade { real: true, ..Grade::default() })
                }
                _ => Val::leaf(Grade::default()),
            },
            ExprKind::ReadData(id) => {
                let ty = self.frame.table.ty(expr).clone();
                self.read(*id, &ty)
            }
            ExprKind::Field { base, name } => {
                let ty = self.frame.table.ty(base).clone();
                let value = self.eval(base, pc);
                let index = match &ty {
                    Ty::Nominal(id) | Ty::Peek(id) => match self.cx.env.sig(*id) {
                        Sig::Struct { fields, .. } => fields.iter().position(|(n, _)| n == name),
                        _ => None,
                    },
                    _ => None,
                };
                value.part(index.unwrap_or(usize::MAX))
            }
            ExprKind::Call { callee, args } => self.call(callee, args, expr, pc),
            ExprKind::Perform { op, args } => self.perform(*op, args, expr, pc),
            ExprKind::Handle { handler, args } => self.handle(*handler, args, expr, pc),
            ExprKind::Decide { epoch, policy, view } => self.act(epoch, *policy, view, expr, pc),
            ExprKind::Update { prior, log, variance, .. } => {
                if self.exact && self.frame.table.sampled.contains(&expr.site) {
                    self.simulated(expr.span, "this posterior has no closed form");
                }
                let prior = self.eval(prior, pc).total();
                let log = self.eval(log, pc).total();
                let mut grade = prior.clone().with(&log);
                let variance = variance.as_ref().map(|v| self.eval(v, pc).total());
                let mut inputs = Self::inputs(&[
                    (&prior, "prior", EdgeKind::Value),
                    (&log, "log", EdgeKind::Evidence),
                    (&pc.as_control(), "guard", EdgeKind::Control),
                ]);
                if let Some(variance) = &variance {
                    grade.join(variance);
                    inputs.extend(Self::inputs(&[(variance, "variance", EdgeKind::Value)]));
                }
                grade.join(&pc.as_control());
                if let Some(source) = self.cx.ledger.sites.get(&(self.frame.owner, expr.site)) {
                    let sources = BTreeSet::from([*source]);
                    inputs.extend(self.source_inputs(&sources));
                    grade.sources.insert(*source);
                }
                let node = self.node(NodeKind::Fit, expr, "update", &grade, inputs, &[], None);
                Val::leaf(grade.through(node))
            }
            ExprKind::Belief { value, epoch } => self.belief(value, epoch, expr, pc),
            ExprKind::Prim { op: Prim::Index, args } => {
                let values = self.eval_all(args, pc);
                Self::picked(&values[0], &values[1].total())
            }
            ExprKind::Prim { op: Prim::Joined, args } => {
                let values = self.eval_all(args, pc);
                let (lists, list) = Self::rows(&values[0]);
                let (each, item) = Self::rows(&list);
                let length = lists.with(&each).with(&values[1].total());
                Val::List { length, item: Box::new(item), range: None }
            }
            ExprKind::Prim { op, args } => {
                let values = self.eval_all(args, pc);
                let mut grade = Grade::default();
                values.iter().for_each(|v| grade.join(&v.total()));
                let term = self.constant_date(expr).or_else(|| {
                    let days = |e: &Expr| match self.frame.table.constant(e) {
                        Some(Const::Num(n)) => n.to_i64(),
                        _ => None,
                    };
                    match op {
                        Prim::Add => values[0]
                            .term()
                            .zip(days(&args[1]))
                            .or_else(|| values[1].term().zip(days(&args[0])))
                            .and_then(|(t, n)| t.shift(n)),
                        Prim::Sub => {
                            values[0].term().zip(days(&args[1])).and_then(|(t, n)| t.shift(-n))
                        }
                        _ => None,
                    }
                });
                if matches!(op, Prim::Eq | Prim::Ne) {
                    self.same_bound(&values, args);
                }
                Val::Leaf { grade, term }
            }
            ExprKind::Case { scrutinee, arms, .. } => {
                let on = self.eval(scrutinee, pc);
                let mut tested = Grade::default();
                arms.iter().for_each(|a| tested.join(&on.tested(&a.pattern, self.cx.env.hir)));
                let guard = tested.as_control();
                let inner = pc.clone().with(&guard);
                let mut result: Option<Val> = None;
                for arm in arms {
                    let mark = self.clock.facts.len();
                    if let PatternKind::Bool(truth) = arm.pattern.kind {
                        self.assume(scrutinee, truth);
                    }
                    self.bind(&arm.pattern, on.clone());
                    let value = self.eval(&arm.body, &inner);
                    self.clock.facts.truncate(mark);
                    result = Some(match result {
                        None => value,
                        Some(before) => {
                            if let (
                                Val::Sum { bound: Some(a), .. },
                                Val::Sum { bound: Some(b), .. },
                            ) = (&before, &value)
                            {
                                self.pooled(*a, *b, arm.body.span);
                            }
                            Val::join(before, value)
                        }
                    });
                }
                result.unwrap_or_else(|| Val::leaf(Grade::default())).joined(&guard)
            }
            ExprKind::Block { lets, result } => {
                for statement in lets {
                    let mut value = self.eval(&statement.value, pc);
                    if let Some(ty) = &statement.ty {
                        self.contract(ty, &value, pc, None);
                    }
                    if let PatternKind::Bind(local) = statement.pattern.kind {
                        value = self.named(value, local, &statement.value);
                    }
                    self.bind(&statement.pattern, value);
                }
                self.eval(result, pc)
            }
            ExprKind::Tuple(items) => Val::Product(self.eval_all(items, pc)),
            ExprKind::List(items) => {
                let values = self.eval_all(items, pc);
                let terms: Option<Vec<Term>> = values.iter().map(Val::term).collect();
                let sorted =
                    terms.filter(|t| t.windows(2).all(|w| self.clock.no_later(w[0], w[1])));
                let range = sorted.and_then(|t| Some((*t.first()?, *t.last()?)));
                let item = values.into_iter().reduce(Val::join);
                Val::List {
                    length: Grade::default(),
                    item: Box::new(item.unwrap_or_else(|| Val::leaf(Grade::default()))),
                    range,
                }
            }
            ExprKind::Record { ty, fields, .. } => {
                let order: Vec<String> = match self.cx.env.sig(*ty) {
                    Sig::Struct { fields, .. } => fields.iter().map(|(n, _)| n.clone()).collect(),
                    _ => Vec::new(),
                };
                let mut values = vec![None; order.len()];
                for (name, value) in fields {
                    let value = self.eval(value, pc);
                    if let Some(i) = order.iter().position(|n| n == name) {
                        values[i] = Some(value);
                    }
                }
                let empty = || Val::leaf(Grade::default());
                Val::Product(values.into_iter().map(|v| v.unwrap_or_else(empty)).collect())
            }
            ExprKind::Hole => self.hole(expr),
            _ => Val::leaf(Grade::default()),
        }
    }

    /// A value with unknown dates. Each limit they meet is what the hole needs.
    fn hole(&mut self, expr: &Expr) -> Val {
        let key = (self.frame.owner, expr.site);
        let known = self.holes.iter().find(|(k, _)| *k == key).map(|(_, dates)| *dates);
        let [happened, public] = known.unwrap_or_else(|| {
            let index = self.holes.len() as u32;
            let mut date = |public| {
                let origin = Origin::Hole { index, public };
                self.clock.symbol(Symbol { name: "the hole".into(), origin, lo: None, hi: None })
            };
            let dates = [date(false), date(true)];
            self.holes.push((key, dates));
            self.needs.entry(key).or_default();
            dates
        });
        let grade = Grade { open: true, ..Grade::default() };
        let grade = grade.at(Time::at(happened), Time::at(public));
        let term = (self.frame.table.ty(expr).base() == Ty::Date).then_some(public);
        Val::Leaf { grade, term }
    }

    /// Gives a computed scalar a node of its own, so the graph shows its name.
    fn named(&mut self, value: Val, local: LocalId, expr: &Expr) -> Val {
        let Val::Leaf { grade, term } = value else { return value };
        if grade.deps.len() + grade.control.len() < 2 {
            return Val::Leaf { grade, term };
        }
        let name = self.frame.scope.local(local).name.clone();
        let inputs = Self::inputs(&[(&grade, "value", EdgeKind::Value)]);
        let node = self.node(NodeKind::Operation, expr, name, &grade, inputs, &[], None);
        Val::Leaf { grade: grade.through(node), term }
    }

    fn assume(&mut self, cond: &Expr, truth: bool) {
        match &cond.kind {
            ExprKind::Prim { op: Prim::Not, args } => self.assume(&args[0], !truth),
            ExprKind::Case { scrutinee, arms, origin: hir::CaseOrigin::And } if truth => {
                self.assume(scrutinee, true);
                self.assume(&arms[0].body, true);
            }
            ExprKind::Prim { op, args } if args.len() == 2 => {
                if self.frame.table.ty(&args[0]).base() != Ty::Date {
                    return;
                }
                let quiet = |flow: &mut Self, e: &Expr| match &e.kind {
                    // Only names and constants, so nothing is evaluated twice.
                    ExprKind::Local(id) => {
                        flow.frame.locals[id.0 as usize].as_ref().and_then(Val::term)
                    }
                    ExprKind::Builtin(b) if b.name() == "now" => Some(Term::NOW),
                    _ => flow.constant_date(e),
                };
                let (Some(a), Some(b)) = (quiet(self, &args[0]), quiet(self, &args[1])) else {
                    return;
                };
                let facts = match (op, truth) {
                    (Prim::Le, true) | (Prim::Gt, false) => vec![(Some(a), Some(b))],
                    (Prim::Ge, true) | (Prim::Lt, false) => vec![(Some(b), Some(a))],
                    (Prim::Lt, true) | (Prim::Ge, false) => vec![(a.shift(1), Some(b))],
                    (Prim::Gt, true) | (Prim::Le, false) => vec![(b.shift(1), Some(a))],
                    (Prim::Eq, true) | (Prim::Ne, false) => {
                        vec![(Some(a), Some(b)), (Some(b), Some(a))]
                    }
                    _ => Vec::new(),
                };
                self.clock.facts.extend(facts.into_iter().filter_map(|(a, b)| a.zip(b)));
            }
            _ => {}
        }
    }

    fn pooled(&mut self, a: Term, b: Term, span: Span) {
        if a == b {
            return;
        }
        let (first, second) = (self.clock.show_term(a), self.clock.show_term(b));
        self.report(
            Code::EHorizon,
            span,
            format!("These results stop watching at different times: {first} and {second}."),
            format!("bounded by {second}"),
            |d| {
                d.context("bounds", format!("{first}, {second}"))
                    .help("Compute both with one horizon before combining them.")
            },
        );
    }

    fn same_bound(&mut self, values: &[Val], args: &[Expr]) {
        if let [Val::Sum { bound: Some(a), .. }, Val::Sum { bound: Some(b), .. }] = values {
            self.pooled(*a, *b, args[1].span);
        }
    }

    fn bind(&mut self, pattern: &Pattern, value: Val) {
        match &pattern.kind {
            PatternKind::Bind(id) => self.frame.locals[id.0 as usize] = Some(value),
            PatternKind::Tuple(items) => {
                for (i, item) in items.iter().enumerate() {
                    self.bind(item, value.part(i));
                }
            }
            PatternKind::Record { ty, fields } => {
                let order: Vec<String> = match self.cx.env.sig(*ty) {
                    Sig::Struct { fields, .. } => fields.iter().map(|(n, _)| n.clone()).collect(),
                    _ => Vec::new(),
                };
                for (name, local) in fields {
                    let index = order.iter().position(|n| n == name).unwrap_or(usize::MAX);
                    self.frame.locals[local.0 as usize] = Some(value.part(index));
                }
            }
            PatternKind::Variant { variant, args } => {
                let name = self.cx.env.hir.symbol(*variant).id.clone();
                self.bind_arm(&name, args, &value);
            }
            PatternKind::BuiltinVariant { variant, args } => {
                self.bind_arm(variant.name(), args, &value);
            }
            _ => {}
        }
    }

    fn bind_arm(&mut self, name: &str, args: &[Pattern], value: &Val) {
        for (i, arg) in args.iter().enumerate() {
            let part = match value {
                Val::Sum { arms, tag, .. } => match arms.get(name).and_then(|a| a.get(i)) {
                    Some(part) => part.clone(),
                    None => Val::leaf(tag.clone()),
                },
                other => Val::leaf(other.total()),
            };
            self.bind(arg, part);
        }
    }

    /// Runs `inner` in another declaration's scope.
    fn within<X>(&mut self, id: SymbolId, inner: impl FnOnce(&mut Self) -> X) -> X {
        let symbol = self.cx.env.hir.symbol(id);
        let owner = Owner::Symbol(id);
        let frame = Frame {
            owner,
            module: symbol.module,
            scope: &symbol.scope,
            table: &self.cx.tables[&owner],
            locals: vec![None; symbol.scope.locals.len()],
        };
        let outer = std::mem::replace(&mut self.frame, frame);
        let result = inner(self);
        self.frame = outer;
        result
    }

    fn symbol(&mut self, id: SymbolId, _expr: &Expr) -> Val {
        let symbol = self.cx.env.hir.symbol(id);
        match &symbol.def {
            Definition::Const { value, .. } => {
                let key = (id, Vec::new(), Grade::default());
                if let Some((value, _)) = self.memo.get(&key) {
                    return value.clone();
                }
                let own = self.cx.ledger.symbols.get(&id).copied();
                let mut result = self.within(id, |f| {
                    let mut result = f.eval(value, &Grade::default());
                    if let Val::Leaf { term, .. } = &mut result {
                        *term = f.constant_date(value).or(*term);
                    }
                    if let Definition::Const { ty: Some(ty), .. } = &symbol.def {
                        f.contract(ty, &result, &Grade::default(), None);
                    }
                    result
                });
                if let Some(source) = own {
                    result = self.marked(result, source);
                }
                if uncertain(self.cx.env, id) {
                    result = self.within(id, |f| {
                        if f.exact {
                            f.simulated(value.span, "this range is a continuous law");
                        }
                        let mut grade = result.total();
                        grade.public = Time::hidden();
                        grade.real = true;
                        let inputs = Self::inputs(&[(&grade, "law", EdgeKind::Value)]);
                        let name = symbol.id.clone();
                        let node = f.node(
                            NodeKind::Believe,
                            value,
                            name,
                            &grade,
                            inputs,
                            &["Believe"],
                            None,
                        );
                        Val::leaf(grade.through(node))
                    });
                }
                self.memo.insert(key, (result.clone(), BTreeSet::new()));
                result
            }
            Definition::Variant { args, .. } if args.is_empty() => {
                let plain = match symbol.def {
                    Definition::Variant { parent, .. } => self.cx.env.is_plain_enum(parent),
                    _ => true,
                };
                if plain {
                    return Val::leaf(Grade::default());
                }
                Val::Sum {
                    tag: Grade::default(),
                    arms: BTreeMap::from([(symbol.id.clone(), Vec::new())]),
                    bound: None,
                }
            }
            _ => Val::leaf(Grade::default()),
        }
    }

    fn read(&mut self, id: SymbolId, ty: &Ty) -> Val {
        let unit = self.show(ty);
        let node = self.declared(id, NodeKind::Data, unit);
        let mut grade = Grade::default().at(Time::at(Term::NOW), Time::at(Term::NOW));
        grade.sources = self.cx.ledger.symbols.get(&id).copied().into_iter().collect();
        grade.deps.insert(node);
        grade.real = ty.has(&|t| matches!(t, Ty::Num(Dom::Real, _) | Ty::Prob(Dom::Real)));
        if grade.real && self.exact {
            let span = self.cx.env.hir.symbol(id).span;
            let module =
                std::mem::replace(&mut self.frame.module, self.cx.env.hir.symbol(id).module);
            self.simulated(span, "this hook holds binary64 numbers");
            self.frame.module = module;
        }
        match ty {
            Ty::List(_) => {
                Val::List { length: grade.clone(), item: Box::new(Val::leaf(grade)), range: None }
            }
            _ => Val::leaf(grade),
        }
    }

    // ---- calls --------------------------------------------------------

    fn call(&mut self, callee: &Expr, args: &[Expr], expr: &Expr, pc: &Grade) -> Val {
        match &callee.kind {
            ExprKind::Symbol(id) => {
                let values = self.eval_all(args, pc);
                match &self.cx.env.hir.symbol(*id).def {
                    Definition::Fn(_) => self.apply(*id, values, expr.span, pc),
                    _ => Val::Sum {
                        tag: Grade::default(),
                        arms: BTreeMap::from([(self.cx.env.hir.symbol(*id).id.clone(), values)]),
                        bound: None,
                    },
                }
            }
            ExprKind::Builtin(b) => self.builtin(*b, args, expr, pc),
            ExprKind::Lambda { params, body } => {
                let values = self.eval_all(args, pc);
                for (param, value) in params.iter().zip(values) {
                    self.frame.locals[param.0 as usize] = Some(value);
                }
                self.eval(body, pc)
            }
            // `T.check(x)` yields `None` or the value.
            _ => {
                let grade = self.eval_all(args, pc).iter().fold(Grade::default(), |mut g, v| {
                    g.join(&v.total());
                    g
                });
                Val::Sum {
                    arms: BTreeMap::from([
                        ("None".into(), Vec::new()),
                        ("Some".into(), vec![Val::leaf(grade.clone())]),
                    ]),
                    tag: grade,
                    bound: None,
                }
            }
        }
    }

    fn apply(&mut self, id: SymbolId, args: Vec<Val>, span: Span, pc: &Grade) -> Val {
        let key = (id, args, pc.clone());
        if self.priors.is_empty()
            && let Some((value, observed)) = self.memo.get(&key)
        {
            self.observed.extend(observed);
            return value.clone();
        }
        let Definition::Fn(function) = &self.cx.env.hir.symbol(id).def else {
            return Val::leaf(Grade::default());
        };
        let caller = self.frame.module;
        let before = std::mem::take(&mut self.observed);
        let value = self.within(id, |f| {
            for (param, value) in function.params.iter().zip(&key.1) {
                f.frame.locals[param.local.0 as usize] = Some(value.clone());
            }
            for (param, value) in function.params.iter().zip(&key.1) {
                f.contract(&param.ty, value, &Grade::default(), Some((caller, span)));
            }
            let value = f.eval(&function.body, pc);
            f.contract(&function.ret, &value, pc, Some((caller, span)));
            value
        });
        let value = self.declared_real(id, value);
        let made = std::mem::replace(&mut self.observed, before);
        self.observed.extend(&made);
        if self.priors.is_empty() {
            self.memo.insert(key, (value.clone(), made));
        }
        value
    }

    /// A result declared `Real` is binary64 from then on.
    fn declared_real(&self, id: SymbolId, value: Val) -> Val {
        match self.cx.env.sig(id) {
            Sig::Fn { ret, .. } if ret.has(&|t| matches!(t, Ty::Num(Dom::Real, _))) => {
                value.joined(&Grade { real: true, ..Grade::default() })
            }
            _ => value,
        }
    }

    /// Marks a result of binary64 type, which an exact check cannot use.
    fn inexact_result(&mut self, grade: &mut Grade, name: &str, expr: &Expr) {
        let ty = self.frame.table.ty(expr);
        if ty.has(&|t| matches!(t, Ty::Num(Dom::Real, _))) {
            if self.exact {
                self.simulated(expr.span, &format!("`{name}` is binary64"));
            }
            grade.real = true;
        }
    }

    fn builtin(&mut self, builtin: Builtin, args: &[Expr], expr: &Expr, pc: &Grade) -> Val {
        if let Some((kind, _)) = marker(expr) {
            let value = self.eval(&args[0], pc);
            let source = self.cx.ledger.sites.get(&(self.frame.owner, expr.site)).copied();
            debug_assert!(source.is_some(), "every {kind:?} is in the ledger");
            return match source {
                Some(source) => self.marked(value, source),
                None => value,
            };
        }
        match builtin.name() {
            "date" => Val::Leaf { grade: Grade::default(), term: self.constant_date(expr) },
            "hidden_at" => self.event(expr, pc),
            "Some" => {
                let value = self.eval(&args[0], pc);
                Val::Sum {
                    tag: Grade::default(),
                    arms: BTreeMap::from([("Some".into(), vec![value])]),
                    bound: None,
                }
            }
            "by" => {
                let bound = self.eval(&args[0], pc);
                let value = self.eval(&args[1], pc);
                let payload = match &value {
                    Val::Sum { arms, .. } => arms
                        .get("Some")
                        .and_then(|a| a.first())
                        .cloned()
                        .unwrap_or_else(|| Val::leaf(Grade::default())),
                    other => Val::leaf(other.total()),
                };
                // Whether it was reached depends on the date and the bound.
                let tag = value.tag().with(&payload.total()).with(&bound.total());
                Val::Sum {
                    tag,
                    arms: BTreeMap::from([
                        ("Reached".into(), vec![payload]),
                        ("Pending".into(), Vec::new()),
                    ]),
                    bound: bound.term(),
                }
            }
            "reached" => Val::leaf(self.eval(&args[0], pc).tag()),
            "weekdays" | "months" => {
                let values = self.eval_all(args, pc);
                let mut grade = Grade::default();
                values.iter().for_each(|v| grade.join(&v.total()));
                let range = values[0].term().zip(values[1].term());
                let item = Box::new(Val::leaf(grade.clone()));
                Val::List { length: grade, item, range }
            }
            // Binary64 results, unless a power of exact values stayed exact.
            "exp" | "ln" | "sqrt" | "pow" | "normal_cdf" | "normal_icdf" => {
                let values = self.eval_all(args, pc);
                let mut grade = Grade::default();
                values.iter().for_each(|v| grade.join(&v.total()));
                self.inexact_result(&mut grade, builtin.name(), expr);
                Val::leaf(grade)
            }
            "fold" => self.fold(Loop::Fold, args, expr, pc),
            "scan" => self.fold(Loop::Scan, args, expr, pc),
            "map" => self.fold(Loop::Map, args, expr, pc),
            "get" => {
                let values = self.eval_all(args, pc);
                let index = values[1].total();
                let (length, _) = Self::rows(&values[0]);
                Val::Sum {
                    tag: length.with(&index),
                    arms: BTreeMap::from([
                        ("None".into(), Vec::new()),
                        ("Some".into(), vec![Self::picked(&values[0], &index)]),
                    ]),
                    bound: None,
                }
            }
            "window" => {
                let values = self.eval_all(args, pc);
                let chosen = values[1].total().with(&values[2].total());
                let length = values[2].total();
                let item = Box::new(Self::picked(&values[0], &chosen));
                Val::List { length, item, range: None }
            }
            // Which position is drawn depends on how many there are, not on
            // what they hold.
            "UniformIndex" | "WeightedIndex" | "WindowStart" => {
                let values = self.eval_all(args, pc);
                let (length, _) = Self::rows(&values[0]);
                Val::leaf(values[1..].iter().fold(length, |g, v| g.with(&v.total())))
            }
            "GaussianCopula" => {
                if self.exact {
                    self.simulated(
                        expr.span,
                        "`GaussianCopula` links its parts through normal scores",
                    );
                }
                let values = self.eval_all(args, pc);
                let mut grade = Grade { real: true, ..Grade::default() };
                values.iter().for_each(|v| grade.join(&v.total()));
                Val::leaf(grade)
            }
            "peek" => self.eval(&args[0], pc),
            "simplex" => match &args[0].kind {
                ExprKind::List(items) => Val::Product(self.eval_all(items, pc)),
                _ => self.eval(&args[0], pc),
            },
            "as_of_cut" => self.cut(args, expr, pc),
            "assert_eq" | "within" => {
                // Expected constants stay out of the model's provenance.
                let expected = builtin.name() == "assert_eq"
                    || args[1..].iter().all(|a| crate::infer::closed(a).is_ok());
                let kept = if expected { 1 } else { args.len() };
                let mut grade = Grade::default();
                let values = self.eval_all(&args[..kept], pc);
                values.iter().for_each(|v| grade.join(&v.total()));
                Val::leaf(grade)
            }
            "correlation" => {
                let values = self.eval_all(args, pc);
                let mut grade = Grade::default();
                values.iter().for_each(|v| grade.join(&v.total()));
                self.reduced("correlation", grade, expr, pc)
            }
            "monotone_increasing" => {
                let grid = self.eval(&args[0], pc);
                let mut grade = grid.total();
                if let ExprKind::Lambda { params, body } = &args[1].kind {
                    let item = match grid {
                        Val::List { item, .. } => *item,
                        other => other,
                    };
                    self.frame.locals[params[0].0 as usize] = Some(item);
                    grade.join(&self.eval(body, pc).total());
                }
                Val::leaf(grade)
            }
            _ => {
                let mut grade = Grade::default();
                let values = self.eval_all(args, pc);
                values.iter().for_each(|v| grade.join(&v.total()));
                Val::leaf(grade)
            }
        }
    }

    /// The length of a list and a value that stands for each of its items.
    fn rows(list: &Val) -> (Grade, Val) {
        match list {
            Val::List { length, item, .. } => (length.clone(), (**item).clone()),
            other => (other.total(), Val::leaf(other.total())),
        }
    }

    /// One item, chosen by `index`. Each part keeps its own sources and gains
    /// those of the choice.
    fn picked(list: &Val, index: &Grade) -> Val {
        let (length, mut item) = Self::rows(list);
        strip_terms(&mut item, &|_| true);
        item.joined(&index.clone().with(&length).as_control())
    }

    // ---- folds --------------------------------------------------------

    fn fold(&mut self, kind: Loop, args: &[Expr], expr: &Expr, pc: &Grade) -> Val {
        let list = self.eval(&args[0], pc);
        let start = match kind {
            Loop::Map => Val::leaf(Grade::default()),
            _ => self.eval(&args[1], pc),
        };
        let step = &args[args.len() - 1];
        let ExprKind::Lambda { params, body } = &step.kind else { return start };
        let (state_name, item_name) = match params.as_slice() {
            [item] => (None, *item),
            [state, item] => (Some(*state), *item),
            _ => return start,
        };
        let (length, item, range) = match list {
            Val::List { length, item, range } => (length, *item, range),
            other => (other.total(), Val::leaf(other.total()), None),
        };
        let name = self.frame.scope.local(item_name).name.clone();
        // Everything decided on one tick is known by that tick. The state
        // entering it was settled on the tick before.
        let symbol = |name: String, lo, hi| Symbol { name, origin: Origin::Loop, lo, hi };
        let day = range.map(|(lo, hi)| self.clock.symbol(symbol(name.clone(), Some(lo), Some(hi))));
        let earlier =
            day.map(|day| self.clock.symbol(symbol(format!("the {name} before"), None, Some(day))));
        let mut entering = start.total().with(&length.as_control());
        entering.join(&item.total());
        // The guard may rest on sources of an outer fold.
        entering.join(&pc.as_control());
        let inputs = Self::inputs(&[
            (&start.total(), "start", EdgeKind::Value),
            (&length, "items", EdgeKind::Value),
            (&item.total(), "items", EdgeKind::Value),
            (&pc.as_control(), "guard", EdgeKind::Control),
        ]);
        let entry = self.node(NodeKind::Step, step, name, &entering, inputs, &[], None);
        // What depends on the step carries all of the step's sources, or the
        // graph would lose one when a result ignores the item or the start.
        let through = |mut value: Val| {
            value.map(&mut |g| {
                *g = std::mem::take(g).through(entry);
                g.sources.extend(&entering.sources);
            });
            value
        };
        let mut item = through(item);
        if let (Val::Leaf { term, .. }, Some(day)) = (&mut item, day) {
            *term = Some(day);
        }
        // Whether this tick runs at all depends on the length of the list.
        let guard = through(Val::leaf(length.clone())).total().as_control();
        let inner = pc.clone().with(&guard);
        // A date computed on one tick is unordered with those of the next, even
        // though the same expressions computed both. One unbounded date stands
        // for all past ones, so the states are finitely many.
        let past = self.clock.opaque();
        let ticks = [day, earlier].map(|t| t.map(|t| t.base));
        let first = self.clock.symbols.len() as u32;
        let shift = |value: &mut Val, to: Option<Term>, clock: &Clock| {
            let tick = |base: Base| ticks.contains(&Some(base));
            let made = |base: Base| {
                matches!(base, Base::Sym(id) if id >= first)
                    && clock.hole(Term { base, days: 0 }).is_none()
            };
            let map = |t: Term| match t.base {
                base if tick(base) => to.and_then(|to| to.shift(t.days)),
                base if made(base) => Some(past),
                _ => None,
            };
            value.map(&mut |g| {
                g.phys.substitute(map);
                g.public.substitute(map);
            });
            strip_terms(value, &|base| tick(base) || made(base));
        };
        let mut state = through(start.clone());
        let mut result;
        let mut rounds = 0;
        loop {
            if let Some(name) = state_name {
                self.frame.locals[name.0 as usize] = Some(state.clone());
            }
            self.frame.locals[item_name.0 as usize] = Some(item.clone());
            result = self.eval(body, &inner);
            if state_name.is_none() {
                break;
            }
            let mut next = result.clone();
            shift(&mut next, earlier, &self.clock);
            let next = Val::join(state.clone(), through(next));
            if next == state {
                break;
            }
            state = next;
            rounds += 1;
            if rounds == MAX_ROUNDS {
                self.unsettled(expr.span);
                break;
            }
        }
        shift(&mut result, range.map(|(_, hi)| hi), &self.clock);
        let after = if kind == Loop::Fold { Val::join(start, result) } else { result };
        let mut total = after.total().with(&length);
        total.deps.insert(entry);
        total.sources.extend(&entering.sources);
        let inputs = Self::inputs(&[(&total, "step", EdgeKind::Value)]);
        let node = self.node(NodeKind::Fold, expr, kind.name(), &total, inputs, &[], None);
        let mut after = after.joined(&length.as_control());
        after.map(&mut |g| {
            *g = std::mem::take(g).through(node);
            g.sources.extend(&total.sources);
        });
        if kind == Loop::Fold {
            return after;
        }
        strip_terms(&mut after, &|_| true);
        Val::List { length, item: Box::new(after), range: None }
    }

    fn unsettled(&mut self, span: Span) {
        self.report(
            Code::EBudget,
            span,
            "What this fold carries keeps changing from step to step, so its timing is unknown.",
            "analysis stopped here",
            |d| {
                d.context("limit", MAX_ROUNDS.to_string())
                    .context("usage", "fold rounds")
                    .help("Carry fewer values, or split the fold in two.")
            },
        );
    }

    // ---- time and effects ---------------------------------------------

    /// Evaluates a draw's timing.
    fn event(&mut self, expr: &Expr, pc: &Grade) -> Val {
        let dated = |flow: &mut Self, expr: &Expr, hidden: bool| {
            let value = flow.eval(expr, pc);
            let term = value.term().unwrap_or_else(|| flow.clock.opaque());
            let public = if hidden { Time::hidden() } else { Time::at(term) };
            Val::Event { grade: value.total(), phys: Time::at(term), public }
        };
        match &expr.kind {
            ExprKind::Builtin(b) if b.name() == "latent" => Val::Event {
                grade: Grade::default(),
                phys: Time::default(),
                public: Time::hidden(),
            },
            ExprKind::Builtin(b) if b.name() == "hidden" => {
                self.report(
                    Code::EClairvoyance,
                    expr.span,
                    "`hidden` does not say when this happens.",
                    "no date",
                    |d| {
                        d.help("For something that happens on a day but stays unseen, write `hidden_at(day)`.")
                            .help("For background noise without a date, write `latent`.")
                    },
                );
                Val::Event {
                    grade: Grade::default(),
                    phys: Time::default(),
                    public: Time::hidden(),
                }
            }
            ExprKind::Call { callee, args } if matches!(&callee.kind, ExprKind::Builtin(b) if b.name() == "hidden_at") => {
                dated(self, &args[0], true)
            }
            _ if self.frame.table.ty(expr).base() == Ty::Date => dated(self, expr, false),
            _ => match self.eval(expr, pc) {
                event @ Val::Event { .. } => event,
                other => Val::Event {
                    grade: other.total(),
                    phys: Time::default(),
                    public: Time::hidden(),
                },
            },
        }
    }

    /// Refuses laws an exact check cannot enumerate.
    fn finite(&mut self, law: &Expr) -> bool {
        let continuous = match self.frame.table.ty(law) {
            Ty::Dist(item) => {
                matches!(item.base(), Ty::Num(..))
                    && !matches!(&law.kind, ExprKind::Call { callee, .. }
                        if matches!(&callee.kind, ExprKind::Builtin(b) if b.name() == "Categorical"))
            }
            _ => false,
        } && !matches!(law.kind, ExprKind::Hole);
        if continuous && self.exact {
            self.simulated(law.span, "a draw from this law has infinitely many outcomes");
        }
        !continuous
    }

    fn draw_once(&mut self, key: &Expr, law: &Expr, event: String) {
        let (Some(key_value), Some(value)) =
            (self.frame.table.constant(key), self.frame.table.constant(law))
        else {
            return;
        };
        let namespace = self.namespace();
        let address = format!("{namespace} {key_value:?}");
        let found = (value.clone(), event, self.frame.module, law.span);
        match self.drawn.get(&address) {
            None => {
                self.drawn.insert(address, found);
            }
            Some((law_before, event_before, module, span))
                if *law_before != found.0 || *event_before != found.1 =>
            {
                let (file, span) = (self.cx.env.source(*module), *span);
                self.report(
                    Code::EKey,
                    key.span,
                    "This key already names a draw with a different law or release.",
                    "conflicting draw",
                    |d| {
                        d.related(file, span, "first law").context("namespace", namespace).help(
                            "Give each draw its own key. To compare thresholds on one draw, sample `Uniform01()` once and compare.",
                        )
                    },
                );
            }
            Some(_) => {}
        }
    }

    fn namespace(&self) -> String {
        let hir = self.cx.env.hir;
        match self.frame.owner {
            Owner::Symbol(id) => match &hir.symbol(id).def {
                Definition::Fn(f) => f.draw_namespace.clone(),
                Definition::Policy(p) => p.draw_namespace.clone(),
                _ => hir.module(self.frame.module).path.clone(),
            },
            _ => hir.module(self.frame.module).path.clone(),
        }
    }

    fn key_name(&self, key: &Expr) -> String {
        match &key.kind {
            ExprKind::Str(text) => text.clone(),
            ExprKind::Tuple(items) => items.first().map_or("draw".into(), |k| self.key_name(k)),
            _ => "draw".into(),
        }
    }

    fn perform(&mut self, op: Builtin, args: &[Expr], expr: &Expr, pc: &Grade) -> Val {
        let guard = pc.as_control();
        match op.name() {
            "sample" => {
                let key = self.eval(&args[0], pc).total();
                let law = self.eval(&args[1], pc).total();
                let Val::Event { grade: when, phys, public } = self.event(&args[2], pc) else {
                    return Val::leaf(law);
                };
                if let Some(day) = phys.atoms.iter().next_back().copied() {
                    let cause = law.clone().with(&key).with(&when);
                    let message = format!(
                        "This draw happens at {}, but what it depends on happens later.",
                        self.clock.show_term(day)
                    );
                    self.settled(&cause, &cause.phys.clone(), day, args[1].span, &message, &[
                        "Date the draw no earlier than its causes. For undated noise write `latent`.",
                    ]);
                }
                let release = self.clock.show_epoch(&phys, &public);
                self.draw_once(&args[0], &args[1], release);
                let finite = self.finite(&args[1]);
                let mut grade = law.clone().with(&key).with(&when).with(&guard);
                grade.phys.join(&phys);
                grade.public.join(&public);
                grade.real |= !finite;
                let inputs = Self::inputs(&[
                    (&law, "law", EdgeKind::Value),
                    (&key, "key", EdgeKind::Control),
                    (&when, "release", EdgeKind::Control),
                    (&guard, "guard", EdgeKind::Control),
                ]);
                let name = self.key_name(&args[0]);
                let node =
                    self.node(NodeKind::Sample, expr, name, &grade, inputs, &["Sample"], None);
                Val::leaf(grade.through(node))
            }
            "believe" => {
                let key = self.eval(&args[0], pc).total();
                let law = self.eval(&args[1], pc).total();
                let finite = self.finite(&args[1]);
                let mut grade = law.clone().with(&key).with(&guard);
                grade.public.join(&Time::hidden());
                grade.real |= !finite;
                let inputs = Self::inputs(&[
                    (&law, "law", EdgeKind::Value),
                    (&key, "key", EdgeKind::Control),
                    (&guard, "guard", EdgeKind::Control),
                ]);
                let name = self.key_name(&args[0]);
                let node =
                    self.node(NodeKind::Believe, expr, name, &grade, inputs, &["Believe"], None);
                Val::leaf(grade.through(node))
            }
            "ar1" => {
                if self.exact {
                    self.simulated(expr.span, "`ar1` is a continuous process");
                }
                let values = self.eval_all(args, pc);
                let mut grade = guard.clone();
                values.iter().for_each(|v| grade.join(&v.total()));
                let day = values[2].term().unwrap_or_else(|| self.clock.opaque());
                let inputs = Self::inputs(&[
                    (&values[3].total(), "persistence", EdgeKind::Value),
                    (&grade.as_control(), "guard", EdgeKind::Control),
                ]);
                grade.phys.join(&Time::at(day));
                grade.public.join(&Time::at(day));
                grade.real = true;
                let name = self.key_name(&args[0]);
                let node =
                    self.node(NodeKind::Sample, expr, name, &grade, inputs, &["Sample"], None);
                Val::leaf(grade.through(node))
            }
            "scenario" => {
                let ExprKind::Symbol(axis) = args[0].kind else {
                    return Val::leaf(guard);
                };
                let prior = self.priors.iter().rev().find(|(id, _)| *id == axis).cloned();
                let name = self.cx.env.hir.symbol(axis).id.clone();
                let mut grade = guard.clone();
                grade.public.join(&Time::hidden());
                let (kind, effect) = match &prior {
                    Some((_, weights)) => {
                        grade.join(weights);
                        (NodeKind::Believe, "Believe".to_string())
                    }
                    None => (NodeKind::Scenario, format!("Scenario<{name}>")),
                };
                let mut parts = vec![(&guard, "guard", EdgeKind::Control)];
                if let Some((_, weights)) = &prior {
                    parts.push((weights, "prior", EdgeKind::Value));
                }
                let inputs = Self::inputs(&parts);
                let node = self.node(kind, expr, name, &grade, inputs, &[&effect], None);
                Val::leaf(grade.through(node))
            }
            "observe" => {
                let weight = self.eval(&args[0], pc).total();
                let grade = weight.clone().with(&guard);
                let inputs = Self::inputs(&[
                    (&weight, "weight", EdgeKind::Value),
                    (&guard, "guard", EdgeKind::Control),
                ]);
                let node = self.node(
                    NodeKind::Observation,
                    expr,
                    "observe",
                    &grade,
                    inputs,
                    &["Observe"],
                    None,
                );
                self.observed.insert(node);
                Val::leaf(Grade::default())
            }
            "shadow" => {
                let ExprKind::Symbol(policy) = args[0].kind else {
                    return Val::leaf(guard);
                };
                let view = self.eval(&args[1], pc);
                let natural = self.natural(policy, view.clone());
                let link = self.declared(policy, NodeKind::Policy, "policy".into());
                let mut grade = view.total().with(&natural).with(&guard);
                grade.public.join(&Time::hidden());
                let mut inputs = Self::inputs(&[
                    (&view.total(), "view", EdgeKind::Information),
                    (&natural, "natural", EdgeKind::Value),
                    (&guard, "guard", EdgeKind::Control),
                ]);
                inputs.insert(Input { from: link, port: "policy", kind: EdgeKind::Linkage });
                let name = &self.cx.env.hir.symbol(policy).id;
                let effect = format!("Link<{name}>");
                let node = self.node(
                    NodeKind::Shadow,
                    expr,
                    name.clone(),
                    &grade,
                    inputs,
                    &[&effect],
                    Some(policy),
                );
                Val::leaf(grade.through(node))
            }
            "measure" => self.measure(args, expr, pc),
            _ => Val::leaf(guard),
        }
    }

    /// Dependencies of a policy's own body at one view.
    fn natural(&mut self, policy: SymbolId, view: Val) -> Grade {
        let Definition::Policy(p) = &self.cx.env.hir.symbol(policy).def else {
            return Grade::default();
        };
        self.within(policy, |f| {
            f.frame.locals[p.param.local.0 as usize] = Some(view);
            f.eval(&p.body, &Grade::default()).total()
        })
    }

    /// The field of a written record that is not public by `day`, or
    /// all of it.
    fn late<'e>(&self, view: &'e Expr, seen: &Val, day: Term) -> (&'e Expr, Grade) {
        let parts: Vec<(&Expr, Val)> = match &view.kind {
            ExprKind::Record { ty, fields, .. } => match self.cx.env.sig(*ty) {
                Sig::Struct { fields: order, .. } => {
                    let index = |name: &String| order.iter().position(|(n, _)| n == name);
                    fields.iter().filter_map(|(n, e)| Some((e, seen.part(index(n)?)))).collect()
                }
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        let unproved = |v: &Val| self.clock.by(&v.total().public, day) == Order::Unproved;
        match parts.into_iter().find(|(_, v)| unproved(v)) {
            Some((part, value)) => self.late(part, &value, day),
            None => (view, seen.total()),
        }
    }

    fn act(&mut self, epoch: &Expr, policy: SymbolId, view: &Expr, expr: &Expr, pc: &Grade) -> Val {
        let when = self.eval(epoch, pc);
        let day = when.term().unwrap_or_else(|| self.clock.opaque());
        let seen = self.eval(view, pc);
        let name = self.cx.env.hir.symbol(policy).name.clone();
        let shown = self.clock.show_term(day);
        let total = seen.total();
        let help = [
            "If the choice can wait, move its date.",
            "Otherwise pass something known by then: a public draw, or a `measure` of the hidden value.",
        ];
        let message = format!("`{name}` must choose at {shown}, but its view comes later.");
        let (late, part) = self.late(view, &seen, day);
        let mut fine = self.settled(&part, &part.public, day, late.span, &message, &help);
        if fine {
            let message =
                format!("Whether `{name}` acts at {shown} depends on something not known then.");
            fine = self.settled(
                pc,
                &pc.public.clone(),
                day,
                expr.span,
                &message,
                &["Move the choice before the branch, or branch on public information."],
            );
        }
        if fine {
            let date = when.total();
            let message = "The date of this choice depends on something not known by then.";
            self.settled(&date, &date.public.clone(), day, epoch.span, message, &[]);
        }
        let natural = self.natural(policy, seen);
        let guard = pc.as_control().with(&when.total().as_control());
        let link = self.declared(policy, NodeKind::Policy, "policy".into());
        let mut grade = total.clone().with(&natural).with(&guard);
        grade = grade.at(Time::at(day), Time::at(day));
        let own: BTreeSet<u32> = self.cx.ledger.symbols.get(&policy).copied().into_iter().collect();
        grade.sources.extend(&own);
        let own = self.source_inputs(&own);
        let mut inputs = Self::inputs(&[
            (&total, "view", EdgeKind::Information),
            (&natural, "natural", EdgeKind::Value),
            (&guard, "guard", EdgeKind::Control),
        ]);
        inputs.insert(Input { from: link, port: "policy", kind: EdgeKind::Intervention });
        inputs.extend(own);
        let id = &self.cx.env.hir.symbol(policy).id;
        let effect = format!("Decide<{id}>");
        let node = self.node(
            NodeKind::Decision,
            expr,
            id.clone(),
            &grade,
            inputs,
            &[&effect],
            Some(policy),
        );
        Val::leaf(grade.through(node))
    }

    fn measure(&mut self, args: &[Expr], expr: &Expr, pc: &Grade) -> Val {
        let ExprKind::Symbol(sensor) = args[0].kind else {
            return Val::leaf(pc.as_control());
        };
        let Definition::Sensor(descriptor) = &self.cx.env.hir.symbol(sensor).def else {
            return Val::leaf(pc.as_control());
        };
        let name = self.cx.env.hir.symbol(sensor).name.clone();
        let key = self.eval(&args[1], pc).total();
        let input = self.eval(&args[2], pc);
        let latent = input.total();
        let release = self.eval(&args[3], pc);
        let day = release.term().unwrap_or_else(|| self.clock.opaque());
        let shown = self.clock.show_term(day);
        let guard = pc.as_control();
        let mut fine = true;
        if latent.oracle {
            fine = false;
            self.report(
                Code::EClairvoyance,
                args[2].span,
                format!("`{name}` cannot read an oracle. A sensor reports things that happened."),
                "revealed by `oracle`",
                |d| d,
            );
        }
        let aggregate = self
            .graph
            .ancestors(latent.deps.union(&latent.control).copied())
            .into_iter()
            .find(|id| self.graph.node(*id).kind == NodeKind::Reducer);
        if let (true, Some(id)) = (fine, aggregate) {
            let node = self.graph.node(id);
            let (file, span) = (self.cx.env.source(node.module), node.span);
            fine = false;
            self.report(
                Code::EClairvoyance,
                args[2].span,
                format!("`{name}` cannot publish a result computed over many worlds."),
                "not something one world contains",
                |d| {
                    d.related(file, span, "averaged here")
                        .help("Measure a draw or a linked read from this world.")
                },
            );
        }
        if fine {
            // Only the input itself may cross from hidden to public. This comes
            // first, since an input computed under a late guard is late too.
            let mut setting = key.clone().with(&guard).with(&release.total());
            setting.control.append(&mut setting.deps);
            let message = format!(
                "Whether and how `{name}` reports at {shown} depends on something not known then."
            );
            fine = self.settled(
                &setting,
                &setting.public.clone(),
                day,
                expr.span,
                &message,
                &["Choose the key, date and occasion of a measurement from public information."],
            );
        }
        if fine {
            let message = format!("`{name}` reports at {shown}, before its input has happened.");
            fine = self.settled(
                &latent,
                &latent.phys.clone(),
                day,
                args[2].span,
                &message,
                &["Release the reading after the event it reads."],
            );
        }
        let kernel = self.within(sensor, |f| {
            f.frame.locals[descriptor.param.local.0 as usize] = Some(input);
            f.eval(&descriptor.body, &Grade::default()).total()
        });
        let mut grade = kernel.clone().with(&latent).with(&key).with(&guard);
        grade.join(&release.total().as_control());
        let original = self.clock.show_epoch(&latent.phys, &latent.public);
        // The instrument's own draw, then the published reading.
        let mut noise = Grade { sources: kernel.sources.clone(), ..Grade::default() };
        noise.public = Time::hidden();
        let site = self.frame.scope.site(expr.site).id.clone();
        let unit = self.show(self.frame.table.ty(expr));
        let draw = self.graph.intern(Node {
            kind: NodeKind::Sample,
            site: format!("{site}/noise"),
            symbol: format!("{name} noise"),
            module: self.frame.module,
            span: expr.span,
            owner: Some(self.frame.owner),
            unit,
            epoch: self.clock.show_epoch(&noise.phys, &noise.public),
            sources: BTreeSet::new(),
            effects: vec!["Sample".into()],
            policy: None,
            inputs: BTreeSet::new(),
        });
        grade = grade.at(Time::at(day), Time::at(day));
        // Refused above, so the root need not repeat it.
        grade.oracle = false;
        let mut inputs = Self::inputs(&[
            (&latent, "latent", EdgeKind::Value),
            (&key, "key", EdgeKind::Control),
            (&release.total(), "release", EdgeKind::Control),
            (&guard, "guard", EdgeKind::Control),
        ]);
        let own: BTreeSet<NodeId> = kernel.deps.difference(&latent.deps).copied().collect();
        inputs.extend(own.into_iter().map(|from| Input {
            from,
            port: "kernel",
            kind: EdgeKind::Value,
        }));
        inputs.insert(Input { from: draw, port: "noise", kind: EdgeKind::Noise });
        let id = self.cx.env.hir.symbol(sensor).id.clone();
        let node =
            self.node(NodeKind::Measure, expr, id.clone(), &grade, inputs, &["Sample"], None);
        if fine {
            let rationale = descriptor.rationale.clone();
            self.report(
                Code::WDeclassify,
                expr.span,
                format!("`{name}` makes hidden state public at {shown}: \"{rationale}\"."),
                "published here",
                |d| {
                    d.context("sensor", id)
                        .context("rationale", rationale)
                        .context("original", original)
                        .context("release", shown)
                        .help("Keep it only if a real instrument publishes this by then.")
                },
            );
        }
        Val::leaf(grade.through(node))
    }

    fn cut(&mut self, args: &[Expr], expr: &Expr, pc: &Grade) -> Val {
        let series = self.eval(&args[0], pc).total();
        let date = self.eval(&args[1], pc);
        let day = date.term().unwrap_or_else(|| self.clock.opaque());
        let when = date.total();
        let guard = pc.as_control();
        let setting = when.as_control().with(&guard);
        let message = "The date and occasion of this cut depend on something not known by then.";
        let fine = self.settled(
            &setting,
            &setting.public.clone(),
            day,
            expr.span,
            message,
            &["Choose the cut from public information."],
        );
        if fine && self.clock.by(&Time::at(day), Term::NOW) == Order::Unproved {
            let shown = self.clock.show_term(day);
            self.report(
                Code::EClairvoyance,
                args[1].span,
                format!("The log ends at the run date. Cannot prove {shown} <= now."),
                "may be after the run date",
                |d| {
                    d.context("required", "now").context("available", shown.clone()).help(format!(
                        "If the run is always later, say so: `require now >= date(\"{shown}\");`."
                    ))
                },
            );
        }
        let mut grade = series.clone().with(&setting);
        grade = grade.at(Time::at(day), Time::at(day));
        let inputs = Self::inputs(&[
            (&series, "series", EdgeKind::Evidence),
            (&setting, "cut", EdgeKind::Control),
        ]);
        let node = self.node(NodeKind::Operation, expr, "as_of_cut", &grade, inputs, &[], None);
        let grade = grade.through(node);
        Val::List { length: grade.clone(), item: Box::new(Val::leaf(grade)), range: None }
    }

    fn belief(&mut self, value: &Expr, epoch: &Expr, expr: &Expr, pc: &Grade) -> Val {
        let held = self.eval(value, pc).total();
        let when = self.eval(epoch, pc);
        let day = when.term().unwrap_or_else(|| self.clock.opaque());
        let direct = held.deps.len() == 1
            && held.deps.iter().all(|n| self.graph.node(*n).kind == NodeKind::Believe);
        let finite = self.cx.env.cardinality(self.frame.table.ty(value)).is_some();
        if !direct && !finite && !held.open {
            self.report(
                Code::EEffect,
                value.span,
                "This belief has no exact form in edition 0.",
                "neither finite nor a direct `believe` draw",
                |d| d.help("Take the belief of a value with finitely many outcomes, or of the parameter itself."),
            );
        }
        let guard = pc.as_control().with(&when.total().as_control());
        let message = "This belief is formed under conditions not known by its date.";
        self.settled(&guard, &guard.public.clone(), day, expr.span, message, &[]);
        let mut grade = held.clone().with(&guard);
        grade = grade.at(Time::at(day), Time::at(day));
        let inputs = Self::inputs(&[
            (&held, "value", EdgeKind::Information),
            (&guard, "guard", EdgeKind::Control),
        ]);
        let node = self.node(NodeKind::Reducer, expr, "belief", &grade, inputs, &[], None);
        Val::leaf(grade.through(node))
    }

    // ---- handlers -----------------------------------------------------

    /// A result over all worlds. No agent inside a world can see it.
    fn reduced(&mut self, name: &str, mut grade: Grade, expr: &Expr, pc: &Grade) -> Val {
        grade.join(&pc.as_control());
        let mut inputs = Self::inputs(&[(&grade, "outcome", EdgeKind::Value)]);
        inputs.extend(self.evidence(&mut grade));
        grade.public.join(&Time::hidden());
        let node = self.node(NodeKind::Reducer, expr, name, &grade, inputs, &[], None);
        Val::leaf(grade.through(node))
    }

    fn handle(&mut self, handler: Builtin, args: &[Expr], expr: &Expr, pc: &Grade) -> Val {
        let name = handler.name();
        match name {
            "expected" | "probability" | "never" => {
                let grade = self.eval(&args[0], pc).total();
                self.reduced(name, grade, expr, pc)
            }
            "variance" | "stddev" => {
                let mut grade = self.eval(&args[0], pc).total();
                self.inexact_result(&mut grade, name, expr);
                self.reduced(name, grade, expr, pc)
            }
            "by_scenario" => {
                let grade = self.eval(&args[1], pc).total();
                self.reduced(name, grade, expr, pc)
            }
            "natural" => self.eval(&args[1], pc),
            "assume_prior" => self.prior(args, pc),
            "oracle" => {
                let value = self.eval(&args[0], pc);
                let inner = value.total();
                let guard = pc.as_control();
                let mut grade = inner.clone().with(&guard);
                let inputs = Self::inputs(&[
                    (&inner, "revealed", EdgeKind::Information),
                    (&guard, "guard", EdgeKind::Control),
                ]);
                // The node keeps the true dates for audit.
                let node = self.node(NodeKind::Oracle, expr, name, &grade, inputs, &[], None);
                grade = grade.at(Time::default(), Time::default()).through(node);
                grade.oracle = true;
                Val::leaf(grade)
            }
            "under" => {
                let theory = match &args[0].kind {
                    ExprKind::Builtin(b) => b.name(),
                    _ => "",
                };
                self.under(theory, Some(&args[1]), &args[2], &args[3], expr, pc)
            }
            "compare_actions" => self.under("CDT", Some(&args[0]), &args[1], &args[2], expr, pc),
            "by_policy" => self.under("CDT", None, &args[0], &args[1], expr, pc),
            _ => Val::leaf(pc.as_control()),
        }
    }

    fn prior(&mut self, args: &[Expr], pc: &Grade) -> Val {
        let ExprKind::Symbol(axis) = args[0].kind else { return self.eval(&args[2], pc) };
        let name = self.cx.env.hir.symbol(axis).name.clone();
        let weights = self.eval(&args[1], pc);
        let marked = |g: &Grade| {
            g.open
                || g.sources.iter().any(|s| {
                    matches!(
                        self.cx.ledger.sources[*s as usize].kind,
                        Standing::Fact | Standing::Calibrated | Standing::Guess
                    )
                })
        };
        let covered = match &weights {
            Val::Product(items) => items.iter().all(|v| marked(&v.total())),
            other => marked(&other.total()),
        };
        if !covered {
            self.report(
                Code::EProvenance,
                args[1].span,
                format!("Every prior weight on `{name}` needs a source."),
                "unmarked weight",
                |d| d.help("Mark the whole vector: `guess(simplex([...]), \"why\")`."),
            );
        }
        if self.priors.iter().any(|(id, _)| *id == axis) {
            self.report(
                Code::EScenario,
                args[0].span,
                format!("`{name}` already has a prior here."),
                "second prior",
                |d| d.help("Keep one `assume_prior` for each scenario."),
            );
        }
        self.priors.push((axis, weights.total()));
        let value = self.eval(&args[2], pc);
        self.priors.pop();
        value
    }

    /// The parts of a comparison. `by_policy` has no rule.
    fn under(
        &mut self,
        theory: &str,
        rule: Option<&Expr>,
        search: &Expr,
        model: &Expr,
        expr: &Expr,
        pc: &Grade,
    ) -> Val {
        let Some(policy) = policy_of(search) else { return Val::leaf(pc.as_control()) };
        let name = self.cx.env.hir.symbol(policy).name.clone();
        let credal = rule.and_then(credal_of);
        let label = match (rule, credal) {
            (None, _) => format!("by_policy({name})"),
            (Some(_), Some(id)) => {
                format!("under({theory}, EAdmissible({}), {name})", self.cx.env.hir.symbol(id).name)
            }
            (Some(rule), None) => format!("under({theory}, {}, {name})", rule_name(rule)),
        };
        let mut grade = self.eval(model, pc).total();
        if let ExprKind::Call { args: grid, .. } = &search.kind {
            grade.join(&self.eval(&grid[1], pc).total());
            if let ExprKind::Symbol(candidate) = grid[2].kind {
                let theta = match self.eval(&grid[1], pc) {
                    Val::List { item, .. } => *item,
                    other => other,
                };
                let view = Val::leaf(Grade::default());
                let made = self.apply(candidate, vec![theta, view], grid[2].span, pc);
                grade.join(&made.total());
            }
        }
        if let Some(ExprKind::Call { args: level, .. }) = rule.map(|r| &r.kind) {
            for arg in level.iter().filter(|_| credal.is_none()) {
                grade.join(&self.eval(arg, pc).total());
            }
        }
        let everything: BTreeSet<NodeId> =
            grade.deps.iter().chain(&grade.control).chain(&self.observed).copied().collect();
        let inside = self.graph.ancestors(everything);
        let oracles: Vec<NodeId> =
            inside.into_iter().filter(|id| self.graph.node(*id).kind == NodeKind::Oracle).collect();
        for oracle in &oracles {
            let node = self.graph.node(*oracle).clone();
            let affected = self.graph.ancestors([*oracle]).into_iter().find(|id| {
                let node = self.graph.node(*id);
                node.policy == Some(policy)
                    && (node.kind == NodeKind::Decision
                        || theory == "FDT" && node.kind == NodeKind::Shadow)
            });
            if let Some(affected) = affected {
                let culprit = self.graph.node(affected).clone();
                let through = if culprit.kind == NodeKind::Decision {
                    format!("the choice of `{name}` itself")
                } else {
                    format!("a prediction of `{name}`, which `FDT` rewrites")
                };
                let env = self.cx.env;
                let module = std::mem::replace(&mut self.frame.module, node.module);
                self.report(
                    Code::EClairvoyance,
                    node.span,
                    format!("This oracle reveals something that depends on {through}."),
                    "not independent of the choice",
                    |d| {
                        d.related(env.source(culprit.module), culprit.span, "depends on this")
                            .related(env.source(module), expr.span, "in this comparison")
                            .context("policy", name.clone())
                            .help("An oracle may reveal only what the choice cannot change.")
                    },
                );
                self.frame.module = module;
            }
        }
        if !oracles.is_empty() {
            let related: Vec<_> = oracles
                .iter()
                .map(|id| {
                    let node = self.graph.node(*id);
                    (self.cx.env.source(node.module), node.span)
                })
                .collect();
            self.report(
                Code::WOracle,
                expr.span,
                format!("`{name}` is ranked here with information it could not have."),
                "informed benchmark",
                |mut d| {
                    for (file, span) in related.into_iter().take(3) {
                        d = d.related(file, span, "revealed early");
                    }
                    d.context("policy", name.clone())
                        .help("Read the result as the value of knowing, not as advice to follow.")
                },
            );
        }
        grade.oracle = false;
        grade.join(&pc.as_control());
        let mut inputs = Self::inputs(&[(&grade, "outcome", EdgeKind::Value)]);
        inputs.extend(self.evidence(&mut grade));
        let link = self.declared(policy, NodeKind::Policy, "policy".into());
        inputs.insert(Input { from: link, port: "candidates", kind: EdgeKind::Intervention });
        // The bounds of a credal set choose what the ranking keeps.
        let bounds = credal.and_then(|id| self.cx.ledger.symbols.get(&id).copied());
        if let Some(source) = bounds {
            grade.sources.insert(source);
            inputs.extend(self.source_inputs(&BTreeSet::from([source])));
        }
        grade.public.join(&Time::hidden());
        let node = self.node(NodeKind::Reducer, expr, label, &grade, inputs, &[], Some(policy));
        Val::leaf(grade.through(node))
    }
}

/// Forgets dates that only made sense inside a loop.
fn strip_terms(value: &mut Val, inside: &impl Fn(Base) -> bool) {
    let local = |t: &Term| inside(t.base);
    match value {
        Val::Leaf { term, .. } => *term = term.filter(|t| !local(t)),
        Val::Product(items) => items.iter_mut().for_each(|v| strip_terms(v, inside)),
        Val::Sum { arms, bound, .. } => {
            *bound = bound.filter(|t| !local(t));
            arms.values_mut().flatten().for_each(|v| strip_terms(v, inside));
        }
        Val::List { item, range, .. } => {
            *range = range.filter(|(a, b)| !local(a) && !local(b));
            strip_terms(item, inside);
        }
        Val::Event { .. } => {}
    }
}

/// Reads entry guards as bounds on the run date.
pub(crate) fn guard_bounds(
    expr: &Expr,
    table: &Table,
    lo: &mut Option<i64>,
    hi: &mut Option<i64>,
) -> Result<(), Span> {
    let is_now = |e: &Expr| matches!(&e.kind, ExprKind::Builtin(b) if b.name() == "now");
    match &expr.kind {
        ExprKind::Case { scrutinee, arms, origin: hir::CaseOrigin::And } => {
            guard_bounds(scrutinee, table, lo, hi)?;
            guard_bounds(&arms[0].body, table, lo, hi)
        }
        ExprKind::Prim { op, args } if args.len() == 2 => {
            let date = |e: &Expr| match table.constant(e) {
                Some(Const::Date(day)) => Some(*day),
                _ => None,
            };
            let ordered = matches!(op, Prim::Lt | Prim::Le | Prim::Gt | Prim::Ge | Prim::Eq);
            let (flipped, day) = match (is_now(&args[0]), is_now(&args[1])) {
                (true, false) => (false, date(&args[1])),
                (false, true) => (true, date(&args[0])),
                (false, false) if date(&args[0]).is_some() && date(&args[1]).is_some() => {
                    return if ordered { Ok(()) } else { Err(expr.span) };
                }
                _ => return Err(expr.span),
            };
            let Some(day) = day.filter(|_| ordered) else { return Err(expr.span) };
            let mut below = |day: i64| *hi = Some(hi.map_or(day, |h| h.min(day)));
            match (op, flipped) {
                (Prim::Le, false) | (Prim::Ge, true) | (Prim::Eq, _) => below(day),
                (Prim::Lt, false) | (Prim::Gt, true) => below(day - 1),
                _ => {}
            }
            let mut above = |day: i64| *lo = Some(lo.map_or(day, |l| l.max(day)));
            match (op, flipped) {
                (Prim::Ge, false) | (Prim::Le, true) | (Prim::Eq, _) => above(day),
                (Prim::Gt, false) | (Prim::Lt, true) => above(day + 1),
                _ => {}
            }
            Ok(())
        }
        _ => Err(expr.span),
    }
}
