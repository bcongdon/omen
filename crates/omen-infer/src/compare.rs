//! `under`: builds the outcome law of every candidate, then ranks them.
//!
//! CDT and FDT run the model once per candidate in each world, on shared draws.
//! EDT runs the natural model once and conditions on what the agent did.

use crate::calc::{Column, order};
use crate::engine::{Beliefs, Engine, Evidence, Scenario, Setup, Worlds, not_a_study, score};
use omen_diag::{Code, Phase};
use omen_mir::{Comparison, ComparisonId, Layout, Module, Rank, Search, Theory, TypeId};
use omen_types::{Constraint, Rational, feasible};
use omen_vm::{
    Belief, Closure, Fault, Machine, Mode, Num, Plan, Role, Run, Scales, Stop, Val, Wide, each,
};
use std::sync::Arc;

/// Marks a world that skipped the decision.
pub const SKIPPED: u32 = u32::MAX;

pub struct Candidate {
    pub plan: Plan,
    pub label: String,
    /// What `best` returns: the action for a `Unit` view, and else the table.
    pub value: Val,
}

/// What `by_policy` leaves for its report: a model to run for each candidate.
pub struct Facets {
    pub comparison: ComparisonId,
    pub model: Closure,
    pub candidates: Vec<Candidate>,
}

impl Facets {
    pub fn read(value: &Val) -> Run<Arc<Facets>> {
        match value {
            Val::Opaque(any) => any.clone().downcast::<Facets>().map_err(|_| not_a_study()),
            _ => Err(not_a_study()),
        }
    }
}

/// Outcome laws by scenario cell and candidate.
pub struct Laws {
    pub comparison: ComparisonId,
    pub theory: Theory,
    pub candidates: Vec<Candidate>,
    pub cells: Vec<Scenario>,
    pub tables: Vec<Table>,
}

/// The laws of one cell. Rows are worlds, in order.
pub struct Table {
    /// By candidate, or one column that all share.
    pub weights: Vec<Column>,
    /// By candidate. EDT has one column of natural outcomes.
    pub values: Vec<Column>,
    /// EDT only, distinct views in order of first use.
    pub views: Vec<Val>,
    /// EDT only, each world's view index or [`SKIPPED`].
    pub view: Vec<u32>,
    /// EDT: for each view, whether each world acted as each candidate would.
    agrees: Vec<Vec<bool>>,
    pub beliefs: Vec<Beliefs>,
}

/// A ranked comparison.
pub struct Study {
    pub laws: Arc<Laws>,
    pub rule: Rank,
    pub share: Option<Num>,
    /// By cell and candidate. `None` when EDT has no matching worlds.
    pub utility: Vec<Vec<Option<Num>>>,
    /// The criterion, where the rule has one. A regret is a loss.
    pub scores: Vec<Option<Num>>,
    pub best: Vec<usize>,
    /// Another candidate is at least as good in every cell and better in one.
    pub dominated: Vec<bool>,
}

struct Outcome {
    weight: Num,
    value: Num,
    reached: bool,
}

struct Row {
    runs: Vec<Outcome>,
    /// View and action of the first run that decided.
    decided: Option<(Val, Val)>,
    /// Every input that some candidate read.
    beliefs: Beliefs,
}

impl Row {
    fn new(runs: usize) -> Row {
        Row { runs: Vec::with_capacity(runs), decided: None, beliefs: Vec::new() }
    }

    /// Adds the draws that no earlier candidate read. A draw keeps its value
    /// whatever the action, so one candidate reading it is enough to know it.
    fn read(&mut self, new: &[Belief]) {
        for belief in new {
            let key = |b: &Belief| (b.group, b.address);
            if let Err(at) = self.beliefs.binary_search_by_key(&key(belief), key) {
                self.beliefs.insert(at, *belief);
            }
        }
    }
}

