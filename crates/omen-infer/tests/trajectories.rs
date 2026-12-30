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

const CHOICE: &str = r#"
enum Demand { Low, High } enum Plan { Hold, Double, Quit } struct State { at: Int, x: Real }
policy Pick(view: Unit) -> Plan { Hold }
policy Seen(rich: Bool) -> Plan { Hold }
let steps = fact([1, 2, 3], "steps");
let size = guess(uniform(1, 2), "size of a step");
fn factor(p: Plan) -> Real { match p { Hold => 1, Double => 2, Quit => 0 } }
fn up(k: Int, p: Plan) -> Bool { p != Quit && sample(("up", k), Bernoulli(guess(0.5, "fair")), latent) }
fn walk(p: Plan) -> List<State> {
    scan(steps, State { at: 0, x: 0 }, |s, k| {
        State { at: k, x: s.x + (if up(k, p) { size } else { 0 }) * factor(p) }
    })
}
"#;

fn choice(reports: &str) -> String {
    format!("{CHOICE}{reports}")
}

/// Each fan is the one of a report with that action written in place.
#[test]
fn each_policy_has_the_fan_of_its_action() {
    let report = run(&choice(
        r#"
report all = by_policy(Pick, map(walk(decide @ now Pick(())), |s| (s.at, s.x)));
report hold = map(walk(Hold), |s| (s.at, s.x));
report double = map(walk(Double), |s| (s.at, s.x));
report quit = map(walk(Quit), |s| (s.at, s.x));
"#,
    ));
    let fans = report["trajectories"].as_array().unwrap();
    let policies: Vec<&Value> = fans.iter().map(|t| &t["policy"]).collect();
    let null = &Value::Null;
    assert_eq!(policies, [&json!("Hold"), &json!("Double"), &json!("Quit"), null, null, null]);
    for (all, alone) in fans[..3].iter().zip(&fans[3..]) {
        assert_eq!((&all["steps"], &all["unit"]), (&alone["steps"], &alone["unit"]));
        assert_eq!(all["paths"], alone["paths"]);
    }
    // The same worlds, so doubling doubles each one.
    let paths = |n: usize| fans[n]["paths"].as_array().unwrap();
    for (one, two) in paths(0).iter().zip(paths(1)) {
        assert_eq!(one["world"], two["world"]);
        let (one, two) = (one["values"][2].as_f64().unwrap(), two["values"][2].as_f64().unwrap());
        assert!((2.0 * one - two).abs() < 1e-12);
    }
    // One hidden input, once, however many candidates read it.
    let rows = report["leverage"].as_array().unwrap();
    let of = |r: &&Value| r["root"] == "report:m.all" && r["source"] == "m.size#value";
    assert_eq!(rows.iter().filter(of).count(), 1, "{rows:#?}");
}

#[test]
fn a_policy_table_lies_inside_a_scenario_table() {
    let report = run(&choice(
        r#"
fn due() -> Real { match scenario(Demand) { Low => 0, High => 1 } }
report both = by_scenario(Demand, by_policy(Pick, map(walk(decide @ now Pick(())), |s| (s.at, s.x - due()))));
report end = by_scenario(Demand, by_policy(Pick, fold(walk(decide @ now Pick(())), due(), |_, s| s.x)));
report ranked = by_scenario(Demand, compare_actions(EU, Pick, fold(walk(decide @ now Pick(())), due(), |_, s| s.x)));
"#,
    ));
    let labels = |rows: &Value| -> Vec<String> {
        let rows = rows.as_array().unwrap().iter();
        rows.map(|t| format!("{} {}", t["stratum"][0], t["policy"]).replace('"', "")).collect()
    };
    let wanted = [
        "Demand=Low Hold",
        "Demand=Low Double",
        "Demand=Low Quit",
        "Demand=High Hold",
        "Demand=High Double",
        "Demand=High Quit",
    ];
    assert_eq!(labels(&report["trajectories"]), wanted);
    // A single number per world is an outcome per action, as a ranking has.
    let outcomes = report["outcomes"].as_array().unwrap();
    assert_eq!(labels(&json!(outcomes[..6])), wanted);
    for (own, ranked) in outcomes[..6].iter().zip(&outcomes[6..]) {
        for field in ["mean", "se", "quantiles", "policy", "stratum"] {
            assert_eq!(own[field], ranked[field], "{field}");
        }
    }
}

