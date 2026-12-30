//! Terminal text for a [`RunReport`]. No color, aligned columns, and numbers
//! rounded for reading. The JSON response keeps the full values.

use crate::report::{
    CheckRow, Flip, Inference, Leverage, Outcome, Quantile, Ranking, RunReport, SourceRow, Sweep,
    Trajectory,
};
use crate::trajectory::when;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const WIDTH: usize = 100;
/// Widest source ID or candidate inside a table. Flips and the ledger spell
/// IDs out.
const LABEL: usize = 40;
/// Most steps of a trajectory shown. The JSON response has them all.
const STEPS: usize = 13;
/// Most fits shown for one site and stratum.
const FITS: usize = 8;

/// Text for `omen run`.
pub fn run(report: &RunReport) -> String {
    let mut out = header("run", report);
    let names = Names::of(report);
    headlines(&mut out, report, &names);
    outcomes(&mut out, &report.outcomes);
    report.trajectories.iter().for_each(|t| over_time(&mut out, t));
    rankings(&mut out, report);
    deltas(&mut out, report);
    // Without a ranking there is nothing to flip or to learn for.
    let ranks = report.leverage.iter().filter(|l| ranked(report, &l.root));
    leverage(&mut out, &ranks.cloned().collect::<Vec<_>>(), &names);
    variance(&mut out, report, &names);
    inference(&mut out, report);
    sources(&mut out, &report.sources);
    out
}

/// Text for `omen test`: one line per check and stratum, then the counts.
pub fn test(report: &RunReport) -> String {
    let mut out = header("test", report);
    for check in &report.checks {
        check_row(&mut out, check);
    }
    let count = |status: &str| report.checks.iter().filter(|c| c.status == status).count();
    out += &format!(
        "\n{} {}: {} passed, {} failed, {} inconclusive\n",
        report.checks.len(),
        if report.checks.len() == 1 { "check" } else { "checks" },
        count("pass"),
        count("fail"),
        count("inconclusive"),
    );
    out
}

fn header(op: &str, report: &RunReport) -> String {
    let model: String = report.model_digest.chars().take(8).collect();
    format!(
        "omen {op}  as of {}  seed {}  {} worlds  model {model}\n",
        report.as_of.as_deref().unwrap_or("-"),
        report.seed.as_deref().unwrap_or("-"),
        grouped(&report.worlds.to_string()),
    )
}

fn check_row(out: &mut String, check: &CheckRow) {
    let status = match check.status.as_str() {
        "pass" => "ok",
        "fail" => "FAIL",
        _ => "????",
    };
    let policy = check.policy.as_ref().map(|p| format!(" {p}")).unwrap_or_default();
    let name = format!("{}{}{policy}", name(&check.root), stratum(&check.stratum));
    let line = format!("{status:<4}  {name}  ({})", counts(check));
    if line.chars().count() <= WIDTH {
        out.push_str(&line);
        out.push('\n');
    } else {
        out.push_str(&format!("{status:<4}  {name}\n      ({})\n", counts(check)));
    }
    if check.status == "fail"
        && let Some(replay) = &check.replay
    {
        out.push_str(&format!("      replay {replay}\n"));
    }
}

/// What a check looked at, with every number named.
fn counts(check: &CheckRow) -> String {
    let count = |n: u64, one: &str, many: &str| {
        format!("{} {}", grouped(&n.to_string()), if n == 1 { one } else { many })
    };
    let mode = check.mode.as_str();
    let eligible = format!("{} eligible", grouped(&check.eligible.to_string()));
    let violations = count(check.violations, "violation", "violations");
    let mut parts = vec![mode.to_string()];
    match mode {
        "reject" => {}
        "exact" => {
            parts.push(count(check.visits, "branch", "branches"));
            if check.eligible < check.visits {
                parts.push(eligible);
            }
            if check.violations > 0 {
                parts.push(violations);
            }
        }
        _ => {
            parts.push(count(check.visits, "world", "worlds"));
            match mode {
                "always" => parts.extend([eligible, violations]),
                "possible" => parts.extend([eligible, count(check.hits, "hit", "hits")]),
                _ => {}
            }
        }
    }
    parts.join(", ")
}

/// Source IDs as a reader would say them: the declaration alone where only one
/// source has that name, else with its rationale, else the whole ID. The ledger
/// at the end of a run spells every ID out.
struct Names(BTreeMap<String, String>);

impl Names {
    fn of(report: &RunReport) -> Names {
        let ledger = report.sources.iter().map(|s| s.id.as_str());
        let used = report.leverage.iter().map(|l| l.source.as_str());
        let groups = report.variance.iter().map(|v| v.group.as_str());
        let ids: BTreeSet<&str> = ledger.chain(used).chain(groups).collect();
        let bare = |id: &str| {
            let id = id.split_once('#').map_or(id, |(name, _)| name);
            id.rsplit('.').next().unwrap_or(id).to_string()
        };
        // The source that is a whole declaration owns its name.
        let whole = |id: &str| id.ends_with("#body") || id.ends_with("#value") || !id.contains('#');
        let shared = |name: &str| ids.iter().filter(|id| bare(id) == name).count();
        let owners = |name: &str| ids.iter().filter(|id| bare(id) == name && whole(id)).count();
        let why = |id: &str| {
            let detail = report.sources.iter().find(|s| s.id == id).map(|s| s.detail.as_str());
            detail.filter(|d| !d.is_empty() && d.chars().count() <= 30)
        };
        let short = |id: &&str| {
            let name = bare(id);
            let alone = shared(&name) == 1 || (whole(id) && owners(&name) == 1);
            let shown = match why(id) {
                _ if alone => name,
                Some(detail) if ids.iter().filter(|o| why(o) == Some(detail)).count() == 1 => {
                    format!("{name} ({detail})")
                }
                _ => id.to_string(),
            };
            (id.to_string(), shown)
        };
        Names(ids.iter().map(short).collect())
    }

    fn get<'a>(&'a self, id: &'a str) -> &'a str {
        self.0.get(id).map_or(id, String::as_str)
    }
}