/// Every value of a finite type, in declaration order.
pub fn finite(module: &Module, ty: TypeId) -> Option<Vec<Val>> {
    let product = |types: Vec<TypeId>| -> Option<Vec<Vec<Val>>> {
        types.into_iter().try_fold(vec![Vec::new()], |rows: Vec<Vec<Val>>, ty| {
            let values = finite(module, ty)?;
            let longer = |row: &Vec<Val>| {
                let row = row.clone();
                values.iter().map(move |v| [row.clone(), vec![v.clone()]].concat())
            };
            Some(rows.iter().flat_map(|r| longer(r).collect::<Vec<_>>()).collect())
        })
    };
    let tuples = |rows: Vec<Vec<Val>>| rows.into_iter().map(|r| Val::Product(r.into())).collect();
    Some(match &module.types[ty.index()].layout {
        Layout::Unit => vec![Val::Unit],
        Layout::Bool => vec![Val::Bool(false), Val::Bool(true)],
        Layout::Weekday => (0..7).map(|d| Val::Variant(d, None)).collect(),
        Layout::Option(item) => {
            let some = finite(module, *item)?.into_iter().map(Val::some);
            std::iter::once(Val::NONE).chain(some).collect()
        }
        Layout::Tuple(items) => tuples(product(items.clone())?),
        Layout::Struct { fields, .. } => tuples(product(fields.iter().map(|(_, t)| *t).collect())?),
        Layout::Enum { variants, .. } => {
            let mut all = Vec::new();
            for (tag, (_, payload)) in variants.iter().enumerate() {
                for row in product(payload.clone())? {
                    let args = (!row.is_empty()).then(|| row.into());
                    all.push(Val::Variant(tag as u32, args));
                }
            }
            all
        }
        _ => return None,
    })
}

