//! Runs checks: every branch of exact ones, sampled worlds of the others.

use crate::analysis::interval;
use crate::engine::{Engine, Means, REPLICATE_GRAIN, Scenario, Setup, Shared, lock, parallel};
use crate::replay::{Token, differs};
use crate::report::{CheckRow, Inference};
use crate::run::{counts, no_scales};
use crate::session::Session;
use omen_diag::{Code, Diagnostic, Phase};
use omen_hir::hir;
use omen_mir::{CodeId, Root, RootKind};
use omen_vm::{Inputs, Machine, Mode, Num, Run, Val, Verdict, each};

/// Bootstrap replicates behind the interval of an estimate.
const REPLICATES: usize = 2_000;

#[derive(Default)]
pub struct Campaign {
    pub rows: Vec<CheckRow>,
    pub inference: Vec<Inference>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Runs every check of the entry file, in order. The compiler has already
/// confirmed the reject blocks.
pub fn all(session: &Session, means: Means<'_>) -> Campaign {
    let mut campaign = Campaign::default();
    for root in &session.compiled.typed.program.roots {
        match root.kind {
            hir::RootKind::Reject { .. } => campaign.rows.push(CheckRow {
                root: root.id.clone(),
                stratum: Vec::new(),
                policy: None,
                mode: "reject".into(),
                status: "pass".into(),
                visits: 1,
                eligible: 1,
                hits: 1,
                violations: 0,
                replay: None,
            }),
            hir::RootKind::Check(_) => campaign.check(session, &root.id, None, means),
            hir::RootKind::Report { .. } => {}
        }
    }
    campaign
}

/// Reproduces one recorded result.
///
/// # Errors
/// Returns E-REPLAY when anything differs from the record.
pub fn replay(
    session: &Session,
    token: &Token,
    means: Means<'_>,
) -> Result<Campaign, Box<Diagnostic>> {
    token.matches(session)?;
    let mut campaign = Campaign::default();
    let known = |r: &&Root| r.id == token.root && r.kind != RootKind::Report;
    let Some(root) = session.program.module.roots.iter().find(known) else {
        return Err(differs("root", &token.root, "none").expect_err("no check has this name"));
    };
    differs("mode", &token.mode, mode_name(root.kind))?;
    campaign.check(session, &token.root, Some(token), means);
    let row = campaign.rows.first();
    let now = row.and_then(|r| r.replay.as_deref()).map(Token::decode).transpose()?;
    let Some(now) = now else {
        let status = row.map_or("no such stratum", |r| r.status.as_str());
        return Err(differs("outcome", &token.outcome, status).err().unwrap_or_else(|| {
            differs("stratum", &token.stratum.join(", "), "none").expect_err("it is absent")
        }));
    };
    differs("outcome", &token.outcome, &now.outcome)?;
    differs("traceDigest", &token.trace_digest, &now.trace_digest)?;
    Ok(campaign)
}

fn mode_name(kind: RootKind) -> &'static str {
    match kind {
        RootKind::Report => "report",
        RootKind::Exact => "exact",
        RootKind::Always => "always",
        RootKind::Possible => "possible",
        RootKind::Estimate => "estimate",
    }
}

/// What the worlds of one stratum said.
#[derive(Default)]
struct Count {
    visits: u64,
    eligible: u64,
    hits: u64,
    violations: u64,
    /// The first world that failed, or the first that held.
    first: Option<(u64, Verdict)>,
}

/// One stratum of one check.
struct Trial<'s> {
    session: &'s Session,
    engine: &'s Engine<'s>,
    root: &'s Root,
    code: CodeId,
    cell: Scenario,
    stratum: Vec<String>,
}

