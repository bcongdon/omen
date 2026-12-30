//! Reports of `(time, number)` pairs: the spread at each step and a few worlds.

use omen_diag::Response;
use omen_infer::{Options, respond_run};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn run_with(source: &str, worlds: u64, seed: u64) -> Response {
    let options = Options {
        as_of: Some("2030-01-01".into()),
        worlds: Some(worlds),
        seed: Some(seed.to_string()),
        ..Options::default()
    };
    let files = BTreeMap::from([("m.omn".to_string(), source.to_string())]);
    respond_run("m.omn", &files, &options, &[])
}

/// The report of a run without errors.
#[track_caller]
fn run(source: &str) -> Value {
    let response = run_with(source, 400, 0);
    assert_eq!(response.exit as u8, 0, "{:#?}", response.diagnostics);
    response.report.unwrap()
}

fn numbers(step: &Value) -> [Value; 7] {
    ["p05", "p25", "p50", "p75", "p95", "mean", "pending"].map(|k| step[k].clone())
}

const WALK: &str = r#"
enum Demand { Low, High } struct Point { at: Date, x: Rat }
fn up(m: Date) -> Bool { sample(("up", m), Bernoulli(guess(0.5, "fair")), m) }
fn due() -> Rat { match scenario(Demand) { Low => 0, High => 1 } }
fn walk() -> List<Point> {
    scan(months(now, date("2030-06-01")), Point { at: now, x: 0 }, |s, m| {
        Point { at: m, x: s.x + (if up(m) { 2 } else { 0 }) - due() }
    })
}
report path = by_scenario(Demand, map(walk(), |s| (s.at, s.x)));
"#;

/// One entry per scenario, dated, with the same worlds in the same order.
#[test]
fn every_stratum_has_its_own_fan_over_the_same_worlds() {
    let report = run(WALK);
    assert_eq!(report["outcomes"], json!([]));
    let [low, high] = report["trajectories"].as_array().unwrap().as_slice() else { panic!() };
    for (each, stratum) in [(low, "Demand=Low"), (high, "Demand=High")] {
        assert_eq!(each["root"], "report:m.path");
        assert_eq!((&each["stratum"], &each["policy"]), (&json!([stratum]), &Value::Null));
        let days: Vec<&str> =
            each["steps"].as_array().unwrap().iter().map(|s| s["at"].as_str().unwrap()).collect();
        assert_eq!((days.len(), days[0], days[5]), (6, "2030-01-01", "2030-06-01"));
        let paths = each["paths"].as_array().unwrap();
        let worlds: Vec<u64> = paths.iter().map(|p| p["world"].as_u64().unwrap()).collect();
        assert_eq!(worlds, (0..25).collect::<Vec<_>>());
    }
    // The strata meet the same coins, so they differ by one a month exactly.
    for (a, b) in low["paths"].as_array().unwrap().iter().zip(high["paths"].as_array().unwrap()) {
        for step in 0..6 {
            let gap = a["values"][step].as_f64().unwrap() - b["values"][step].as_f64().unwrap();
            assert_eq!(gap, step as f64 + 1.0);
        }
    }
    let last = &low["steps"][5];
    let mean = last["mean"].as_f64().unwrap();
    assert!((mean - 6.0).abs() < 0.5, "{mean}");
    let spread = ["p05", "p25", "p50", "p75", "p95"].map(|k| last[k].as_f64().unwrap());
    assert!(spread.is_sorted() && spread[0] < spread[4], "{spread:?}");
}

/// The paths shown are worlds of the run, whatever its size.
#[test]
fn sample_paths_are_the_first_worlds() {
    let paths = |worlds| {
        let report = run_with(WALK, worlds, 7).report.unwrap();
        report["trajectories"][1]["paths"].as_array().unwrap().clone()
    };
    let many = paths(2_000);
    assert_eq!(paths(400), many);
    assert_eq!(paths(10), many[..10]);
}

#[test]
fn a_pending_step_has_no_mean() {
    let report = run(r#"
fn hit(k: Int) -> Bool { sample(("hit", k), Bernoulli(guess(0.25, "rate")), latent) }
let most = fact(10, "limit");
fn done(k: Int) -> By<Int, Int> { by(most, if hit(k) { None } else { Some(k * 2) }) }
report path = map([1, 2], |k| (k, done(k)));
"#);
    let found = &report["trajectories"][0];
    assert_eq!(found["steps"].as_array().unwrap().len(), 2);
    for (index, value) in [2.0, 4.0].into_iter().enumerate() {
        let [p05, .., p95, mean, pending] = numbers(&found["steps"][index]);
        assert_eq!((p05, p95, mean), (json!(value), Value::Null, Value::Null));
        assert!((pending.as_f64().unwrap() - 0.25).abs() < 0.1, "{pending}");
    }
    let shown = found["paths"].as_array().unwrap();
    assert!(shown.iter().any(|p| p["values"][0].is_null() && p["values"][1] == json!(4.0)));
}

#[test]
fn a_fixed_path_has_no_sample_worlds() {
    let report = run("report path = map([1, 2], |k| (k, k * 2));");
    let found = &report["trajectories"][0];
    assert_eq!(found["paths"], json!([]));
    let row = |at: i64, v: f64| json!({ "at": at, "p05": v, "p25": v, "p50": v, "p75": v, "p95": v, "mean": v, "pending": 0.0 });
    assert_eq!(found["steps"], json!([row(1, 2.0), row(2, 4.0)]));
}

/// Without one increasing time axis there is no fan, and the report says why.
#[test]
fn a_list_without_a_time_axis_is_inconclusive() {
    let coin = "fn up() -> Bool { sample(\"up\", Bernoulli(guess(0.5, \"fair\")), latent) }\n";
    for list in [
        "[(2, 0), (1, 0)]",
        "[(1, 0), (1, 0)]",
        "map([1, 2], |k| (if up() { k } else { k + 1 }, 0))",
        "map({ let none: List<Int> = []; none }, |k| (k, 0))",
    ] {
        let response = run_with(&format!("{coin}report path = {list};"), 100, 0);
        assert_eq!(response.exit as u8, 0, "{list}: {:#?}", response.diagnostics);
        let codes: Vec<&str> = response.diagnostics.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, ["W-INCONCLUSIVE"], "{list}");
        let report = response.report.unwrap();
        assert_eq!(report["trajectories"], json!([]), "{list}");
        assert_eq!(report["outcomes"][0]["mean"], Value::Null, "{list}");
    }
}

/// Other lists of pairs stay ordinary outcomes.
#[test]
fn only_times_and_numbers_make_a_trajectory() {
    for list in ["[(true, 1)]", "[(1, true)]", "[(1, 1, 1)]", "[1, 2]"] {
        let report = run(&format!("report r = {list};"));
        assert_eq!(report["trajectories"], json!([]), "{list}");
        assert_eq!(report["outcomes"].as_array().unwrap().len(), 1, "{list}");
    }
}
