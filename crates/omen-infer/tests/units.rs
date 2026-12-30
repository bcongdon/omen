//! Declared and scaled units, run end to end against values worked out by hand
//! (ADR 0011).

use omen_diag::Response;
use omen_infer::report::RunReport;
use omen_infer::{Host, Options, Scalar, Soa64, WorldExecutor, respond_run_on, respond_test_on};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const ENERGY: &str = "unit Wh;\nunit kWh = 1000 * Wh;\nunit MWh = 1000 * kWh;\n\
                      unit MW = 1000 * kWh / Hours;\nunit Seat;\nunit EUR;\n";

fn files(source: &str) -> BTreeMap<String, String> {
    BTreeMap::from([("m.omn".to_string(), format!("{ENERGY}{source}"))])
}

fn options() -> Options {
    Options { as_of: Some("2030-01-01".into()), worlds: Some(2_000), ..Options::default() }
}

fn on(executor: &dyn WorldExecutor) -> Host<'_> {
    Host { executor, ..Host::default() }
}

fn report(response: &Response) -> RunReport {
    let shown = format!("{:#?}", response.diagnostics);
    serde_json::from_value(response.report.clone().expect(&shown)).unwrap()
}

/// Every check of the program passes, one world at a time and 64 together.
#[track_caller]
fn passes(source: &str) {
    for host in [on(&Scalar), on(&Soa64)] {
        let response = respond_test_on("m.omn", &files(source), &options(), &[], &host);
        assert_eq!(response.exit as u8, 0, "{:#?}", response.diagnostics);
        assert!(report(&response).checks.iter().all(|c| c.status == "pass"));
    }
}

#[test]
fn conversions_are_exact() {
    passes(
        r#"
facts "arithmetic" {
    let half = 500.kWh; let price = 42.USD / 1.MWh; let full = 500.MWh; let power = 3.MW;
    let two = 2000.kWh; let two_days = 48.Hours; let ninth = 1.kWh / 9;
}
check exact left { assert_eq((1.MWh + half, half + 1.MWh), (1.5.MWh, 1500.kWh)) }
check exact less { assert_eq((1.MWh - half, half - 1.MWh), (0.5.MWh, -500.kWh)) }
check exact cost { assert_eq((full * price, price * half), (21000.USD, 21.USD)) }
check exact power_by_time { assert_eq(power * 2.Hours, 6.MWh) }
check exact ratio { assert_eq((1.MWh / 1.kWh, 1.kWh / 1.MWh), (1000, 0.001)) }
check exact chosen { assert_eq((max(1.MWh, 2.kWh), min(1.MWh, 2.kWh)), (1.MWh, 0.002.MWh)) }
check exact ordered { 1.MWh <= two && 2.MWh == two && two != 1.MWh && 1.kWh < 1.MWh }
check exact written { assert_eq(convert(two, MWh), 2.MWh) }
check exact rates { assert_eq(convert(1.USD / 1.kWh, USD / MWh), 1000.USD / 1.MWh) }
check exact repeating { assert_eq(convert(convert(ninth, MWh), kWh), 1.kWh / 9) }
check exact listed { assert_eq(sum(map([1.MWh, 2.MWh], |e| convert(e, kWh))), 3000.kWh) }
check exact weeks_and_days { assert_eq(2.Weeks + 1.Days, 15.Days) }
check exact hour { assert_eq(1.Hours, 3600.Seconds) }
check exact hours_and_minutes { assert_eq(2.Hours - 1.Minutes, 119.Minutes) }
check exact dates { assert_eq(date("2030-01-01") + convert(two_days, Days), date("2030-01-03")) }
check exact old_names { assert_eq((days(2.Weeks), weeks(convert(two_days, Days))), (14.Days, 2.Weeks / 7)) }
"#,
    );
}

#[test]
fn money_of_any_currency_can_be_taxed() {
    passes(
        r#"
type Gross = PreTax<EUR>;
type Net = AfterTax<EUR>;
facts "made up" { let rate: Prob = 0.25; let pay = 100.Gross; }
check exact net { assert_eq(after_tax(pay, rate), 75.Net) }
reject "E-UNIT" { pay + 1.Net }
"#,
    );
}