/// A judged stratum.
struct Judgment {
    status: &'static str,
    outcome: &'static str,
    world: Option<u64>,
    count: Count,
    /// What a failed check says, with its evidence.
    message: &'static str,
    evidence: Vec<(&'static str, String)>,
}

impl Campaign {
    fn check(&mut self, session: &Session, id: &str, only: Option<&Token>, means: Means<'_>) {
        let program = &session.program;
        let Some(root) = program.module.roots.iter().find(|r| r.id == id) else { return };
        let exact = root.kind == RootKind::Exact;
        let mode = if exact { Mode::Exact } else { Mode::Sampled };
        let inputs = Inputs { mode, ..session.inputs.clone() };
        let shared = Shared::default();
        let engine = Engine::new(program, &inputs, session.settings.worlds, &shared).with(means);
        let facts = &program.facts[root.code.index()];
        let open = vec![None; program.module.axes.len()];
        let mut cells = engine.cells(facts.axes.iter().copied(), &open);
        cells.retain(|cell| only.is_none_or(|token| token.stratum == engine.stratum(cell)));
        for cell in cells {
            let stratum = engine.stratum(&cell);
            let trial = Trial { session, engine: &engine, root, code: root.code, cell, stratum };
            let judged = match only.and_then(|token| token.world) {
                Some(world) => trial.one(world),
                None if root.kind == RootKind::Estimate => trial.estimate(),
                None => trial.count(facts.random).map(|count| trial.judge(count, facts.random)),
            };
            let judged = judged.and_then(|j| Ok((trial.token(&j)?, j)));
            match judged {
                Ok((token, judgment)) => self.record(&trial, judgment, token),
                Err(fault) => {
                    self.diagnostics.push(session.diagnostic(&fault, id, &trial.stratum));
                    self.rows.push(trial.row("fail", &Count::default(), None));
                }
            }
        }
        let (mut inference, warnings) = Engine::drain(&shared);
        self.inference.append(&mut inference);
        let located = warnings.iter().map(|w| session.diagnostic(&w.fault, id, &w.stratum));
        self.diagnostics.extend(located);
    }

    fn record(&mut self, trial: &Trial<'_>, judgment: Judgment, token: Option<Token>) {
        let token = token.map(|t| t.encode());
        self.rows.push(trial.row(judgment.status, &judgment.count, token.clone()));
        if judgment.status == "pass" {
            return;
        }
        let about = |code: Code, message: &str| {
            let mut d = trial.session.about(code, Phase::Test, message.into(), &trial.root.id);
            if !trial.stratum.is_empty() {
                d = d.context("stratum", trial.stratum.join(", "));
            }
            d
        };
        if judgment.count.eligible == 0 {
            let message = "No world with positive weight reached this assertion.";
            self.diagnostics.push(
                about(Code::WVacuousCheck, message)
                    .context("visits", judgment.count.visits.to_string()),
            );
        } else if judgment.status == "inconclusive" {
            self.diagnostics.push(
                about(Code::WInconclusive, "This run cannot settle the check.")
                    .context("worlds", trial.engine.worlds.to_string())
                    .help("Try more `--worlds`."),
            );
        }
        let mut d = about(Code::ECheck, judgment.message).context("status", judgment.status);
        for (key, value) in judgment.evidence {
            d = d.context(key, value);
        }
        d.replay = token;
        self.diagnostics.push(d);
    }
}

impl Trial<'_> {
    fn row(&self, status: &str, count: &Count, replay: Option<String>) -> CheckRow {
        CheckRow {
            root: self.root.id.clone(),
            stratum: self.stratum.clone(),
            policy: None,
            mode: mode_name(self.root.kind).into(),
            status: status.into(),
            visits: count.visits,
            eligible: count.eligible,
            hits: count.hits,
            violations: count.violations,
            replay,
        }
    }