/// A rule over one yes-or-no view, said as a rule. Other labels stand.
fn said(label: &str) -> String {
    let one = |label: &str| {
        let rule = label.strip_prefix("false: ").and_then(|l| l.split_once(", true: "));
        match rule {
            Some((no, yes)) if no == yes => format!("always {no}"),
            Some((no, yes)) => format!("{yes} if true else {no}"),
            None => label.to_string(),
        }
    };
    label.split(" or ").map(one).collect::<Vec<_>>().join(" or ")
}

/// A root ID without its kind, which the context already says.
fn name(root: &str) -> &str {
    root.split_once(':').map_or(root, |(_, name)| name)
}

/// The verdict of each ranking, what is worth learning first and the nearest
/// thing that would change the verdict.
fn headlines(out: &mut String, report: &RunReport, names: &Names) {
    for ranking in &report.rankings {
        out.push_str(&format!("\n{}{}\n", name(&ranking.root), stratum(&ranking.stratum)));
        wrap(out, "  ", &verdict(report, ranking));
        if let Some(line) = worth_learning(&report.leverage, ranking, names) {
            wrap(out, "  ", &line);
        }
        wrap(out, "  ", &nearest_flip(&report.leverage, ranking, names));
    }
    for outcome in report.outcomes.iter().filter(|o| !ranked(report, &o.root)) {
        if let Some(line) = summary(outcome) {
            let strata = stratum(&outcome.stratum);
            out.push('\n');
            wrap(out, "", &format!("{}{strata}: {line}", name(&outcome.root)));
        }
    }
    for t in &report.trajectories {
        let [first, .., last] = t.steps.as_slice() else { continue };
        let median = |p: Option<f64>| match p {
            Some(value) => format!("{}{}", number(value), unit(&t.unit)),
            None => "still pending".into(),
        };
        let mut line = format!("median {} at {}", median(first.p50), when(&first.at));
        line += &format!(", {} at {}", median(last.p50), when(&last.at));
        if let (Some(low), Some(high)) = (last.p05, last.p95)
            && low != high
        {
            line += &format!(" (90% between {} and {})", number(low), number(high));
        }
        out.push('\n');
        wrap(out, "", &format!("{}{}: {line}", name(&t.root), stratum(&t.stratum)));
    }
}

fn ranked(report: &RunReport, root: &str) -> bool {
    report.rankings.iter().any(|r| r.root == root)
}

/// One outcome in a sentence. `None` when it has no number and no quantile.
fn summary(outcome: &Outcome) -> Option<String> {
    let given = outcome.horizon.is_some();
    let has = |p| outcome.quantiles.iter().any(|q| q.p == p && q.conditional == given);
    let at = |p| quantile(outcome, p, given).text;
    let spread = match has(0.05) && has(0.5) && has(0.95) && at(0.05) != at(0.95) {
        true => format!(", median {}, 90% between {} and {}", at(0.5), at(0.05), at(0.95)),
        false => String::new(),
    };
    if let (Some(horizon), Some(share)) = (&outcome.horizon, outcome.completed_mass) {
        let when = if spread.is_empty() { spread } else { format!("; when it does{spread}") };
        return Some(format!("happens by {horizon} in {} of worlds{when}", percent(share)));
    }
    let Some(mean) = outcome.mean else {
        return (!spread.is_empty()).then(|| spread.trim_start_matches(", ").to_string());
    };
    if outcome.unit == "Bool" {
        return Some(format!("true in {} of worlds", percent(mean)));
    }
    Some(format!("mean {}{}{spread}", number(mean), unit(&outcome.unit)))
}

fn about<'a>(all: &'a [Leverage], ranking: &'a Ranking) -> impl Iterator<Item = &'a Leverage> {
    all.iter().filter(|l| l.root == ranking.root && l.stratum == ranking.stratum)
}

/// `None` when the outcome rests on no hidden input.
fn worth_learning(all: &[Leverage], ranking: &Ranking, names: &Names) -> Option<String> {
    let inputs: Vec<&Leverage> = about(all, ranking).filter(|l| l.sweep.is_none()).collect();
    let first = inputs.first()?;
    let mut research: Vec<&&Leverage> = inputs.iter().filter(|l| l.action == "Research").collect();
    research.sort_by_key(|l| l.rank);
    if !research.is_empty() {
        let worth = |l: &&&Leverage| {
            let value = l.evpi.map_or_else(|| "-".to_string(), number);
            format!("{} (worth about {value}{})", names.get(&l.source), unit(&l.unit))
        };
        let shown: Vec<String> = research.iter().take(3).map(worth).collect();
        return Some(format!("Worth learning first: {}", shown.join(", ")));
    }
    let ignored = inputs.iter().filter(|l| l.action == "Ignore").count();
    Some(match inputs.iter().find_map(|l| l.reason.as_deref()) {
        _ if ignored == inputs.len() => {
            "Nothing uncertain is worth learning before choosing".into()
        }
        Some(why) => {
            format!("Value of learning {} not estimated: {why}", names.get(&first.source))
        }
        None => "Value of learning is unclear, see leverage below".into(),
    })
}

/// Units that read as one after a number.
fn unit(unit: &str) -> String {
    let plain = matches!(unit, "" | "1" | "Int" | "Rat" | "Real" | "Number" | "Bool");
    if plain || unit == "Prob" { String::new() } else { format!(" {unit}") }
}

