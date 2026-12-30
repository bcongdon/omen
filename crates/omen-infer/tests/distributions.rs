//! `Outcome.distribution`: the values that stand out and the quantiles at every hundredth.

use omen_infer::{Options, respond_run};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[track_caller]
fn outcomes(source: &str, worlds: u64) -> Vec<Value> {
    let options = Options {
        as_of: Some("2030-01-01".into()),
        worlds: Some(worlds),
        seed: Some("0".into()),
        ..Options::default()
    };
    let files = BTreeMap::from([("m.omn".to_string(), source.to_string())]);
    let response = respond_run("m.omn", &files, &options, &[]);
    assert_eq!(response.exit as u8, 0, "{:#?}", response.diagnostics);
    response.report.unwrap()["outcomes"].as_array().unwrap().clone()
}

#[track_caller]
fn outcome(source: &str, worlds: u64) -> Value {
    let [only] = outcomes(source, worlds).try_into().unwrap();
    only
}

/// The curve and the atoms as `(value, mass)`.
fn shape(outcome: &Value) -> (Vec<Value>, Vec<(Value, f64)>) {
    let distribution = &outcome["distribution"];
    let atom = |a: &Value| (a["value"].clone(), a["mass"].as_f64().unwrap());
    let cdf = distribution["cdf"].as_array().unwrap().clone();
    assert_eq!(cdf.len(), 101);
    (cdf, distribution["atoms"].as_array().unwrap().iter().map(atom).collect())
}

/// The curve and `quantiles` follow one rule, so they agree where both speak.
#[track_caller]
fn agrees(outcome: &Value) {
    let (cdf, _) = shape(outcome);
    let shared = outcome["quantiles"].as_array().unwrap().iter();
    for q in shared.filter(|q| q["conditional"] == false) {
        let at = (q["p"].as_f64().unwrap() * 100.0).round() as usize;
        assert_eq!(cdf[at], q["value"], "at {at}");
    }
}

const RUIN: &str = r#"
fn ruined() -> Bool { sample("ruin", Bernoulli(guess(0.25, "made up")), latent) }
fn left() -> Real { sample("left", Uniform01(), latent) }
report value = if ruined() { 0 } else { fact(10, "made up") + left() };
"#;

/// A point mass beside a smooth part keeps its place and its share.
#[test]
fn ruin_stands_out_of_a_smooth_law() {
    let value = outcome(RUIN, 4_000);
    agrees(&value);
    let (cdf, atoms) = shape(&value);
    let [(at, mass)] = atoms.as_slice() else { panic!("{atoms:?}") };
    assert_eq!(*at, 0);
    assert!((mass - 0.25).abs() < 0.03, "{mass}");
    let numbers: Vec<f64> = cdf.iter().map(|v| v.as_f64().unwrap()).collect();
    assert!(numbers.is_sorted());
    assert_eq!(numbers.iter().filter(|v| **v == 0.0).count(), (mass * 100.0) as usize + 1);
    assert!(numbers[100] > 10.99 && numbers[100] < 11.0);
}

/// With few worlds each is over a hundredth of the weight, yet none is a repeated value.
#[test]
fn a_few_smooth_worlds_have_no_atoms() {
    assert_eq!(shape(&outcome("report x = sample(\"x\", Uniform01(), latent);", 20)).1, []);
}

#[test]
fn a_constant_is_one_atom() {
    let value = outcome("report x = guess(0.5, \"made up\");", 50);
    let (cdf, atoms) = shape(&value);
    assert_eq!(atoms, [(json!(0.5), 1.0)]);
    assert!(cdf.iter().all(|v| *v == json!(0.5)));
}

/// Worlds still pending come last and leave the end of the curve empty.
#[test]
fn a_bounded_date_stops_at_its_completed_mass() {
    let source = r#"
        fn done(m: Date) -> Bool { sample(("done", m), Bernoulli(guess(0.2, "made up")), m) }
        fn first() -> By<Date, Date> {
            let end = date("2030-04-01");
            by(end, fold(months(now, end), None, |found, m| {
                if found == None && done(m) { Some(m) } else { found }
            }))
        }
        report ready = first();
    "#;
    let value = outcome(source, 2_000);
    agrees(&value);
    let (cdf, atoms) = shape(&value);
    let completed = value["completedMass"].as_f64().unwrap();
    let known = cdf.iter().filter(|v| v.is_string()).count();
    assert_eq!(known, (completed * 100.0).floor() as usize + 1);
    assert!(cdf[known..].iter().all(Value::is_null));
    let days: Vec<&str> = atoms.iter().map(|(day, _)| day.as_str().unwrap()).collect();
    assert_eq!(days, ["2030-01-01", "2030-02-01", "2030-03-01", "2030-04-01"]);
    let held: f64 = atoms.iter().map(|(_, mass)| mass).sum();
    assert!((held - completed).abs() < 1e-9);
}

/// Every action and scenario has its own shape.
#[test]
fn each_action_in_each_scenario_has_a_shape() {
    let source = r#"
        enum Demand { Low, High } enum Act { Wait, Go }
        policy Choose(view: Unit) -> Act { Wait }
        fn won() -> Bool { sample("won", Bernoulli(guess(0.5, "made up")), latent) }
        fn gain() -> Rat {
            let top = match scenario(Demand) { Low => 1, High => fact(3, "made up") };
            match decide @ now Choose(()) { Wait => 0, Go => if won() { top } else { -2 } }
        }
        report best = compare_actions(MinimaxRegret, Choose, gain());
    "#;
    let shapes: Vec<Vec<Value>> = outcomes(source, 1_000)
        .iter()
        .map(|o| shape(o).1.into_iter().map(|(value, _)| value).collect())
        .collect();
    assert_eq!(
        shapes,
        [vec![json!(0)], vec![json!(-2), json!(1)], vec![json!(0)], vec![json!(-2), json!(3)]]
    );
}

/// A law reported whole gives its own masses, whatever the order of its table.
#[test]
fn a_whole_law_is_not_sampled() {
    let table = "report x = Categorical([2, 0, 1], guess(simplex([0.5, 0.3, 0.2]), \"made up\"));";
    let value = outcome(table, 10);
    agrees(&value);
    let (cdf, atoms) = shape(&value);
    assert_eq!(atoms, [(json!(0), 0.3), (json!(1), 0.2), (json!(2), 0.5)]);
    assert_eq!([0, 30, 31, 50, 51].map(|i| &cdf[i]), [0, 0, 1, 1, 2].map(|v| json!(v)).each_ref());

    let value = outcome("report x = Normal(guess(2, \"made up\"), guess(4, \"made up\"));", 10);
    agrees(&value);
    let (cdf, atoms) = shape(&value);
    assert_eq!(atoms, []);
    assert_eq!((&cdf[0], &cdf[50], &cdf[100]), (&Value::Null, &json!(2), &Value::Null));

    let (_, atoms) = shape(&outcome("report x = Poisson(guess(2, \"made up\"));", 10));
    assert_eq!(atoms.len(), 7);
    assert!((atoms[0].1 - (-2.0f64).exp()).abs() < 1e-12);
}

/// A truth value is all in its mean.
#[test]
fn a_boolean_has_no_distribution() {
    let source = "report x = sample(\"x\", Bernoulli(guess(0.5, \"made up\")), latent);";
    assert_eq!(outcome(source, 100)["distribution"], Value::Null);
}
