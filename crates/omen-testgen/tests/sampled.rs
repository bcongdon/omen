//! O2: sampled estimates lie within wide concentration bounds of the exact
//! answer. Seeds are fixed, so a pass stays a pass.

use omen_testgen::ast::*;
use omen_testgen::interp::{Interp, label};
use omen_testgen::oracle::{ENTRY, files, options};
use omen_testgen::{cases, r#gen, par_map};
use serde_json::Value;

const WORLDS: u64 = 4_000;

/// Hoeffding's half width for a mean of values in an interval of width `range`,
/// failing with probability below 1e-9.
fn bound(range: f64) -> f64 {
    range * ((2.0f64 / 1e-9).ln() / (2.0 * WORLDS as f64)).sqrt() + 1e-9
}

fn observes(e: &Expr) -> bool {
    matches!(*e.kind, Kind::Observe(_)) || e.children().into_iter().any(observes)
}

/// Estimates compared for one program, or `None` if it gave no report.
fn check(seed: u64) -> Result<Option<u64>, String> {
    let program = r#gen::program(seed);
    let source = program.print(Roots::Reports);
    let response = omen_infer::respond_run(ENTRY, &files(&source), &options(WORLDS), &[]);
    let internal = response.diagnostics.iter().find(|d| d.code.as_str() == "E-INTERNAL");
    if let Some(d) = internal {
        return Err(format!("seed {seed}: E-INTERNAL: {}\n{source}", d.message));
    }
    let Some(report) = &response.report else { return Ok(None) };
    let interp = Interp::new(&program);
    let mut compared = 0;
    let mut near = |name: String, found: &Value, exact: f64, width: f64| {
        let Some(found) = found.as_f64() else { return Ok(()) };
        compared += 1;
        if (found - exact).abs() <= width {
            Ok(())
        } else {
            Err(format!("seed {seed} {name}: sampled {found}, exact {exact} ± {width}\n{source}"))
        }
    };
    for (i, query) in program.queries.iter().enumerate() {
        let root = format!("report:m.c{i}");
        let rows = |key: &str| {
            let all = report[key].as_array().into_iter().flatten();
            all.filter(|r| r["root"] == root.as_str()).collect::<Vec<_>>()
        };
        match query {
            // Observations shrink the effective sample, so they are left to O1.
            Query::Expected(m) | Query::Probability(m) | Query::Natural(m)
                if !observes(&program.models[*m].body) =>
            {
                let Some((exact, range)) = interp.spread(*m) else { continue };
                for row in rows("outcomes") {
                    near(root.clone(), &row["mean"], exact.to_f64(), bound(range.to_f64()))?;
                }
            }
            Query::Value(study) | Query::Best(study)
                if !observes(&program.models[study.model].body) =>
            {
                let Ok(exact) = interp.compare(study) else { continue };
                let policy = program.policy.as_ref().expect("a policy");
                let range = exact.range.to_f64();
                // Conditioning thins the sample, and regret differences two means.
                let slack = match (study.theory, &study.rule) {
                    (Theory::Edt, _) => 6.0,
                    (_, Rule::Regret) => 2.0,
                    (_, Rule::CVaR(k)) => 2.0 / program.consts[*k].value.to_f64(),
                    _ => 1.0,
                };
                // A conditional mean over few rows has no useful bound.
                for ranking in rows("rankings") {
                    for score in ranking["scores"].as_array().into_iter().flatten() {
                        let found = exact
                            .tables
                            .iter()
                            .position(|t| score["policy"] == label(policy, t).as_str());
                        let Some(table) = found else {
                            return Err(format!("seed {seed}: unknown policy {score}\n{source}"));
                        };
                        if let Some(value) = &exact.scores[table] {
                            let width = bound(range) * slack;
                            near(root.clone(), &score["score"], value.to_f64(), width)?;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(Some(compared))
}

#[test]
fn sampled_estimates_stay_near_exact_answers() {
    let results = par_map(cases(150), check);
    let passed = || results.iter().filter_map(|r| r.as_ref().ok());
    let compared: u64 = passed().filter_map(|c| *c).sum();
    let unrun = passed().filter(|c| c.is_none()).count();
    println!("{} programs, {unrun} without a report, {compared} estimates compared", results.len());
    let failures: Vec<&String> = results.iter().filter_map(|r| r.as_ref().err()).collect();
    assert!(failures.is_empty(), "{} programs differ, first:\n{}", failures.len(), failures[0]);
    assert!(compared > cases(150), "only {compared} estimates were compared");
}