fn verdict(report: &RunReport, ranking: &Ranking) -> String {
    let best = &ranking.best;
    let (count, rule) = (ranking.scores.len(), ranking.rule.as_str());
    let Some(first) = best.first() else {
        return "No best: some candidates have no matching worlds".into();
    };
    let all = |best: &[String]| best.iter().map(|b| said(b)).collect::<Vec<_>>().join("; ");
    let shown = said(first);
    if count == 1 {
        return format!("Best: {shown} (the only candidate)");
    }
    if rule == "EAdmissible" {
        return match best.len() {
            1 => format!("Best: {shown}, the only admissible candidate"),
            n if n == count => format!("Admissible: all {n} candidates, so no single best"),
            _ => format!("Admissible: {}, so no single best", all(best)),
        };
    }
    let score =
        |policy: &str| ranking.scores.iter().find(|s| s.policy == policy).and_then(|s| s.score);
    let mine = score(first);
    if best.len() > 1 {
        let at = mine.map(|s| format!(", each scoring {}", number(s))).unwrap_or_default();
        return match best.len() == count {
            true => format!("No difference: all {count} candidates tie{at}"),
            false => format!("Tied: {}{at}", all(best)),
        };
    }
    // A regret is a loss, so the runner-up has the least of it.
    let sign = if rule == "MinimaxRegret" { -1.0 } else { 1.0 };
    let others = ranking.scores.iter().filter(|s| !best.contains(&s.policy));
    let runner = others
        .filter_map(|s| Some((s, s.score?)))
        .max_by(|a, b| (sign * a.1).total_cmp(&(sign * b.1)));
    let (Some(mine), Some((runner, theirs))) = (mine, runner) else {
        return format!("Best: {shown}");
    };
    let outcome = report.outcomes.iter().find(|o| o.root == ranking.root);
    let unit = outcome.map(|o| unit(&o.unit)).unwrap_or_default();
    let by = format!("{}{unit}", number((mine - theirs).abs()));
    let other = said(&runner.policy);
    match rule {
        "Maximin" => format!("Best: {shown}, its worst case beats that of {other} by {by}"),
        "MinimaxRegret" => {
            format!("Best: {shown}, its largest regret is {by} less than that of {other}")
        }
        "EU" => {
            let delta = report.deltas.iter().find(|d| {
                (&d.root, &d.stratum, &d.a, &d.b)
                    == (&ranking.root, &ranking.stratum, first, &runner.policy)
            });
            let win = delta.and_then(|d| d.win);
            let win = win.map(|w| format!(" (win {})", percent(w))).unwrap_or_default();
            format!("Best: {shown}, beats {other} by {by}{win}")
        }
        _ => format!("Best: {shown}, beats {other} by {by} in {rule}"),
    }
}

/// The closest flip in relative terms, or how far the sweeps looked. Either way
/// it names what was not tested, so that silence never reads as safety.
fn nearest_flip(all: &[Leverage], ranking: &Ranking, names: &Names) -> String {
    let rows: Vec<&Leverage> = about(all, ranking).filter(|l| l.sweep.is_some()).collect();
    if rows.is_empty() {
        return "No uncertain constant to sweep".into();
    }
    let tested = |l: &&Leverage| {
        l.sweep.as_ref().is_some_and(|s| s.status == "stable" || s.status == "flips")
    };
    let untested: Vec<&str> =
        rows.iter().filter(|l| !tested(l)).map(|l| names.get(&l.source)).collect();
    let listed = |all: &[&str]| match all {
        [a, b, c, rest @ ..] if !rest.is_empty() => {
            format!("{a}, {b}, {c} and {} more", rest.len())
        }
        all => all.join(", "),
    };
    let distance = |f: &Flip| ((f.lo + f.hi) / 2.0 - f.value).abs() / f.value.abs();
    let flips = rows.iter().flat_map(|l| l.flips.iter().map(move |f| (&l.source, f)));
    if let Some((source, flip)) = flips.min_by(|a, b| distance(a.1).total_cmp(&distance(b.1))) {
        let at = (flip.lo + flip.hi) / 2.0;
        let side = if at < flip.value { "below" } else { "above" };
        let lead = if ranking.best.len() == 1 { "Flips to" } else { "Changes to" };
        let rest = match untested.as_slice() {
            [] => String::new(),
            all => format!(". Not fully tested: {}", listed(all)),
        };
        return format!(
            "{lead} {} if {} goes {side} about {}{}{rest}",
            said(&flip.b),
            names.get(source),
            number(rough(at)),
            unit(&flip.unit),
        );
    }
    let swept: Vec<_> =
        rows.iter().filter(|l| tested(l)).filter_map(|l| l.sweep.as_ref()).collect();
    if swept.is_empty() {
        let first = rows[0].sweep.as_ref().expect("only swept rows are kept");
        let reason = first.reason.as_deref().unwrap_or("-");
        return match first.status.as_str() {
            "failed" => format!("Flips not tested: a scaled run stopped with {reason}"),
            _ => format!("Flips not tested: {reason}"),
        };
    }
    // The range that every tested constant covered.
    let lo = swept.iter().filter_map(|s| s.lo).fold(0.0, f64::max);
    let hi = swept.iter().filter_map(|s| s.hi).fold(f64::INFINITY, f64::min);
    let range = format!("within ×{} to ×{}", number(lo), number(hi));
    match untested.as_slice() {
        [] => format!("No flip found {range}"),
        all => format!(
            "No flip found in {} of {} constants {range}. Not tested: {}",
            swept.len(),
            rows.len(),
            listed(all)
        ),
    }
}

/// Words onto lines of at most [`WIDTH`], with a hanging indent.
fn wrap(out: &mut String, indent: &str, text: &str) {
    let mut line = indent.to_string();
    let mut empty = true;
    for word in text.split_whitespace() {
        if !empty && line.chars().count() + 1 + word.chars().count() > WIDTH {
            out.push_str(&line);
            out.push('\n');
            line = format!("{indent}  ");
            empty = true;
        }
        if !empty {
            line.push(' ');
        }
        line.push_str(word);
        empty = false;
    }
    out.push_str(&line);
    out.push('\n');
}

/// The ends of a long name, which tell it apart best.
fn middle(text: &str, room: usize) -> String {
    let all: Vec<char> = text.chars().collect();
    if all.len() <= room {
        return text.to_string();
    }
    let head = (room - 3) / 2;
    let tail = room - 3 - head;
    let (start, end) = (all[..head].iter(), all[all.len() - tail..].iter());
    start.copied().chain("...".chars()).chain(end.copied()).collect()
}

fn stratum(parts: &[String]) -> String {
    if parts.is_empty() { String::new() } else { format!(" [{}]", parts.join(", ")) }
}