    /// Runs the assertion in every world. One without draws runs once.
    fn count(&self, random: bool) -> Run<Count> {
        let mut count = Count::default();
        let wanted = |verdict: &Verdict| match self.root.kind {
            RootKind::Possible => *verdict == Verdict::Holds,
            _ => matches!(verdict, Verdict::Fails { .. }),
        };
        let mut add = |world: usize, weight: Num, verdict: Option<Verdict>| {
            count.visits += 1;
            let verdict = verdict.unwrap_or(Verdict::Skipped);
            if weight.order(Num::ZERO).is_le() || verdict == Verdict::Skipped {
                return;
            }
            count.eligible += 1;
            match verdict {
                Verdict::Holds => count.hits += 1,
                // A search has misses, not violations.
                _ if self.root.kind == RootKind::Possible => {}
                _ => count.violations += 1,
            }
            if count.first.is_none() && wanted(&verdict) {
                count.first = Some((world as u64, verdict));
            }
        };
        if !random {
            let (_, verdict) = self.engine.once(self.code, &self.cell, &no_scales())?;
            add(0, Num::ONE, verdict);
            return Ok(count);
        }
        let cells = [self.cell.clone()];
        let body = |machine: &mut Machine<'_>, _: usize| {
            machine.call(self.code, &[])?;
            Ok((machine.weight(), machine.take_verdict()))
        };
        let wide = |machine: &mut Machine<'_>, _: usize, live: u64| {
            machine.call_lanes(self.code, &[], live)?;
            let judged = |machine: &mut Machine<'_>| (machine.weight(), machine.take_verdict());
            Ok(each(live).map(|lane| machine.on(lane, judged)).collect())
        };
        let found = self.engine.population(&cells, &Setup::default(), body, wide)?;
        for worlds in found {
            for (world, (weight, verdict)) in worlds.items.into_iter().enumerate() {
                add(world, weight, verdict);
            }
        }
        Ok(count)
    }

    fn judge(&self, count: Count, random: bool) -> Judgment {
        let mut evidence =
            vec![("visits", count.visits.to_string()), ("eligible", count.eligible.to_string())];
        if let Some((world, Verdict::Fails { actual, expected })) = &count.first {
            if let Some(expected) = expected {
                evidence.push(("actual", actual.to_string()));
                evidence.push(("expected", expected.to_string()));
            }
            if self.root.kind == RootKind::Always {
                evidence.push(("world", world.to_string()));
            }
        }
        let judged = |status, outcome, message| (status, outcome, message);
        let (status, outcome, message) = match self.root.kind {
            _ if count.eligible == 0 => {
                judged("fail", "vacuous", "This check never tested its assertion.")
            }
            RootKind::Possible if count.hits > 0 => judged("pass", "witness", ""),
            RootKind::Possible if random => {
                judged("inconclusive", "missing", "No sampled world makes this true.")
            }
            RootKind::Possible => judged("fail", "fail", "This is never true."),
            _ if count.violations > 0 => {
                evidence.push(("violations", count.violations.to_string()));
                judged("fail", "fail", "This assertion is false.")
            }
            _ => judged("pass", "pass", ""),
        };
        // An exact root and one without draws have no world to point at.
        let single = random && self.root.kind != RootKind::Exact;
        let world = count.first.as_ref().map(|(world, _)| *world).filter(|_| single);
        Judgment { status, outcome, world, count, message, evidence }
    }

    /// Repeats one world.
    fn one(&self, world: u64) -> Run<Judgment> {
        let (verdict, _) = self.trace(world)?;
        let mut count = Count { visits: 1, ..Count::default() };
        match &verdict {
            Some(Verdict::Holds) => (count.eligible, count.hits) = (1, 1),
            Some(Verdict::Fails { .. }) if self.root.kind == RootKind::Possible => {
                count.eligible = 1
            }
            Some(Verdict::Fails { .. }) => (count.eligible, count.violations) = (1, 1),
            _ => {}
        }
        count.first = verdict.map(|v| (world, v));
        let mut judgment = self.judge(count, true);
        judgment.world = Some(world);
        Ok(judgment)
    }

    /// The verdict of one world and a digest of its draws. A world without
    /// weight has no verdict.
    fn trace(&self, world: u64) -> Run<(Option<Verdict>, String)> {
        let mut machine = self.engine.machine();
        machine.start_trace();
        machine.enter(world as i64);
        machine.set_scenario(&self.cell);
        machine.call(self.code, &[])?;
        let alive = machine.weight().order(Num::ZERO).is_gt();
        let verdict = machine.take_verdict().filter(|_| alive);
        let digest =
            blake3::hash(format!("{} {verdict:?}", machine.trace().unwrap_or_default()).as_bytes());
        Ok((verdict, digest.to_hex().to_string()))
    }

    /// Everything but an ordinary pass can be replayed.
    fn token(&self, judgment: &Judgment) -> Run<Option<Token>> {
        if judgment.outcome == "pass" {
            return Ok(None);
        }
        let count = &judgment.count;
        let trace_digest = match judgment.world {
            Some(world) => self.trace(world)?.1,
            None => {
                let summary = format!(
                    "{} {} {} {} {:?} {:?}",
                    count.visits,
                    count.eligible,
                    count.hits,
                    count.violations,
                    count.first,
                    judgment.evidence
                );
                blake3::hash(summary.as_bytes()).to_hex().to_string()
            }
        };
        let session = self.session;
        Ok(Some(Token {
            as_of: session.as_of(),
            data_digest: session.bound.digest.clone(),
            engine: omen_mir::ENGINE.into(),
            mode: mode_name(self.root.kind).into(),
            model_digest: session.compiled.digest.clone(),
            outcome: judgment.outcome.into(),
            overrides: Vec::new(),
            policy: None,
            root: self.root.id.clone(),
            seed: session.settings.seed.to_string(),
            site: self.root.id.clone(),
            stratum: self.stratum.clone(),
            trace_digest,
            world: judgment.world,
            worlds: session.settings.worlds,
        }))
    }

    /// Compares a statistic with its band by a paired world bootstrap.
    fn estimate(&self) -> Run<Judgment> {
        let once = |engine: &Engine<'_>| -> Run<(Option<Verdict>, Vec<f64>)> {
            let (_, verdict) = engine.once(self.code, &self.cell, &no_scales())?;
            let rises = std::mem::take(&mut *lock(&engine.rises));
            Ok((verdict, rises))
        };
        let (verdict, rises) = once(self.engine)?;
        let worlds = self.engine.worlds;
        let count = Count { visits: worlds, eligible: worlds, ..Count::default() };
        let judged = |status: &'static str, message, evidence| {
            let outcome = status;
            Judgment { status, outcome, world: None, count, message, evidence }
        };
        let seed = self.engine.inputs.seed;
        let replicate = |index: usize| -> Run<Vec<f64>> {
            let engine = self.engine;
            let mut engine = Engine::new(engine.program, engine.inputs, worlds, engine.shared)
                .with(engine.means);
            engine.counts = Some(counts(seed, &self.root.id, index, worlds));
            let (verdict, rises) = once(&engine)?;
            Ok(match verdict {
                Some(Verdict::Within { actual, .. }) => vec![actual.to_f64()],
                _ => rises,
            })
        };
        let draws = || -> Run<Vec<Vec<f64>>> {
            let work = |from, to| (from..to).map(replicate).collect::<Run<Vec<_>>>();
            Ok(parallel(REPLICATES, REPLICATE_GRAIN, work)
                .into_iter()
                .collect::<Run<Vec<_>>>()?
                .concat())
        };
        const OUTSIDE: &str = "The whole interval lies outside the band.";
        const UNSURE: &str = "The interval crosses the edge of the band.";
        if let Some(Verdict::Within { actual, target, tolerance }) = verdict {
            let draws = draws()?;
            let (low, high) = interval(draws.iter().map(|d| d[0]).collect(), 0.05);
            let (target, tolerance) = (target.to_f64(), tolerance.to_f64());
            let (bottom, top) = (target - tolerance, target + tolerance);
            let evidence = vec![
                ("actual", Val::Num(actual).to_string()),
                ("interval", format!("[{low}, {high}]")),
                ("band", format!("[{bottom}, {top}]")),
            ];
            return Ok(if bottom <= low && high <= top {
                judged("pass", "", evidence)
            } else if high < bottom || top < low {
                judged("fail", OUTSIDE, evidence)
            } else {
                judged("inconclusive", UNSURE, evidence)
            });
        }
        if rises.is_empty() {
            return Ok(match verdict {
                Some(Verdict::Holds) => judged("pass", "", Vec::new()),
                _ => judged("fail", "This assertion is false.", Vec::new()),
            });
        }
        let draws = draws()?;
        let outside = 0.05 / rises.len() as f64;
        let bounds: Vec<(f64, f64)> = (0..rises.len())
            .map(|step| interval(draws.iter().map(|d| d[step]).collect(), outside))
            .collect();
        let evidence = vec![("rises", format!("{rises:?}")), ("intervals", format!("{bounds:?}"))];
        Ok(if bounds.iter().all(|(low, _)| *low >= 0.0) {
            judged("pass", "", evidence)
        } else if bounds.iter().any(|(_, high)| *high < 0.0) {
            judged("fail", "A step of the grid falls.", evidence)
        } else {
            judged("inconclusive", "Some step may fall.", evidence)
        })
    }
}