#[test]
fn dates_take_whole_days_only() {
    let source = "facts \"x\" { let odd = 36.Hours; }\n\
                  reject \"E-REFINEMENT\" { date(\"2030-01-01\") + convert(odd, Days) }\n";
    passes(source);
}

/// Inputs vary by world here, so nothing folds before the worlds run.
#[test]
fn simulated_quantities_convert_the_same_everywhere() {
    let source = r#"
let price = guess(uniform(40.USD / 1.MWh, 60.USD / 1.MWh), "a range");
let used = guess(uniform(100.kWh, 300.kWh), "a range");
fn small() -> Bool { convert(used, MWh) < guess(200.kWh, "middle") }
fn count() -> kWh { if small() { 1.kWh } else { convert(1.MWh, kWh) } }
report bill = price * used;
report energy = 1.MWh + used;
report both = count() + 1.MWh;
"#;
    let run = |host: Host<'_>| {
        let response = respond_run_on("m.omn", &files(source), &options(), &[], &host);
        assert_eq!(response.exit as u8, 0, "{:#?}", response.diagnostics);
        report(&response)
    };
    let (one, many) = (run(on(&Scalar)), run(on(&Soa64)));
    assert_eq!(serde_json::to_value(&one).unwrap(), serde_json::to_value(&many).unwrap());
    let outcome = |name: &str| {
        let found = one.outcomes.iter().find(|o| o.root == format!("report:m.{name}"));
        serde_json::to_value(found.expect(name)).unwrap()
    };
    for (name, unit, mean, near) in [
        ("bill", "Real*USD", 10.0, 0.2),
        ("energy", "Real*MWh", 1.2, 0.01),
        ("both", "kWh", 1500.5, 40.0),
    ] {
        let outcome = outcome(name);
        assert_eq!(outcome["unit"], unit);
        let found = outcome["mean"].as_f64().unwrap();
        assert!((found - mean).abs() < near, "{name}: {found}");
    }
}

#[test]
fn data_names_declared_units() {
    let source = "data Price: USD/Seat;\ndata Used: List<MWh>;\n\
                  report bill = Price * 2.Seat;\nreport energy = convert(sum(Used), kWh);\n";
    let entry = |hook: &str, schema: &str, value: Value| {
        json!({"hook": format!("m.{hook}"), "schema": schema, "standing": "Fact",
               "source_uri": "urn:fixture:x", "synced_at": "2029-12-31T00:00:00Z",
               "max_age_days": 7, "n": null, "value": value})
    };
    let run = |unit: &str| {
        let data = [
            entry("Price", "USD/Seat", json!({"amount": 12.5, "unit": unit})),
            entry("Used", "List<MWh>", json!([{"amount": 1.5, "unit": "MWh"}])),
        ];
        let data: Vec<_> = data.into_iter().map(|e| serde_json::from_value(e).unwrap()).collect();
        respond_run_on("m.omn", &files(source), &options(), &data, &on(&Soa64))
    };
    let report = report(&run("USD/Seat"));
    let means: Vec<_> = report.outcomes.iter().map(|o| serde_json::to_value(o).unwrap()).collect();
    assert_eq!((&means[0]["mean"], &means[0]["unit"]), (&json!(25.0), &json!("USD")));
    assert_eq!((&means[1]["mean"], &means[1]["unit"]), (&json!(1500.0), &json!("kWh")));
    // The wire format never converts.
    let wrong = run("USD");
    assert_eq!(wrong.diagnostics[0].code.as_str(), "E-DATA");
}

#[test]
fn a_linear_quantity_is_spent_once() {
    passes(
        r#"
linear struct Tank { held: MWh }
linear struct Drawn { out: kWh, rest: Tank }
fn draw(t: Tank, need: kWh) -> Drawn {
    let Tank { held } = t;
    let out = min(need, held);
    Drawn { out: out, rest: Tank { held: held - out } }
}
fn left(t: Tank) -> MWh { let Tank { held } = t; held }
check exact conserved {
    let Drawn { out, rest } = draw(Tank { held: 1.MWh }, fact(400.kWh, "made up"));
    assert_eq((out, left(rest)), (400.kWh, 0.6.MWh))
}
"#,
    );
}