/// One block per root and stratum, in report order.
fn outcomes(out: &mut String, all: &[Outcome]) {
    let mut groups: Vec<Vec<&Outcome>> = Vec::new();
    for outcome in all {
        let same = |g: &&mut Vec<&Outcome>| {
            (&g[0].root, &g[0].stratum) == (&outcome.root, &outcome.stratum)
        };
        match groups.iter_mut().find(same) {
            Some(group) => group.push(outcome),
            None => groups.push(vec![outcome]),
        }
    }
    for group in groups {
        outcome_block(out, &group);
    }
}

/// A quantity over time, thinned to steps that fit a screen.
fn over_time(out: &mut String, t: &Trajectory) {
    out.push_str(&format!("\n{}{}\n", name(&t.root), stratum(&t.stratum)));
    if let Some(policy) = &t.policy {
        out.push_str(&format!("  policy {}\n", said(policy)));
    }
    if !matches!(t.unit.as_str(), "" | "1") {
        out.push_str(&format!("  unit {}\n", t.unit));
    }
    let last = t.steps.len().saturating_sub(1);
    let gaps = last.clamp(1, STEPS - 1);
    let mut shown: Vec<usize> = (0..=gaps).map(|i| i * last / gaps).collect();
    shown.dedup();
    if shown.len() < t.steps.len() {
        out.push_str(&format!("  {} of {} steps\n", shown.len(), t.steps.len()));
    }
    let bounded = t.steps.iter().any(|s| s.pending > 0.0);
    let mut head = vec![Cell::left("at"), Cell::right("mean")];
    head.extend(["p05", "p25", "p50", "p75", "p95"].map(Cell::right));
    if bounded {
        head.push(Cell::right("Pending"));
    }
    let mut rows = vec![head];
    for step in shown.into_iter().map(|i| &t.steps[i]) {
        let mut row = vec![Cell::left(&when(&step.at)), Cell::number(step.mean)];
        row.extend([step.p05, step.p25, step.p50, step.p75, step.p95].map(|p| match p {
            None => Cell::right("Pending"),
            some => Cell::number(some),
        }));
        if bounded {
            row.push(Cell::share(Some(step.pending)));
        }
        rows.push(row);
    }
    table(out, &rows);
}

fn outcome_block(out: &mut String, group: &[&Outcome]) {
    let first = group[0];
    out.push_str(&format!("\n{}{}\n", name(&first.root), stratum(&first.stratum)));
    let unit = group.iter().all(|o| o.unit == first.unit).then_some(first.unit.as_str());
    if let Some(unit) = unit.filter(|u| !u.is_empty() && *u != "1") {
        out.push_str(&format!("  unit {unit}\n"));
    }
    let bounded = group.iter().any(|o| o.horizon.is_some());
    if let Some(horizon) = group.iter().find_map(|o| o.horizon.as_ref()) {
        out.push_str(&format!("  by {horizon}\n"));
    }
    let mut points: Vec<f64> = group.iter().flat_map(|o| &o.quantiles).map(|q| q.p).collect();
    points.sort_by(f64::total_cmp);
    points.dedup();
    let conditional = group.iter().any(|o| o.quantiles.iter().any(|q| q.conditional));

    let mut head = vec![Cell::left("policy")];
    if unit.is_none() {
        head.push(Cell::left("unit"));
    }
    head.extend([Cell::right("mean"), Cell::right("se")]);
    if bounded {
        head.extend([Cell::right("completed"), Cell::right("Pending")]);
    }
    if conditional {
        head.push(Cell::left("quantiles"));
    }
    head.extend(points.iter().map(|p| Cell::right(&format!("p{:02}", (p * 100.0).round()))));
    let mut rows = vec![head];
    for outcome in group {
        let policy = middle(&said(outcome.policy.as_deref().unwrap_or("-")), LABEL);
        let mut row = vec![Cell::left(&policy)];
        if unit.is_none() {
            row.push(Cell::left(&outcome.unit));
        }
        row.extend([Cell::number(outcome.mean), Cell::number(outcome.se)]);
        if bounded {
            row.extend([Cell::share(outcome.completed_mass), Cell::share(outcome.pending)]);
        }
        quantile_rows(&mut rows, row, outcome, &points, conditional);
    }
    table(out, &rows);
}

/// Completes `row`. Unconditional quantiles and those of completed worlds take
/// a line each.
fn quantile_rows(
    rows: &mut Vec<Vec<Cell>>,
    row: Vec<Cell>,
    outcome: &Outcome,
    points: &[f64],
    conditional: bool,
) {
    let cells = |flag| points.iter().map(move |p| quantile(outcome, *p, flag));
    let has = |flag| outcome.quantiles.iter().any(|q| q.conditional == flag);
    if !conditional || outcome.quantiles.is_empty() {
        let mut line = row;
        if conditional {
            line.push(Cell::left("-"));
        }
        line.extend(cells(false));
        rows.push(line);
        return;
    }
    let blank = vec![Cell::left(""); row.len()];
    let mut lead = Some(row);
    for (flag, label) in [(false, "of all"), (true, "of completed")] {
        if has(flag) {
            let mut line = lead.take().unwrap_or_else(|| blank.clone());
            line.push(Cell::left(label));
            line.extend(cells(flag));
            rows.push(line);
        }
    }
}

fn quantile(outcome: &Outcome, p: f64, conditional: bool) -> Cell {
    let found = outcome.quantiles.iter().find(|q| q.p == p && q.conditional == conditional);
    let text = match found {
        None => "-".to_string(),
        Some(Quantile { value: Value::String(text), .. }) => text.clone(),
        Some(Quantile { value: Value::Null, pending: true, .. }) => "Pending".to_string(),
        Some(q) => q.value.as_f64().map_or_else(|| "-".to_string(), number),
    };
    Cell::right(&text)
}

