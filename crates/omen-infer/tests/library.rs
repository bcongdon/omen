//! The library functions of the prelude, run end to end against values worked
//! out by hand.

use omen_diag::Response;
use omen_infer::report::RunReport;
use omen_infer::{Options, respond_run, respond_test};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn files(source: &str) -> BTreeMap<String, String> {
    BTreeMap::from([("m.omn".to_string(), source.to_string())])
}

fn options() -> Options {
    Options { as_of: Some("2030-01-01".into()), worlds: Some(2_000), ..Options::default() }
}

fn report(response: &Response) -> RunReport {
    serde_json::from_value(response.report.clone().unwrap()).unwrap()
}

/// Every check of the program passes.
#[track_caller]
fn passes(source: &str) {
    let response = respond_test("m.omn", &files(source), &options(), &[]);
    assert_eq!(response.exit as u8, 0, "{:#?}", response.diagnostics);
    assert!(report(&response).checks.iter().all(|c| c.status == "pass"));
}

/// The first error of running the program's reports.
#[track_caller]
fn error(source: &str) -> String {
    let response = respond_run("m.omn", &files(source), &options(), &[]);
    let errors = response.diagnostics.iter().find(|d| d.is_error());
    errors.map(|d| d.code.as_str().to_string()).expect("an error")
}

#[test]
fn exact_functions_stay_rational() {
    passes(
        r#"
facts "arithmetic" { let third = 1 / 3; let half = 5 / 2; let sevens = 7 / 3; let four = 4; }
fn whole_parts(x: Rat) -> List<Int> { [floor(x), ceil(x), round(x)] }
check exact low { assert_eq(min(third, half), 1 / 3) }
check exact early {
    min(date("2030-05-01"), date("2030-04-01")) == date("2030-04-01")
}
check exact size { assert_eq(abs(-third), 1 / 3) }
check exact money { assert_eq((abs(-half * 1.USD), floor(half * 1.USD), ceil(-half * 1.USD)), (2.5.USD, 2.USD, -2.USD)) }
check exact up { assert_eq(whole_parts(half), [2, 3, 3]) }
check exact down { assert_eq(whole_parts(-half), [-3, -2, -3]) }
check exact near { assert_eq(whole_parts(sevens), [2, 3, 2]) }
check exact near_down { assert_eq(whole_parts(-sevens), [-3, -2, -2]) }
check exact small { assert_eq(whole_parts(-third), [-1, 0, 0]) }
check exact already { assert_eq(whole_parts(four), [4, 4, 4]) }
check exact powers { assert_eq(pow(third, 3), 1 / 27) }
check exact inverse { assert_eq(pow(third, -2), 9) }
check exact ints { assert_eq(pow(four, 3), 64) }
check exact zeroth { assert_eq(pow(0, 0), 1) }
check exact total { assert_eq(sum([1.USD, 1.USD, 2.USD]), 4.USD) }
check exact thirds { assert_eq(sum([third, third, third]), 1) }
check exact nothing { let none: List<USD> = []; sum(none) == 0.USD && len(none) == 0 }
check exact joined { assert_eq(concat([1, 2], [1]), [1, 2, 1]) }
check exact counted { len(concat([1], [])) == 1 }
"#,
    );
}

#[test]
fn moments_are_population_moments() {
    // A fair die has mean 7/2 and variance 35/12.
    passes(
        r#"
let faces = guess(6, "a die");
facts "half a die" { let middle = 3; }
fn roll() -> Int { sample("roll", UniformInt(1, faces), now) }
fn stake() -> USD { if roll() <= middle { 0.USD } else { 2.USD } }
facts "a die" { let deviation = 1.7078; let slack = 0.1; }
check exact die { assert_eq(variance(roll()), 35 / 12) }
check exact squared { variance(stake()) == 1.USD * 1.USD }
check estimate spread { within(stddev(roll()), deviation, slack) }
check estimate root { within(sqrt(variance(stake())), 1.USD, slack * 1.USD) }
check estimate deviation_of_stake { within(stddev(stake()), 1.USD, slack * 1.USD) }
"#,
    );
}

#[test]
fn moment_reports_carry_a_standard_error() {
    let source = r#"
fn wait() -> Real { sample("wait", Uniform01(), now) }
report v = variance(wait());
report s = stddev(wait());
"#;
    let response = respond_run("m.omn", &files(source), &options(), &[]);
    assert_eq!(response.exit as u8, 0, "{:#?}", response.diagnostics);
    let outcomes = report(&response).outcomes;
    for (outcome, expected) in outcomes.iter().zip([1.0 / 12.0, (1.0f64 / 12.0).sqrt()]) {
        let (mean, se) = (outcome.mean.unwrap(), outcome.se.expect("a bootstrap error"));
        assert!((mean - expected).abs() < 5.0 * se + 0.005, "{mean} ± {se}");
        assert!(se > 0.0 && se < 0.02, "{se}");
    }
}