impl Engine<'_> {
    /// A machine outside any world that reads constants as this sweep does.
    fn outside(&self, scales: &Scales) -> Machine<'_> {
        let mut machine = self.machine();
        machine.set_scales(scales.clone());
        machine
    }

    pub fn candidates(
        &self,
        comparison: &Comparison,
        grid: Option<Val>,
        scales: &Scales,
    ) -> Run<Vec<Candidate>> {
        let module = &self.program.module;
        let policy = &module.policies[comparison.policy.index()];
        let single = matches!(module.types[policy.view.index()].layout, Layout::Unit);
        if let Search::Grid { candidate, param } = comparison.search {
            let Some(Val::List(params)) = grid else {
                return Err(Fault::internal("a grid is not a list"));
            };
            // The checker compares only the parameters it can evaluate.
            if params.iter().enumerate().any(|(i, value)| params[..i].contains(value)) {
                let message = "A grid lists one parameter twice.";
                return Err(Fault::new(Code::EPolicy, Phase::Infer, message));
            }
            let mut all = Vec::new();
            for value in params.iter() {
                let plan = Plan::Rule { candidate, param: value.clone() };
                let action = match single {
                    true => self.outside(scales).follow(&plan, &Val::Unit)?,
                    false => Val::Table(Arc::from([value.clone()])),
                };
                all.push(Candidate { plan, label: value.show(module, param), value: action });
            }
            return Ok(all);
        }
        const LIMIT: usize = 4096;
        let policy_error = |what: &str| {
            let message = format!("The {what} of `{}` cannot be listed.", policy.id);
            Fault::new(Code::EPolicy, Phase::Infer, message)
        };
        let views = finite(module, policy.view).ok_or_else(|| policy_error("views"))?;
        let actions = finite(module, policy.action).ok_or_else(|| policy_error("actions"))?;
        let count = (0..views.len())
            .try_fold(1usize, |n, _| n.checked_mul(actions.len()).filter(|n| *n <= LIMIT));
        let Some(count) = count else {
            let message = format!("`{}` has too many candidate tables.", policy.id);
            return Err(Fault::new(Code::EBudget, Phase::Infer, message)
                .context("limit", LIMIT)
                .context("usage", format!("{}^{}", actions.len(), views.len())));
        };
        let views: Arc<[Val]> = views.into();
        let table = |mut index: usize| {
            let mut row = vec![Val::Unit; views.len()];
            for cell in row.iter_mut().rev() {
                *cell = actions[index % actions.len()].clone();
                index /= actions.len();
            }
            let show = |v: &Val, ty: TypeId| v.show(module, ty);
            let label = if single {
                show(&row[0], policy.action)
            } else {
                let cells = views.iter().zip(&row);
                let cells = cells
                    .map(|(v, a)| format!("{}: {}", show(v, policy.view), show(a, policy.action)));
                cells.collect::<Vec<_>>().join(", ")
            };
            let row: Arc<[Val]> = row.into();
            let value = if single { row[0].clone() } else { Val::Table(row.clone()) };
            Candidate { plan: Plan::Table { views: views.clone(), actions: row }, label, value }
        };
        Ok((0..count).map(table).collect())
    }

    pub fn compare(
        &self,
        id: ComparisonId,
        model: &Closure,
        grid: Option<Val>,
        scenario: &Scenario,
        scales: &Scales,
    ) -> Run<Laws> {
        let comparison = &self.program.module.comparisons[id.index()];
        let candidates = self.candidates(comparison, grid, scales)?;
        let axes = self.program.facts[model.code.index()].axes.iter().copied();
        let cells = self.cells(axes, scenario);
        // Only a shadow lets a policy change anything before the act.
        let theory = match comparison.theory {
            Theory::Fdt if comparison.shadows.is_empty() => Theory::Cdt,
            theory => theory,
        };
        let plans: Vec<Option<&Plan>> = match theory {
            Theory::Edt => vec![None],
            _ => candidates.iter().map(|c| Some(&c.plan)).collect(),
        };
        let setup = Setup { scales: Some(scales.clone()), beliefs: true };
        let role = |plan: Option<&Plan>| match (plan, theory) {
            (Some(plan), Theory::Fdt) => Role::Everywhere(plan.clone()),
            (Some(plan), _) => Role::Act(plan.clone()),
            (None, _) => Role::Natural,
        };
        let body = |machine: &mut Machine<'_>, _: usize| {
            let mut row = Row::new(plans.len());
            // CDT reruns only for actions not tried yet in this world.
            let mut tried: Vec<(Val, usize)> = Vec::new();
            let mut skipped = false;
            for (index, plan) in plans.iter().copied().enumerate() {
                let again = |runs: &[Outcome], from: usize| copy(&runs[from]);
                if theory == Theory::Cdt && index > 0 {
                    if skipped {
                        let run = again(&row.runs, 0);
                        row.runs.push(run);
                        continue;
                    }
                    if let (Some((view, _)), Some(plan)) = (&row.decided, plan) {
                        let action = machine.follow(plan, view)?;
                        if let Some((_, from)) = tried.iter().find(|(a, _)| *a == action) {
                            let run = again(&row.runs, *from);
                            row.runs.push(run);
                            continue;
                        }
                    }
                }
                machine.reset();
                machine.set_role(comparison.policy, role(plan));
                let value = machine.run(model, &[]);
                machine.set_role(comparison.policy, Role::Natural);
                let value = score(&value?)?;
                row.read(machine.beliefs());
                let acted = machine.acted().map(|(v, a)| (v.clone(), a.clone()));
                row.runs.push(Outcome {
                    weight: machine.weight(),
                    value,
                    reached: acted.is_some(),
                });
                match acted {
                    Some((view, action)) => {
                        if theory == Theory::Cdt && plans.len() > 1 {
                            tried.push((action.clone(), index));
                        }
                        row.decided.get_or_insert((view, action));
                    }
                    None => skipped = theory == Theory::Cdt,
                }
            }
            Ok(row)
        };
        // The same for the worlds of a mask, each with its own actions tried.
        let wide = |machine: &mut Machine<'_>, _: usize, all: u64| -> Result<Vec<Row>, Stop> {
            let mut rows: Vec<Row> = each(all).map(|_| Row::new(plans.len())).collect();
            let mut tried: Vec<Vec<(Val, usize)>> = vec![Vec::new(); rows.len()];
            let mut skipped = 0;
            for (index, plan) in plans.iter().copied().enumerate() {
                let mut live = all;
                if theory == Theory::Cdt && index > 0 {
                    for lane in each(skipped) {
                        let run = copy(&rows[lane].runs[0]);
                        rows[lane].runs.push(run);
                    }
                    live &= !skipped;
                    let decided = each(live).filter(|lane| rows[*lane].decided.is_some());
                    let decided = decided.fold(0, |all, lane| all | 1 << lane);
                    if let Some(plan) = plan.filter(|_| decided != 0) {
                        let view = |lane: usize| match &rows[lane].decided {
                            Some((view, _)) => view,
                            None => &Val::Unit,
                        };
                        let view = Wide::gather(decided, &view);
                        let actions = machine.follow_lanes(plan, &view, decided)?;
                        for lane in each(decided) {
                            let action = actions.lane(lane);
                            if let Some((_, from)) = tried[lane].iter().find(|(a, _)| *a == action)
                            {
                                let run = copy(&rows[lane].runs[*from]);
                                rows[lane].runs.push(run);
                                live &= !(1 << lane);
                            }
                        }
                    }
                }
                if live == 0 {
                    continue;
                }
                machine.reset_lanes(live);
                machine.set_role(comparison.policy, role(plan));
                let values = machine.run_lanes(model, &[], live);
                machine.set_role(comparison.policy, Role::Natural);
                let values = values?;
                for lane in each(live) {
                    let row = &mut rows[lane];
                    let value = score(&values.lane(lane))?;
                    let (weight, acted) = machine.on(lane, |machine| {
                        row.read(machine.beliefs());
                        let acted = machine.acted().map(|(v, a)| (v.clone(), a.clone()));
                        (machine.weight(), acted)
                    });
                    row.runs.push(Outcome { weight, value, reached: acted.is_some() });
                    match acted {
                        Some((view, action)) => {
                            if theory == Theory::Cdt && plans.len() > 1 {
                                tried[lane].push((action.clone(), index));
                            }
                            row.decided.get_or_insert((view, action));
                        }
                        None if theory == Theory::Cdt => skipped |= 1 << lane,
                        None => {}
                    }
                }
            }
            Ok(rows)
        };
        let found = self.population(&cells, &setup, body, wide)?;
        let mut tables = Vec::new();
        for (cell, worlds) in cells.iter().zip(found) {
            tables.push(self.table(comparison, theory, &candidates, cell, worlds, scales)?);
        }
        Ok(Laws { comparison: id, theory: comparison.theory, candidates, cells, tables })
    }

    /// Turns the rows of one cell into columns.
    fn table(
        &self,
        comparison: &Comparison,
        theory: Theory,
        candidates: &[Candidate],
        cell: &Scenario,
        worlds: Worlds<Row>,
        scales: &Scales,
    ) -> Run<Table> {
        let mode = self.inputs.mode;
        let Worlds { mass, items, evidence } = worlds;
        let runs = if theory == Theory::Edt { 1 } else { candidates.len() };
        let columns = || (0..runs).map(|_| Column::new(mode)).collect::<Vec<_>>();
        let (mut weights, mut values) = (columns(), columns());
        let mut reached = vec![0.0; runs];
        let mut views: Vec<Val> = Vec::new();
        let mut view = Vec::new();
        let mut acts: Vec<Option<Val>> = Vec::new();
        let mut beliefs = Vec::with_capacity(items.len());
        for (index, row) in items.into_iter().enumerate() {
            for (run, outcome) in row.runs.iter().enumerate() {
                let weight = self.weigh(&mass, index, outcome.weight)?;
                if outcome.reached {
                    reached[run] += weight.to_f64();
                }
                weights[run].push(weight)?;
                values[run].push(outcome.value)?;
            }
            if theory == Theory::Edt {
                match row.decided {
                    Some((seen, action)) => {
                        let known = views.iter().position(|v| *v == seen).unwrap_or_else(|| {
                            views.push(seen);
                            views.len() - 1
                        });
                        view.push(known as u32);
                        acts.push(Some(action));
                    }
                    None => {
                        view.push(SKIPPED);
                        acts.push(None);
                    }
                }
            }
            beliefs.push(row.beliefs);
        }

        let mut agrees = Vec::new();
        if theory == Theory::Edt {
            let mut machine = self.outside(scales);
            for candidate in candidates {
                let wanted = views.iter().map(|v| machine.follow(&candidate.plan, v));
                let wanted = wanted.collect::<Run<Vec<Val>>>()?;
                let matches = view.iter().zip(&acts).map(|(v, act)| match act {
                    Some(act) => wanted[*v as usize] == *act,
                    None => true,
                });
                agrees.push(matches.collect());
            }
        }
        self.reaches(comparison, candidates, cell, &weights, &mut reached);
        let common = weights.windows(2).all(|w| w[0] == w[1]);
        self.evidence(&evidence, candidates, cell, &weights, common);
        if common {
            weights.truncate(1);
        }
        Ok(Table { weights, values, views, view, agrees, beliefs })
    }

    /// Turns reached weight into a share, and notes decisions that some worlds
    /// never face.
    fn reaches(
        &self,
        comparison: &Comparison,
        candidates: &[Candidate],
        cell: &Scenario,
        weights: &[Column],
        reached: &mut [f64],
    ) {
        for (run, column) in weights.iter().enumerate() {
            let total: f64 = column.real().iter().sum();
            reached[run] = if total > 0.0 { reached[run] / total } else { 0.0 };
        }
        if reached.iter().all(|r| (1.0 - r).abs() < 1e-12) || self.inputs.mode == Mode::Exact {
            return;
        }
        let Some(site) = comparison.acts.first() else { return };
        let same = reached.windows(2).all(|w| w[0] == w[1]);
        for (run, share) in reached.iter().enumerate().take(if same { 1 } else { usize::MAX }) {
            let mut stratum = self.stratum(cell);
            if !same {
                stratum.push(format!("policy={}", candidates[run].label));
            }
            self.note(crate::report::Inference {
                site: self.site(*site).into(),
                stratum,
                method: "share of worlds that reach the decision".into(),
                ess: None,
                particles: weights[run].len() as u64,
                log_evidence: None,
                log_normalizer: None,
                survival: Some(share.clamp(0.0, 1.0)),
                resampled: false,
            });
        }
    }

    fn evidence(
        &self,
        evidence: &Evidence,
        candidates: &[Candidate],
        cell: &Scenario,
        weights: &[Column],
        common: bool,
    ) {
        if evidence.sites.is_empty() {
            return;
        }
        if common {
            return self.assess(evidence, &weights[0].real(), self.stratum(cell));
        }
        for (candidate, column) in candidates.iter().zip(weights) {
            let mut stratum = self.stratum(cell);
            stratum.push(format!("policy={}", candidate.label));
            self.assess(evidence, &column.real(), stratum);
        }
        let message = "Candidates observe different evidence, so their worlds are not paired.";
        self.warn(*Fault::new(Code::WUnpaired, Phase::Infer, message), self.stratum(cell));
    }

    // ---- laws ---------------------------------------------------------

    /// The weights of a candidate's law, or `None` when nobody in some view
    /// ever acts as it would.
    ///
    /// EDT keeps skipped worlds, keeps matching worlds within each view, and
    /// scales those up to the whole weight of the view.
    pub fn weights(&self, laws: &Laws, cell: usize, candidate: usize) -> Run<Option<Column>> {
        let table = &laws.tables[cell];
        if laws.theory != Theory::Edt {
            let column = table.weights.get(candidate).unwrap_or(&table.weights[0]);
            return Ok(Some(self.counted(column).into_owned()));
        }
        let calc = self.calc();
        let base = self.counted(&table.weights[0]);
        let agrees = &table.agrees[candidate];
        let mut whole = vec![calc.zero(); table.views.len()];
        let mut matching = whole.clone();
        for (row, view) in table.view.iter().enumerate().filter(|(_, v)| **v != SKIPPED) {
            let view = *view as usize;
            whole[view] = calc.add(whole[view], base.get(row))?;
            if agrees[row] {
                matching[view] = calc.add(matching[view], base.get(row))?;
            }
        }
        let mut factors = Vec::new();
        for (whole, matching) in whole.iter().zip(&matching) {
            factors.push(
                match (whole.order(Num::ZERO).is_gt(), matching.order(Num::ZERO).is_gt()) {
                    (true, false) => return Ok(None),
                    (true, true) => calc.div(*whole, *matching)?,
                    (false, _) => calc.zero(),
                },
            );
        }
        let mut column = Column::new(self.inputs.mode);
        for (row, view) in table.view.iter().enumerate() {
            column.push(match (*view, agrees[row]) {
                (SKIPPED, _) => base.get(row),
                (view, true) => calc.mul(base.get(row), factors[view as usize])?,
                (_, false) => calc.zero(),
            })?;
        }
        Ok(Some(column))
    }

    fn utilities(&self, laws: &Laws, share: Option<Num>) -> Run<Vec<Vec<Option<Num>>>> {
        let calc = self.calc();
        let site = self.program.module.comparisons[laws.comparison.index()].site;
        let mut all = Vec::new();
        for (index, table) in laws.tables.iter().enumerate() {
            let mut row = Vec::new();
            for (number, candidate) in laws.candidates.iter().enumerate() {
                let Some(weights) = self.weights(laws, index, number)? else {
                    let message = format!(
                        "`{}` is never chosen naturally in some view, so its outcome is not identified.",
                        candidate.label
                    );
                    let stratum = self.stratum(&laws.cells[index]);
                    if self.inputs.mode == Mode::Exact {
                        return Err(Fault::new(Code::ESupport, Phase::Infer, message)
                            .context("policy", &candidate.label)
                            .context("support", "impossible")
                            .at(site));
                    }
                    let fault = Fault::new(Code::WInconclusive, Phase::Infer, message)
                        .context("policy", &candidate.label)
                        .context("support", "not found by sampling")
                        .at(site);
                    self.warn(*fault, stratum);
                    row.push(None);
                    continue;
                };
                let values = table.values.get(number).unwrap_or(&table.values[0]);
                row.push(Some(match share {
                    Some(share) => calc.lower_tail(&weights, values, share)?,
                    None => calc.mean(&weights, values)?,
                }));
            }
            all.push(row);
        }
        Ok(all)
    }

    pub fn rank(&self, rule: Rank, laws: Arc<Laws>, share: Option<Num>) -> Run<Study> {
        let utility = self.utilities(&laws, share)?;
        let count = laws.candidates.len();
        let known: Option<Vec<Vec<Num>>> =
            utility.iter().map(|row| row.iter().copied().collect()).collect();
        let mut study = Study {
            rule,
            share,
            scores: vec![None; count],
            best: Vec::new(),
            dominated: vec![false; count],
            utility,
            laws,
        };
        let Some(table) = known else { return Ok(study) };
        let calc = self.calc();
        let column = |k: usize| table.iter().map(move |row| row[k]);
        if table.len() > 1 {
            for (k, dominated) in study.dominated.iter_mut().enumerate() {
                *dominated = (0..count).any(|j| {
                    let orders: Vec<_> =
                        column(j).zip(column(k)).map(|(a, b)| order(a, b)).collect();
                    orders.iter().all(|o| o.is_ge()) && orders.iter().any(|o| o.is_gt())
                });
            }
        }
        let extreme = |values: &mut dyn Iterator<Item = Num>, largest: bool| {
            let pick = |a: Num, b: Num| if a.order(b).is_ge() == largest { a } else { b };
            values.reduce(pick).ok_or_else(|| Fault::internal("nothing to compare"))
        };
        let losses = rule == Rank::MinimaxRegret;
        match rule {
            Rank::ExpectedUtility | Rank::CVaR => {
                let [only] = table.as_slice() else {
                    return Err(Fault::internal("a scenario is open under a rule of one law"));
                };
                study.scores = only.iter().copied().map(Some).collect();
            }
            Rank::Maximin => {
                for (k, score) in study.scores.iter_mut().enumerate() {
                    *score = Some(extreme(&mut column(k), false)?);
                }
            }
            Rank::MinimaxRegret => {
                let tops = table.iter().map(|row| extreme(&mut row.iter().copied(), true));
                let tops = tops.collect::<Run<Vec<Num>>>()?;
                for (k, score) in study.scores.iter_mut().enumerate() {
                    let regrets = tops.iter().zip(column(k)).map(|(top, u)| calc.sub(*top, u));
                    let regrets = regrets.collect::<Run<Vec<Num>>>()?;
                    *score = Some(extreme(&mut regrets.into_iter(), true)?);
                }
            }
            Rank::EAdmissible(credal) => {
                for k in 0..count {
                    if self.admissible(&study.laws, &table, k, credal)? {
                        study.best.push(k);
                    }
                }
                return Ok(study);
            }
        }
        let top = extreme(&mut study.scores.iter().flatten().copied(), !losses)?;
        study.best = (0..count)
            .filter(|k| study.scores[*k].is_some_and(|s| order(s, top).is_eq()))
            .collect();
        Ok(study)
    }

    /// Whether some allowed weighting of the cells makes a candidate best.
    fn admissible(
        &self,
        laws: &Laws,
        table: &[Vec<Num>],
        candidate: usize,
        credal: Option<omen_mir::CredalId>,
    ) -> Run<bool> {
        let n = table.len();
        let overflow = || {
            Fault::new(Code::EBudget, Phase::Infer, "A credal constraint outgrew 128 bits.")
                .context("limit", "2^127")
        };
        let mut bounds = Vec::new();
        if let Some(credal) = credal {
            let credal = &self.program.module.credals[credal.index()];
            let place = |cell: &Scenario| {
                credal.axes.iter().fold(0, |at, axis| {
                    let members = self.program.module.axes[axis.index()].members.len();
                    at * members + cell[axis.index()].unwrap_or(0) as usize
                })
            };
            for bound in &credal.bounds {
                bounds.push(Constraint {
                    coefficients: laws.cells.iter().map(|c| bound.coefficients[place(c)]).collect(),
                    constant: bound.constant,
                    equal: bound.equal,
                });
            }
        }
        let rivals = (0..table[0].len()).filter(|j| *j != candidate);
        let mut exact = bounds.clone();
        let mut gaps: Vec<Vec<f64>> = Vec::new();
        for rival in rivals {
            let gap = |row: &Vec<Num>| match order(row[candidate], row[rival]).is_eq() {
                true => Ok(self.calc().zero()),
                false => self.calc().sub(row[candidate], row[rival]),
            };
            let gap = table.iter().map(gap).collect::<Run<Vec<Num>>>()?;
            if self.inputs.mode == Mode::Exact {
                let coefficients = gap.iter().map(|g| g.exact()).collect::<Run<Vec<_>>>()?;
                exact.push(Constraint { coefficients, constant: Rational::ZERO, equal: false });
            } else {
                gaps.push(gap.iter().map(|g| g.to_f64()).collect());
            }
        }
        let solve = |all: &[Constraint]| {
            feasible(all, n).map(|point| point.is_some()).map_err(|_| overflow())
        };
        if self.inputs.mode == Mode::Exact {
            return solve(&exact);
        }
        // Sampled gaps are rounded to a grid, once in favour of the candidate
        // and once against it. A changed answer means the sample cannot tell.
        let slack = 2.0 / (self.worlds as f64).sqrt();
        let mut answers = Vec::new();
        for shift in [0.0, slack, -slack] {
            let mut all = bounds.clone();
            for gap in &gaps {
                let size = gap.iter().fold(0.0f64, |m, g| m.max(g.abs()));
                if size == 0.0 {
                    continue;
                }
                const STEPS: f64 = 100_000.0;
                let step = |g: &f64| Rational::int(((g / size + shift) * STEPS).round() as i64);
                let coefficients = gap.iter().map(step).collect();
                all.push(Constraint { coefficients, constant: Rational::ZERO, equal: false });
            }
            answers.push(solve(&all)?);
        }
        if answers[1] != answers[2] {
            let message = format!(
                "`{}` is close to the edge of admissibility, and sampling cannot settle it.",
                laws.candidates[candidate].label
            );
            let site = self.program.module.comparisons[laws.comparison.index()].site;
            let fault = Fault::new(Code::WInconclusive, Phase::Infer, message).at(site);
            self.warn(*fault, Vec::new());
        }
        Ok(answers[0])
    }
}