fn rankings(out: &mut String, report: &RunReport) {
    for ranking in &report.rankings {
        out.push_str(&format!(
            "\nranking {}{}  {} / {}\n",
            name(&ranking.root),
            stratum(&ranking.stratum),
            ranking.theory,
            ranking.rule
        ));
        let mut rows = vec![vec![Cell::left("policy"), Cell::right("score"), Cell::left("")]];
        for score in &ranking.scores {
            let mut marks = Vec::new();
            if ranking.best.contains(&score.policy) {
                marks.push("best");
            }
            if score.dominated {
                marks.push("dominated");
            }
            rows.push(vec![
                Cell::left(&middle(&said(&score.policy), LABEL * 2)),
                Cell::number(score.score),
                Cell::left(&marks.join(", ")),
            ]);
        }
        table(out, &rows);
    }
}

/// Splits rows into runs that share a heading, in order of first appearance.
fn grouped_by<'a, T>(
    rows: impl IntoIterator<Item = &'a T>,
    heading: impl Fn(&T) -> String,
) -> Vec<(String, Vec<&'a T>)> {
    let mut groups: Vec<(String, Vec<&T>)> = Vec::new();
    for row in rows {
        let own = heading(row);
        match groups.iter_mut().find(|g| g.0 == own) {
            Some(group) => group.1.push(row),
            None => groups.push((own, vec![row])),
        }
    }
    groups
}

fn deltas(out: &mut String, report: &RunReport) {
    if report.deltas.is_empty() {
        return;
    }
    out.push_str("\npaired differences (common random numbers)\n");
    let heading = |d: &crate::report::Delta| {
        format!("{}{}: {} minus", name(&d.root), stratum(&d.stratum), said(&d.a))
    };
    for (title, group) in grouped_by(&report.deltas, heading) {
        wrap(out, "  ", &title);
        let mut rows = vec![vec![
            Cell::left("policy"),
            Cell::right("mean"),
            Cell::right("se"),
            Cell::right("win"),
            Cell::right("tie"),
            Cell::right("pairs"),
        ]];
        for d in group {
            rows.push(vec![
                Cell::left(&middle(&said(&d.b), LABEL)),
                Cell::number(d.mean),
                Cell::number(d.se),
                Cell::share(d.win),
                Cell::share(d.tie),
                Cell::right(&grouped(&d.pairs.to_string())),
            ]);
        }
        table(out, &rows);
    }
}

fn leverage(out: &mut String, all: &[Leverage], names: &Names) {
    for action in ["Research", "Reflect", "Ignore", "Unresolved"] {
        let found = all.iter().filter(|l| l.action == action);
        let heading = |l: &Leverage| format!("{}{}", name(&l.root), stratum(&l.stratum));
        let groups = grouped_by(found, heading);
        if !groups.is_empty() {
            out.push_str(&format!("\nleverage: {action}\n"));
        }
        for (title, group) in groups {
            wrap(out, "  ", &title);
            leverage_block(out, &group, names);
        }
    }
}

fn leverage_block(out: &mut String, found: &[&Leverage], names: &Names) {
    let mut rows = vec![vec![
        Cell::right("rank"),
        Cell::left("source"),
        Cell::right("EVPI"),
        Cell::left("interval"),
        Cell::left("unit"),
        Cell::left("sweep"),
    ]];
    for l in found {
        let interval = match (l.lower, l.upper) {
            (Some(lo), Some(hi)) => format!("[{}, {}]", number(lo), number(hi)),
            _ => "-".to_string(),
        };
        rows.push(vec![
            Cell::right(&l.rank.map_or_else(|| "-".to_string(), |r| r.to_string())),
            Cell::left(&middle(names.get(&l.source), LABEL)),
            Cell::number(l.evpi),
            Cell::left(&interval),
            Cell::left(&l.unit),
            Cell::left(&l.sweep.as_ref().map(swept).unwrap_or_default()),
        ]);
    }
    table(out, &rows);
    let why = |l: &Leverage| match (&l.reason, &l.sweep) {
        (Some(reason), _) => format!("no EVPI, {reason}"),
        (None, Some(sweep)) => match (sweep.status.as_str(), &sweep.reason) {
            ("failed", Some(code)) => format!("a scaled run stopped with {code}"),
            (_, Some(reason)) => format!("not tested, {reason}"),
            _ => String::new(),
        },
        (None, None) => String::new(),
    };
    for (reason, group) in grouped_by(found.iter().copied(), why) {
        if !reason.is_empty() {
            let who: Vec<&str> = group.iter().map(|l| names.get(&l.source)).collect();
            wrap(out, "  ", &format!("{}: {reason}", who.join(", ")));
        }
    }
    for l in found {
        for flip in &l.flips {
            let text = format!(
                "flip {}: {} to {} between {} and {}{}",
                names.get(&l.source),
                said(&flip.a),
                said(&flip.b),
                number(flip.lo),
                number(flip.hi),
                unit(&flip.unit),
            );
            wrap(out, "  ", &text);
        }
    }
}

/// A sweep status in words. Only a finished sweep says how far it looked.
fn swept(sweep: &Sweep) -> String {
    let factor = |f: Option<f64>| f.map_or_else(|| "-".to_string(), number);
    match sweep.status.as_str() {
        "stable" => format!("no flip ×{} to ×{}", factor(sweep.lo), factor(sweep.hi)),
        "flips" => "flips".to_string(),
        "failed" => "run failed".to_string(),
        _ => "not tested".to_string(),
    }
}

fn variance(out: &mut String, report: &RunReport, names: &Names) {
    if report.variance.is_empty() {
        return;
    }
    out.push_str("\nvariance\n");
    let heading = |v: &crate::report::Variance| {
        let policy = v.policy.as_ref().map(|p| format!("  {}", said(p))).unwrap_or_default();
        format!("{}{}{policy}", name(&v.root), stratum(&v.stratum))
    };
    for (title, group) in grouped_by(&report.variance, heading) {
        wrap(out, "  ", &title);
        let mut rows = vec![vec![
            Cell::left("group"),
            Cell::right("estimate"),
            Cell::right("se"),
            Cell::left(""),
        ]];
        for v in &group {
            let note = if v.estimate.is_none() { v.method.as_str() } else { "" };
            rows.push(vec![
                Cell::left(&middle(names.get(&v.group), LABEL)),
                Cell::number(v.estimate),
                Cell::number(v.se),
                Cell::left(note),
            ]);
        }
        table(out, &rows);
        let estimated = group.iter().filter(|v| v.estimate.is_some());
        for (method, _) in grouped_by(estimated.copied(), |v| v.method.clone()) {
            wrap(out, "  ", &method);
        }
    }
}