#[test]
fn real_functions_evaluate_in_simulation() {
    passes(
        r#"
type Positive = Real where self > 0;
facts "arithmetic" {
    let tiny = 0.000000000001;
    let x = 1.5;
    let half = 0.5;
    let high = 0.975;
    let most = 0.8;
    let nine = 9;
}
check always inverse { abs(ln(exp(x)) - x) < tiny }
check always powers { abs(pow(2, half) - sqrt(2)) < tiny && pow(pow(2.0, 2), -half) == half }
check always signs { pow(-x, 2) == x * x && pow(-2.0, 2) == pow(2, 2) }
check always root { sqrt(nine * 1.USD * 1.USD) == sqrt(nine) * 1.USD }
check always tails { abs(normal_cdf(normal_icdf(high)) - high) < tiny }
check always centre { normal_cdf(0) == half && normal_icdf(half) == 0 }
check always floors { floor(exp(1.0)) == 2 && ceil(sqrt(2.USD * 1.USD)) == 2.USD }
check always law { let p: Prob = normal_cdf(1.0); p > most }
check always shape { let shape: Positive = exp(-x); shape > 0 }
"#,
    );
}

#[test]
fn domain_errors_are_numeric() {
    let at = |body: &str| {
        format!(
            "fn x() -> Real {{ sample(\"x\", Uniform01(), now) - 2.0 }}\n\
             let big: Real = guess(1000, \"large\");\nlet half = guess(0.5, \"h\");\nreport r = {body};\n"
        )
    };
    for body in ["ln(x())", "sqrt(x())", "pow(x(), half)", "normal_icdf(x())", "exp(-x() * big)"] {
        assert_eq!(error(&at(body)), "E-NUMERIC", "{body}");
    }
    // The interval proves these before anything runs.
    for body in ["ln(0)", "sqrt(-1)", "pow(-2, 1 / 2)", "normal_icdf(1)", "pow(0, -1)"] {
        assert_eq!(error(&format!("report r = {body};")), "E-NUMERIC", "{body}");
    }
}

#[test]
fn the_calendar_is_proleptic_gregorian() {
    passes(
        r#"
struct Parts { year: Int, month: Int, of_month: Int }
fn parts(d: Date) -> Parts { Parts { year: year(d), month: month(d), of_month: day(d) } }
check exact leap {
    assert_eq(parts(date("2028-02-28") + 1.Days), Parts { year: 2028, month: 2, of_month: 29 })
}
check exact century {
    assert_eq(parts(date("2100-02-28") + 1.Days), Parts { year: 2100, month: 3, of_month: 1 })
}
check exact year_end {
    assert_eq(parts(date("2030-12-31") + 1.Days), Parts { year: 2031, month: 1, of_month: 1 })
}
check exact before_epoch {
    assert_eq(parts(date("1969-12-31")), Parts { year: 1969, month: 12, of_month: 31 })
}
check exact early {
    assert_eq(parts(date("1600-02-29")), Parts { year: 1600, month: 2, of_month: 29 })
}
check exact thursday {
    weekday(date("1970-01-01")) == Thu && weekday(date("1969-12-28")) == Sun
}
check exact tuesday { weekday(date("2030-01-01")) == Tue }
check exact quarter {
    months(date("2030-11-01"), date("2031-01-01"))
        == [date("2030-11-01"), date("2030-12-01"), date("2031-01-01")]
}
check exact inside {
    months(date("1969-12-02"), date("1970-02-28")) == [date("1970-01-01"), date("1970-02-01")]
}
check exact reversed { len(months(date("2030-03-01"), date("2030-01-01"))) == 0 }
"#,
    );
}

#[test]
fn a_month_loop_draws_on_its_own_tick() {
    passes(
        r#"
let odds: Prob = guess(1, "certain");
fn hit(d: Date) -> Bool { sample(d, Bernoulli(odds), d) }
facts "a quarter" { let count = 3; }
fn hits() -> Int {
    fold(months(date("2030-01-01"), date("2030-03-31")), 0, |n, d| {
        if hit(d) { n + 1 } else { n }
    })
}
check exact all { hits() == count }
"#,
    );
}

#[test]
fn locals_may_take_library_names() {
    passes(
        r#"
struct Span { day: Int, len: Int }
fn f(min: Int, sum: Int) -> Int { let exp = 1; let month = Span { day: min, len: sum }; month.day + month.len + exp }
fn round(x: Int) -> Int { x }
check exact shadowed { assert_eq((f(1, 2), round(2)), (4, 2)) }
"#,
    );
}