fn copy(outcome: &Outcome) -> Outcome {
    Outcome { weight: outcome.weight, value: outcome.value, reached: outcome.reached }
}

impl Laws {
    /// Whether every candidate of a cell weighs worlds alike.
    pub fn paired(&self, cell: usize) -> bool {
        self.theory != Theory::Edt && self.tables[cell].weights.len() == 1
    }

    pub fn values(&self, cell: usize, candidate: usize) -> &Column {
        let table = &self.tables[cell];
        table.values.get(candidate).unwrap_or(&table.values[0])
    }
}

impl Study {
    pub fn read(value: &Val) -> Run<Arc<Study>> {
        match value {
            Val::Opaque(any) => any.clone().downcast::<Study>().map_err(|_| not_a_study()),
            _ => Err(not_a_study()),
        }
    }

    pub fn unsupported(&self) -> bool {
        self.utility.iter().flatten().any(Option::is_none)
    }

    /// The best candidates, unless some candidate has no estimate.
    pub fn certified(&self) -> Run<&[usize]> {
        if self.unsupported() {
            let message = "Some candidates have no matching worlds, so none is certified best.";
            return Err(Fault::new(Code::ESupport, Phase::Infer, message)
                .context("support", "not found by sampling"));
        }
        Ok(&self.best)
    }