fn inference(out: &mut String, report: &RunReport) {
    if report.inference.is_empty() {
        return;
    }
    out.push_str("\ninference\n");
    let heading = |i: &Inference| format!("{}{}", i.site, stratum(&i.stratum));
    for (title, group) in grouped_by(&report.inference, heading) {
        wrap(out, "  ", &title);
        for i in group.iter().take(FITS) {
            wrap(out, "    ", &fit(i));
        }
        if group.len() > FITS {
            wrap(out, "    ", &format!("and {} more, all in the JSON report", group.len() - FITS));
        }
    }
}

fn fit(i: &Inference) -> String {
    let mut parts = vec![i.method.clone()];
    if i.particles > 0 {
        parts.push(format!("{} particles", grouped(&i.particles.to_string())));
    }
    parts.extend(i.ess.map(|ess| format!("ESS {}", number(ess))));
    parts.extend(i.survival.map(|s| format!("survival {}", percent(s))));
    parts.extend(i.log_evidence.map(|log| format!("log evidence {}", number(log))));
    parts.extend(
        i.log_normalizer.map(|log| format!("log normalizer (not evidence) {}", number(log))),
    );
    if i.resampled {
        parts.push("resampled".to_string());
    }
    parts.join(", ")
}

/// The ledger, one line per source.
fn sources(out: &mut String, all: &[SourceRow]) {
    if all.is_empty() {
        return;
    }
    out.push_str("\nsources\n");
    let kinds = all.iter().map(|s| s.kind.chars().count()).max().unwrap_or(0);
    let ids = all.iter().map(|s| s.id.chars().count()).max().unwrap_or(0).min(40);
    for s in all {
        let mut notes = Vec::new();
        notes.extend(s.n.map(|n| format!("n={n}")));
        notes.extend(s.source_uri.clone());
        notes.extend(s.synced_at.as_ref().map(|at| format!("synced {at}")));
        if s.stale {
            notes.push("STALE".to_string());
        }
        let mut line = format!("  {:<kinds$}  {:<ids$}  ", s.kind, s.id);
        let notes =
            if notes.is_empty() { String::new() } else { format!("  ({})", notes.join(", ")) };
        if line.chars().count() + notes.chars().count() + 20 > WIDTH {
            out.push_str(line.trim_end());
            out.push('\n');
            line = "      ".to_string();
        }
        // Only the free text is cut to fit.
        let room = WIDTH.saturating_sub(line.chars().count() + notes.chars().count()).max(20);
        line += &clip(&s.detail, room);
        line += &notes;
        out.push_str(line.trim_end());
        out.push('\n');
    }
}

/// One line of at most `room` characters.
fn clip(text: &str, room: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= room {
        return line;
    }
    line.chars().take(room - 3).collect::<String>() + "..."
}

#[derive(Clone)]
struct Cell {
    text: String,
    right: bool,
}

impl Cell {
    fn left(text: &str) -> Cell {
        Cell { text: text.to_string(), right: false }
    }

    fn right(text: &str) -> Cell {
        Cell { text: text.to_string(), right: true }
    }

    fn number(value: Option<f64>) -> Cell {
        Cell::right(&value.map_or_else(|| "-".to_string(), number))
    }

    fn share(value: Option<f64>) -> Cell {
        Cell::right(&value.map_or_else(|| "-".to_string(), percent))
    }
}