#[test]
fn unused_entries_are_ignored_only_when_allowed() {
    let source = "data Log: List<Bool>;\nprovide Log = [true];\nreport n = len(Log);";
    let entry = |hook: &str, value: Value| {
        json!({"hook": hook, "schema": "List<Bool>", "standing": "Fact",
            "source_uri": "urn:fixture:x", "synced_at": "2029-12-31T00:00:00Z",
            "max_age_days": null, "n": null, "value": value})
    };
    let used = entry("m.Log", json!([true, false]));
    let spare = entry("other.Log", json!("never read"));
    let run = |data: &[Value], allow_unused_data: bool| {
        let options = Options { allow_unused_data, ..options() };
        respond_run("m.omn", &files(source), &options, data)
    };
    let refused = run(&[used.clone(), spare.clone()], false);
    assert_eq!(refused.diagnostics[0].code.as_str(), "E-DATA");
    let alone = report(&run(std::slice::from_ref(&used), false));
    let allowed = run(&[spare.clone(), used.clone()], true);
    assert_eq!(allowed.exit as u8, 0, "{:#?}", allowed.diagnostics);
    assert_eq!(report(&allowed).data_digest, alone.data_digest);
    for bad in [vec![spare.clone(), spare], vec![json!({"hook": "other.Log"})]] {
        assert_eq!(run(&bad, true).diagnostics[0].code.as_str(), "E-DATA");
    }
}

const ROWS: &str = r#"
facts "a made-up table" { let up = 0.3; let three = 3; }
struct Year { stocks: Prob, bonds: Prob }
let years = fact([Year { stocks: 0.1, bonds: 0.04 }, Year { stocks: 0.4, bonds: 0.02 }, Year { stocks: 0.1, bonds: 0.03 }], "made-up years");
let w = fact(simplex([1 / 2, 1 / 4, 1 / 4]), "made-up weights");
data Log: List<Prob>; provide Log = [0.5, 0.25];
fn year() -> Year { years[sample("year", UniformIndex(years), latent)] }
fn weighted() -> Year { years[sample("weighted", WeightedIndex(years, w), latent)] }
fn seen(i: Int) -> Int { match get(years, i) { Some(_) => 1, None => 0 } }
"#;

#[test]
fn positions_draw_rows_of_a_table() {
    passes(&format!(
        r#"{ROWS}
check exact literal {{ assert_eq(years[1].stocks, 0.4) }}
check exact mean_row {{ assert_eq(expected(year().stocks), 0.2) }}
// Fields of one row stay together: 0.1*0.04, 0.4*0.02 and 0.1*0.03.
check exact joint {{ assert_eq(expected(year().stocks * year().bonds), 0.005) }}
// Two equal rows are two positions.
check exact repeated {{ assert_eq(probability(year().stocks < up), 2 / 3) }}
check exact position {{ assert_eq(probability(sample("year", UniformIndex(years), latent) == 0), 1 / 3) }}
check exact weights {{ assert_eq(expected(weighted().bonds), 0.0325) }}
check exact hook {{ assert_eq(expected(Log[sample("log", UniformIndex(Log), latent)]), 0.375) }}
check exact range {{ assert_eq(expected(Log[sample("log", UniformIndex(Log), latent)]), 0.375) }}
check exact outside {{ assert_eq([seen(-1), seen(0), seen(2), seen(three)], [0, 1, 1, 0]) }}
check estimate close {{ within(expected(year().stocks), 0.2, 0.02) }}
check estimate weighed {{ within(expected(weighted().bonds), 0.0325, 0.001) }}
"#
    ));
}

#[test]
fn positions_are_checked_again_at_run_time() {
    let ask = |data: Value, expr: &str| {
        let source = format!("{ROWS}report r = expected({expr});");
        let data = [json!({"hook": "m.Log", "schema": "List<Prob>", "standing": "Fact",
            "source_uri": "urn:fixture:x", "synced_at": "2029-12-31T00:00:00Z",
            "max_age_days": null, "n": null, "value": data})];
        let response = respond_run("m.omn", &files(&source), &options(), &data);
        response.diagnostics.iter().find(|d| d.is_error()).map(|d| d.code.as_str().to_string())
    };
    let drawn = "Log[sample(\"log\", UniformIndex(Log), latent)]";
    assert_eq!(ask(json!([0.5]), drawn), None);
    assert_eq!(ask(json!([]), drawn).as_deref(), Some("E-NUMERIC"));
    let weighed = "Log[sample(\"log\", WeightedIndex(Log, w), latent)]";
    assert_eq!(ask(json!([0.5, 0.5, 0.5]), weighed), None);
    assert_eq!(ask(json!([0.5]), weighed).as_deref(), Some("E-NUMERIC"));
}

#[test]
fn an_exact_draw_of_a_position_respects_the_leaf_cap() {
    // A thousand positions, drawn twice.
    let source = r#"
let many = months(date("1900-01-01"), date("1999-12-01"));
fn at(k: Int) -> Int { sample(("i", k), UniformIndex(many), latent) }
check exact wide { probability(at(0) == at(1)) >= 0 }
"#;
    let response = respond_test("m.omn", &files(source), &options(), &[]);
    let codes: Vec<&str> = response.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["E-BUDGET"], "{:#?}", response.diagnostics);
}