#[test]
fn grids_views_dates_and_fixed_paths_have_policies_too() {
    let report = run(&choice(
        r#"
fn scaled(level: Real, view: Unit) -> Plan { if level > 1 { Double } else { Hold } }
report grid = by_policy(Grid(Pick, [1, 2], scaled), map(walk(decide @ now Pick(())), |s| (s.at, s.x)));
report plain = by_policy(Pick, { let p = decide @ now Pick(()); map(steps, |k| (k, k * factor(p))) });
report one = by_policy(Pick, factor(decide @ now Pick(())));
report late = by_policy(Pick, by(now, if up(1, decide @ now Pick(())) { Some(now) } else { None }));
report table = by_policy(Seen, map(walk(decide @ now Seen(sample("rich", Bernoulli(guess(0.5, "even")), now))), |s| (s.at, s.x)));
"#,
    ));
    let of = |kind: &str, root: &str| -> Vec<Value> {
        let rows = report[kind].as_array().unwrap().iter();
        rows.filter(|t| t["root"] == format!("report:m.{root}")).cloned().collect()
    };
    let names = |rows: &[Value]| -> Vec<String> {
        rows.iter().map(|r| r["policy"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(names(&of("trajectories", "grid")), ["1", "2"]);
    let plain = of("trajectories", "plain");
    assert_eq!(names(&plain), ["Hold", "Double", "Quit"]);
    assert_eq!((&plain[1]["steps"][2]["p05"], &plain[1]["paths"]), (&json!(6.0), &json!([])));
    let one = of("outcomes", "one");
    assert_eq!((names(&one).len(), &one[1]["mean"], &one[1]["se"]), (3, &json!(2.0), &json!(0.0)));
    let late = of("outcomes", "late");
    assert_eq!(late[2]["pending"], 1.0);
    assert!((late[0]["pending"].as_f64().unwrap() - 0.5).abs() < 0.1);
    let table = of("trajectories", "table");
    assert_eq!(table.len(), 9);
    assert_eq!(table[1]["policy"], "false: Hold, true: Double");
}

#[test]
fn a_policy_table_is_only_for_reports_where_theories_agree() {
    let first = |body: &str| {
        let response = run_with(&choice(body), 50, 0);
        let error = response.diagnostics.iter().find(|d| d.is_error());
        error.map(|d| d.code.as_str().to_string()).unwrap_or_default()
    };
    let act = "factor(decide @ now Pick(()))";
    assert_eq!(first(&format!("report r = by_policy(Pick, {act});")), "");
    // No act, two acts, a prediction of the policy, and a scenario left open.
    assert_eq!(first("report r = by_policy(Pick, factor(Hold));"), "E-POLICY");
    assert_eq!(first(&format!("report r = by_policy(Pick, {act} + {act});")), "E-POLICY");
    let linked = format!("report r = by_policy(Pick, {act} + factor(shadow(Pick, ())));");
    assert_eq!(first(&linked), "E-POLICY");
    let open = format!(
        "report r = by_policy(Pick, {act} + (if scenario(Demand) == Low {{ 1 }} else {{ 0 }}));"
    );
    assert_eq!(first(&open), "E-SCENARIO");
    // Tables do not nest the other way, and have no value of their own.
    let inside = format!("report r = by_policy(Pick, by_scenario(Demand, {act}));");
    assert_eq!(first(&inside), "E-TYPE");
    assert_eq!(first(&format!("report r = expected(by_policy(Pick, {act}));")), "E-TYPE");
    assert_eq!(
        first(&format!("check always c {{ by_policy(Pick, {act}) == by_policy(Pick, {act}) }}")),
        "E-TYPE"
    );
}