/// Indented columns two spaces apart. The first row is the header, and each of
/// its cells sets the alignment of its column.
fn table(out: &mut String, rows: &[Vec<Cell>]) {
    let Some(head) = rows.first() else { return };
    let widths: Vec<usize> = (0..head.len())
        .map(|i| rows.iter().filter_map(|r| r.get(i)).map(|c| c.text.chars().count()).max())
        .map(|w| w.unwrap_or(0))
        .collect();
    for row in rows {
        let mut line = String::new();
        for ((cell, column), width) in row.iter().zip(head).zip(&widths) {
            let width = *width;
            if column.right {
                line += &format!("  {:>width$}", cell.text);
            } else {
                line += &format!("  {:<width$}", cell.text);
            }
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
}

fn percent(share: f64) -> String {
    format!("{:.1}%", share * 100.0)
}

/// Two significant digits. A sweep runs few worlds and stops at a bracket, so a
/// flip point is not known any better.
fn rough(value: f64) -> f64 {
    format!("{value:.1e}").parse().unwrap_or(value)
}

/// Four significant digits below a thousand, whole units with separators above.
fn number(value: f64) -> String {
    let size = value.abs();
    if size == 0.0 {
        return "0".to_string();
    }
    if !(1e-4..1e15).contains(&size) {
        return format!("{value:.3e}");
    }
    if size >= 999.95 {
        return grouped(&format!("{value:.0}"));
    }
    let digits = (3 - size.log10().floor() as i32).max(0) as usize;
    let text = format!("{value:.digits$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    }
}

/// Commas every three digits of a whole number.
fn grouped(whole: &str) -> String {
    let (sign, digits) = whole.strip_prefix('-').map_or(("", whole), |d| ("-", d));
    let mut out = String::from(sign);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::{Delta, Score, Variance};
    use serde_json::json;

    fn empty() -> RunReport {
        RunReport {
            abi: "omen/0".into(),
            engine: "omen 0.1.0".into(),
            model_digest: "0123456789abcdef".into(),
            data_digest: None,
            as_of: Some("2030-01-01".into()),
            seed: Some("0".into()),
            worlds: 10_000,
            sources: vec![],
            outcomes: vec![],
            trajectories: Vec::new(),
            rankings: vec![],
            deltas: vec![],
            variance: vec![],
            leverage: vec![],
            checks: vec![],
            inference: vec![],
        }
    }

    fn outcome(policy: &str) -> Outcome {
        let point = |p, value, pending, conditional| Quantile { p, value, pending, conditional };
        Outcome {
            root: "report:m.r".into(),
            stratum: vec!["Growth=Down".into()],
            policy: Some(policy.into()),
            unit: "Days".into(),
            horizon: Some("2030-06-01".into()),
            completed_mass: Some(0.8),
            pending: Some(0.2),
            mean: Some(12.34567),
            se: Some(0.1),
            quantiles: vec![
                point(0.5, json!(12), false, false),
                point(0.95, json!(null), true, false),
                point(0.5, json!("2030-02-01"), false, true),
            ],
            distribution: None,
            sources: vec![],
        }
    }

    fn full() -> RunReport {
        let score = |policy: &str, score, dominated| Score {
            policy: policy.into(),
            score: Some(score),
            dominated,
        };
        let row = |action: &str| Leverage {
            root: "report:m.r".into(),
            stratum: vec![],
            source: format!("m.{action}"),
            rank: Some(1),
            action: action.into(),
            evpi: Some(3.0),
            lower: Some(2.0),
            upper: Some(4.0),
            unit: "USD".into(),
            flips: vec![Flip {
                a: "Buy".into(),
                b: "Wait".into(),
                lo: 0.2,
                hi: 0.3,
                unit: "1".into(),
                value: 0.5,
            }],
            reason: None,
            sweep: None,
        };
        RunReport {
            outcomes: vec![outcome("Wait"), outcome("Buy")],
            rankings: vec![Ranking {
                root: "report:m.r".into(),
                stratum: vec![],
                theory: "CDT".into(),
                rule: "EU".into(),
                best: vec!["Buy".into()],
                scores: vec![score("Buy", 150_000.0, false), score("Wait", 2.0, true)],
            }],
            deltas: vec![Delta {
                root: "report:m.r".into(),
                stratum: vec![],
                a: "Buy".into(),
                b: "Wait".into(),
                mean: Some(1.5),
                se: Some(0.01),
                win: Some(0.75),
                tie: Some(0.0),
                pairs: 10_000,
                method: "crn".into(),
            }],
            variance: vec![Variance {
                root: "report:m.r".into(),
                stratum: vec![],
                policy: None,
                group: "ops".into(),
                sources: vec![],
                estimate: None,
                se: None,
                method: "unavailable".into(),
            }],
            leverage: vec![row("Ignore"), row("Research")],
            inference: vec![Inference {
                site: "m.fit".into(),
                stratum: vec![],
                method: "importance".into(),
                ess: Some(512.25),
                particles: 10_000,
                log_evidence: None,
                log_normalizer: Some(-3.5),
                survival: Some(1.0),
                resampled: false,
            }],
            sources: vec![SourceRow {
                id: "m.rate".into(),
                kind: "Guess".into(),
                detail: "long ".repeat(60),
                source_uri: None,
                synced_at: None,
                n: None,
                stale: false,
            }],
            ..empty()
        }
    }

    #[test]
    fn rounds_for_reading() {
        let shown = [0.0, 0.123456, -2.5, 12.0, 999.99, 1234567.8, -1000.0, 1e-9].map(number);
        assert_eq!(
            shown,
            ["0", "0.1235", "-2.5", "12", "1,000", "1,234,568", "-1,000", "1.000e-9"]
        );
    }

    #[test]
    fn run_shows_every_section() {
        let text = run(&full());
        for part in [
            "omen run  as of 2030-01-01  seed 0  10,000 worlds  model 01234567",
            "m.r\n  Best: Buy, beats Wait by 149,998 Days (win 75.0%)\n",
            "m.r [Growth=Down]",
            "by 2030-06-01",
            "80.0%",
            "of completed",
            "2030-02-01",
            "Pending",
            "150,000",
            "best",
            "dominated",
            "m.r: Buy minus",
            "75.0%",
            "flip Research: Buy to Wait between 0.2 and 0.3\n",
            "No uncertain constant to sweep",
            "log normalizer (not evidence) -3.5",
            "Guess  m.rate",
        ] {
            assert!(text.contains(part), "{part}\n{text}");
        }
        assert!(text.find("leverage: Research") < text.find("leverage: Ignore"), "{text}");
        assert!(!text.contains("log evidence") && !text.contains("report:"), "{text}");
        for line in text.lines() {
            assert!(line.chars().count() <= WIDTH, "{line}");
        }
    }

    fn ranking(rule: &str, best: &[&str], scores: &[(&str, f64)]) -> Ranking {
        let score = |(policy, score): &(&str, f64)| Score {
            policy: (*policy).into(),
            score: Some(*score),
            dominated: false,
        };
        Ranking {
            root: "report:m.r".into(),
            stratum: vec![],
            theory: "CDT".into(),
            rule: rule.into(),
            best: best.iter().map(|b| (*b).into()).collect(),
            scores: scores.iter().map(score).collect(),
        }
    }

    #[test]
    fn verdicts_are_true_to_the_rule() {
        let say = |rule, best: &[&str], scores: &[(&str, f64)]| {
            verdict(&empty(), &ranking(rule, best, scores))
        };
        let two = [("a", 3.0), ("b", 1.0)];
        assert_eq!(say("EU", &["a"], &two), "Best: a, beats b by 2");
        assert_eq!(say("CVaR(0.1)", &["a"], &two), "Best: a, beats b by 2 in CVaR(0.1)");
        assert_eq!(say("Maximin", &["a"], &two), "Best: a, its worst case beats that of b by 2");
        assert_eq!(
            say("MinimaxRegret", &["b"], &[("a", 3.0), ("b", 1.0), ("c", 9.0)]),
            "Best: b, its largest regret is 2 less than that of a"
        );
        assert_eq!(
            say("EU", &["a", "b"], &[("a", 1.0), ("b", 1.0)]),
            "No difference: all 2 candidates tie, each scoring 1"
        );
        assert_eq!(
            say("EAdmissible", &["a", "b"], &[("a", 0.0), ("b", 0.0), ("c", 0.0)]),
            "Admissible: a; b, so no single best"
        );
        assert_eq!(say("EU", &[], &two), "No best: some candidates have no matching worlds");
    }

    #[test]
    fn the_nearest_flip_or_the_reason_there_is_none() {
        let row = |status: &str, reason: Option<&str>, flips: &[(f64, f64)]| Leverage {
            root: "report:m.r".into(),
            stratum: vec![],
            source: format!("m.{status}"),
            rank: None,
            action: "Unresolved".into(),
            evpi: None,
            lower: None,
            upper: None,
            unit: "1".into(),
            flips: flips
                .iter()
                .map(|(at, value)| Flip {
                    a: "a".into(),
                    b: "b".into(),
                    lo: *at,
                    hi: *at,
                    unit: "1".into(),
                    value: *value,
                })
                .collect(),
            reason: None,
            sweep: Some(Sweep {
                status: status.into(),
                lo: Some(0.5),
                hi: Some(2.0),
                worlds: 1000,
                reason: reason.map(Into::into),
            }),
        };
        let say = |rows: &[Leverage]| {
            nearest_flip(rows, &ranking("EU", &["a"], &[]), &Names(BTreeMap::new()))
        };
        let near = row("flips", None, &[(0.9012, 1.0)]);
        let far = row("flips", None, &[(20.0, 10.0)]);
        assert_eq!(say(&[far, near]), "Flips to b if m.flips goes below about 0.9");
        assert_eq!(say(&[row("stable", None, &[])]), "No flip found within ×0.5 to ×2");
        let broken = row("failed", Some("E-NUMERIC"), &[]);
        assert_eq!(
            say(&[row("stable", None, &[]), broken.clone()]),
            "No flip found in 1 of 2 constants within ×0.5 to ×2. Not tested: m.failed"
        );
        assert_eq!(say(&[broken]), "Flips not tested: a scaled run stopped with E-NUMERIC");
        assert_eq!(say(&[]), "No uncertain constant to sweep");
    }

    #[test]
    fn names_are_short_where_one_source_has_them() {
        let row = |id: &str, detail: &str| SourceRow {
            id: id.into(),
            kind: "Guess".into(),
            detail: detail.into(),
            source_uri: None,
            synced_at: None,
            n: None,
            stale: false,
        };
        let sources = vec![
            row("m.price#value", "quote"),
            row("m.faulty#body", ""),
            row("m.faulty#body/arg1", "age"),
            row("m.test#body/then", "hit rate"),
            row("m.test#body/else", "false alarms"),
            row("m.twin#body/then", "same"),
            row("m.twin#body/else", "same"),
        ];
        let names = Names::of(&RunReport { sources, ..empty() });
        let ids = ["m.price#value", "m.faulty#body", "m.faulty#body/arg1", "m.test#body/then"];
        assert_eq!(
            ids.map(|id| names.get(id).to_string()),
            ["price", "faulty", "faulty (age)", "test (hit rate)"]
        );
        assert_eq!(names.get("m.twin#body/then"), "m.twin#body/then");
        assert_eq!(said("false: Buy, true: Walk"), "Walk if true else Buy");
        assert_eq!(said("false: Buy, true: Buy or Wait"), "always Buy or Wait");
    }

    #[test]
    fn an_outcome_reads_as_a_sentence() {
        let point = |p, value, conditional| Quantile { p, value, pending: false, conditional };
        let all = |values: [Value; 3], conditional| {
            let points = [0.05, 0.5, 0.95].into_iter().zip(values);
            points.map(|(p, v)| point(p, v, conditional)).collect::<Vec<_>>()
        };
        let plain = Outcome { horizon: None, completed_mass: None, ..outcome("-") };
        let of = |unit: &str, mean, quantiles| {
            summary(&Outcome { unit: unit.into(), mean, quantiles, ..plain.clone() })
        };
        let spread = all([json!(5), json!(12), json!(20)], false);
        assert_eq!(
            of("USD", Some(12.5), spread).unwrap(),
            "mean 12.5 USD, median 12, 90% between 5 and 20"
        );
        assert_eq!(of("Bool", Some(0.25), vec![]).unwrap(), "true in 25.0% of worlds");
        let same = all([json!(0.3), json!(0.3), json!(0.3)], false);
        assert_eq!(of("Prob", Some(0.3), same).unwrap(), "mean 0.3");
        assert_eq!(of("m.Sky", None, vec![]), None);
        let dates = all([json!("2030-01-05"), json!("2030-02-01"), json!("2030-03-01")], true);
        assert_eq!(
            summary(&Outcome { mean: None, quantiles: dates, ..outcome("-") }).unwrap(),
            "happens by 2030-06-01 in 80.0% of worlds; when it does, median 2030-02-01, \
             90% between 2030-01-05 and 2030-03-01"
        );
    }

    #[test]
    fn test_lists_checks_and_counts() {
        let row = |status: &str, replay: Option<&str>| CheckRow {
            root: format!("check:m.{status}"),
            stratum: vec![],
            policy: None,
            mode: "always".into(),
            status: status.into(),
            visits: 4,
            eligible: 3,
            hits: 2,
            violations: 1,
            replay: replay.map(Into::into),
        };
        let rows =
            vec![row("pass", Some("om0_w")), row("fail", Some("om0_x")), row("inconclusive", None)];
        let text = test(&RunReport { checks: rows, ..empty() });
        let lines: Vec<&str> = text.lines().skip(1).collect();
        assert_eq!(
            lines,
            [
                "ok    m.pass  (always, 4 worlds, 3 eligible, 1 violation)",
                "FAIL  m.fail  (always, 4 worlds, 3 eligible, 1 violation)",
                "      replay om0_x",
                "????  m.inconclusive  (always, 4 worlds, 3 eligible, 1 violation)",
                "",
                "3 checks: 1 passed, 1 failed, 1 inconclusive",
            ]
        );
    }
}