    /// The optimal criterion.
    pub fn value(&self) -> Run<Num> {
        let best = self.certified()?.first();
        best.and_then(|k| self.scores[*k])
            .ok_or_else(|| Fault::internal("this rule gives no single value"))
    }

    pub fn rule_name(&self) -> String {
        match self.rule {
            Rank::ExpectedUtility => "EU".into(),
            Rank::CVaR => format!("CVaR({})", self.share.map_or(f64::NAN, Num::to_f64)),
            Rank::Maximin => "Maximin".into(),
            Rank::MinimaxRegret => "MinimaxRegret".into(),
            Rank::EAdmissible(_) => "EAdmissible".into(),
        }
    }
}

pub fn theory_name(theory: Theory) -> &'static str {
    match theory {
        Theory::Cdt => "CDT",
        Theory::Edt => "EDT",
        Theory::Fdt => "FDT",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Shared;
    use crate::session::{Session, Settings};
    use std::collections::BTreeMap;

    /// A sweep moves the constant that the candidate rule reads.
    #[test]
    fn a_grid_rule_sees_the_swept_constant() {
        let source = r#"
let bar = guess(1, "where to stop");
policy Go(view: Unit) -> Bool { sample("habit", Bernoulli(guess(0.5, "even")), latent) }
fn past(level: Rat, view: Unit) -> Bool { level > bar }
fn gain() -> Rat { if decide @ now Go(()) { 1 } else { 0 } }
report choice = under(EDT, EU, Grid(Go, [2], past), gain());
"#;
        let files = BTreeMap::from([("m.omn".to_string(), source.to_string())]);
        let settings =
            Settings { as_of: 0, seed: 0, worlds: 200, allow_unused_data: false, no_sweeps: false };
        let all = |_: &omen_mir::Compiled| Ok(vec!["report:m.choice".to_string()]);
        let session =
            Session::open("m.omn", &files, settings, &[], &Default::default(), all).ok().unwrap();
        let sources = &session.program.module.sources;
        let bar = sources.iter().position(|s| s.id.starts_with("m.bar")).unwrap();
        let bar = omen_mir::SourceId(bar as u32);
        let code = session.program.module.roots[0].code;
        let found = |factor: i64| {
            let shared = Shared::default();
            let engine = Engine::new(&session.program, &session.inputs, 200, &shared);
            let scales: Scales = Arc::from([(bar, Rational::int(factor))]);
            let (value, _) = engine.once(code, &Vec::new(), &scales).unwrap();
            let study = Study::read(&value).unwrap();
            (study.laws.candidates[0].value.clone(), study.utility[0][0].unwrap().to_f64())
        };
        assert_eq!(found(1), (Val::Bool(true), 1.0));
        assert_eq!(found(4), (Val::Bool(false), 0.0));
    }
}
