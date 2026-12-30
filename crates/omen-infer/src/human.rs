//! Terminal text for a [`RunReport`]. No color, aligned columns, and numbers
//! rounded for reading. The JSON response keeps the full values.

use crate::report::{CheckRow, Leverage, Outcome, Quantile, RunReport, SourceRow};
use serde_json::Value;

const WIDTH: usize = 100;

/// Text for `omen run`.
pub fn run(report: &RunReport) -> String {
    let mut out = header("run", report);
    outcomes(&mut out, &report.outcomes);
    rankings(&mut out, report);
    deltas(&mut out, report);
    leverage(&mut out, &report.leverage);
    variance(&mut out, report);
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
        "\n{} checks: {} passed, {} failed, {} inconclusive\n",
        report.checks.len(),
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
    out.push_str(&format!(
        "{status:<4}  {}{}{policy}  ({}, {}/{}/{}/{})\n",
        check.root,
        stratum(&check.stratum),
        check.mode,
        check.visits,
        check.eligible,
        check.hits,
        check.violations,
    ));
    if check.status == "fail"
        && let Some(replay) = &check.replay
    {
        out.push_str(&format!("      replay {replay}\n"));
    }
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

fn outcome_block(out: &mut String, group: &[&Outcome]) {
    let first = group[0];
    out.push_str(&format!("\n{}{}\n", first.root, stratum(&first.stratum)));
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
        let mut row = vec![Cell::left(outcome.policy.as_deref().unwrap_or("-"))];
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
            "\nranking {}  {} / {}\n",
            ranking.root, ranking.theory, ranking.rule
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
                Cell::left(&score.policy),
                Cell::number(score.score),
                Cell::left(&marks.join(", ")),
            ]);
        }
        table(out, &rows);
    }
}

fn deltas(out: &mut String, report: &RunReport) {
    if report.deltas.is_empty() {
        return;
    }
    out.push_str("\npaired differences (common random numbers)\n");
    let mut rows = vec![vec![
        Cell::left("root"),
        Cell::left("a - b"),
        Cell::right("mean"),
        Cell::right("se"),
        Cell::right("win"),
        Cell::right("tie"),
        Cell::right("pairs"),
    ]];
    for d in &report.deltas {
        rows.push(vec![
            Cell::left(&format!("{}{}", short(&d.root), stratum(&d.stratum))),
            Cell::left(&format!("{} - {}", d.a, d.b)),
            Cell::number(d.mean),
            Cell::number(d.se),
            Cell::share(d.win),
            Cell::share(d.tie),
            Cell::right(&grouped(&d.pairs.to_string())),
        ]);
    }
    table(out, &rows);
}

fn leverage(out: &mut String, all: &[Leverage]) {
    for action in ["Research", "Reflect", "Ignore", "Unresolved"] {
        let found: Vec<&Leverage> = all.iter().filter(|l| l.action == action).collect();
        if found.is_empty() {
            continue;
        }
        out.push_str(&format!("\nleverage: {action}\n"));
        let mut rows = vec![vec![
            Cell::right("rank"),
            Cell::left("source"),
            Cell::left("root"),
            Cell::right("EVPI"),
            Cell::left("interval"),
            Cell::left("unit"),
        ]];
        for l in &found {
            let interval = match (l.lower, l.upper) {
                (Some(lo), Some(hi)) => format!("[{}, {}]", number(lo), number(hi)),
                _ => "-".to_string(),
            };
            rows.push(vec![
                Cell::right(&l.rank.map_or_else(|| "-".to_string(), |r| r.to_string())),
                Cell::left(&l.source),
                Cell::left(&format!("{}{}", short(&l.root), stratum(&l.stratum))),
                Cell::number(l.evpi),
                Cell::left(&interval),
                Cell::left(&l.unit),
            ]);
        }
        table(out, &rows);
        for l in found {
            for flip in &l.flips {
                out.push_str(&format!(
                    "  flip {}: {} to {} between {} and {} {}\n",
                    l.source,
                    flip.a,
                    flip.b,
                    number(flip.lo),
                    number(flip.hi),
                    flip.unit,
                ));
            }
        }
    }
}

fn variance(out: &mut String, report: &RunReport) {
    if report.variance.is_empty() {
        return;
    }
    out.push_str("\nvariance\n");
    let mut rows = vec![vec![
        Cell::left("root"),
        Cell::left("group"),
        Cell::left("policy"),
        Cell::right("estimate"),
        Cell::right("se"),
        Cell::left("method"),
    ]];
    for v in &report.variance {
        rows.push(vec![
            Cell::left(&format!("{}{}", short(&v.root), stratum(&v.stratum))),
            Cell::left(&v.group),
            Cell::left(v.policy.as_deref().unwrap_or("-")),
            Cell::number(v.estimate),
            Cell::number(v.se),
            Cell::left(&v.method),
        ]);
    }
    table(out, &rows);
}

fn inference(out: &mut String, report: &RunReport) {
    if report.inference.is_empty() {
        return;
    }
    out.push_str("\ninference\n");
    for i in &report.inference {
        out.push_str(&format!("  {}{}\n", i.site, stratum(&i.stratum)));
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
        out.push_str(&format!("    {}\n", parts.join(", ")));
    }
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

/// The last part of a root ID, for narrow columns.
fn short(root: &str) -> &str {
    root.rsplit('.').next().unwrap_or(root)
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
    use crate::report::{Delta, Flip, Inference, Ranking, Score, Variance};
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
            "report:m.r [Growth=Down]",
            "by 2030-06-01",
            "80.0%",
            "of completed",
            "2030-02-01",
            "Pending",
            "150,000",
            "best",
            "dominated",
            "Buy - Wait",
            "75.0%",
            "flip m.Research: Buy to Wait between 0.2 and 0.3 1",
            "log normalizer (not evidence) -3.5",
            "Guess  m.rate",
        ] {
            assert!(text.contains(part), "{part}\n{text}");
        }
        assert!(text.find("leverage: Research") < text.find("leverage: Ignore"), "{text}");
        assert!(!text.contains("log evidence"), "{text}");
        for line in text.lines() {
            assert!(line.chars().count() <= WIDTH, "{line}");
        }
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
                "ok    check:m.pass  (always, 4/3/2/1)",
                "FAIL  check:m.fail  (always, 4/3/2/1)",
                "      replay om0_x",
                "????  check:m.inconclusive  (always, 4/3/2/1)",
                "",
                "3 checks: 1 passed, 1 failed, 1 inconclusive",
            ]
        );
    }
}
