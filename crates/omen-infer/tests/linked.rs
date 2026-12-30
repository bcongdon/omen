//! Inputs that move together: `GaussianCopula` and `bootstrap_blocks`, against
//! closed forms, enumerations by hand and what they are sugar for.

use omen_infer::{Options, respond_run, respond_test};
use std::collections::BTreeMap;

fn files(source: &str) -> BTreeMap<String, String> {
    BTreeMap::from([("m.omn".to_string(), source.to_string())])
}

fn options(worlds: u64) -> Options {
    Options { as_of: Some("2030-01-01".into()), worlds: Some(worlds), ..Options::default() }
}

#[track_caller]
fn passes(source: &str) {
    let response = respond_test("m.omn", &files(source), &options(20_000), &[]);
    assert_eq!(response.exit as u8, 0, "{:#?}", response.diagnostics);
    let report = response.report.unwrap();
    let checks = report["checks"].as_array().unwrap();
    assert!(checks.iter().all(|c| c["status"] == "pass"), "{checks:#?}");
}

/// The first error of running the program's reports, with its message.
fn error(source: &str) -> Option<(String, String)> {
    let response = respond_run("m.omn", &files(source), &options(200), &[]);
    let found = response.diagnostics.iter().find(|d| d.is_error());
    found.map(|d| (d.code.as_str().to_string(), d.message.clone()))
}

const LINKED: &str = r#"
unit Seat;
facts "invented" {
    let r = 0.6; let mean = 3; let spread = 4; let shape = 2; let rate = 0.5.Seat / 1.Seat;
    let p = 0.3; let slack = 0.03; let half = 1 / 2;
}
fn pair() -> Real {
    let (a, _) = sample("pair", GaussianCopula((Normal(mean, spread), Gamma(shape, rate)), [[1, r], [r, 1]]), latent);
    a
}
fn other() -> Real {
    let (_, b) = sample("pair", GaussianCopula((Normal(mean, spread), Gamma(shape, rate)), [[1, r], [r, 1]]), latent);
    b
}
"#;

#[test]
fn a_copula_keeps_its_margins_and_links_them() {
    passes(&format!(
        r#"{LINKED}
fn normals(k: Int) -> Real {{
    let (a, b, c) = sample("three", GaussianCopula((Normal(0, 1), Normal(0, 1), Normal(0, 1)),
        [[1, r, 0], [r, 1, -half], [0, -half, 1]]), latent);
    if k == 0 {{ a }} else {{ if k == 1 {{ b }} else {{ c }} }}
}}
fn ranks(first: Bool) -> Real {{
    let (a, b) = sample("ranks", GaussianCopula((Uniform01(), Uniform01()), [[1, r], [r, 1]]), latent);
    if first {{ a }} else {{ b }}
}}
fn won(first: Bool) -> Bool {{
    let (a, b) = sample("coins", GaussianCopula((Bernoulli(half), Bernoulli(p)), [[1, r], [r, 1]]), latent);
    if first {{ a }} else {{ b }}
}}
// Margins are those of the laws alone.
check estimate mean_a {{ within(expected(pair()), fact(3, "given"), fact(0.05, "slack")) }}
check estimate var_a {{ within(variance(pair()), fact(4, "given"), fact(0.15, "slack")) }}
check estimate mean_b {{ within(expected(other()), fact(4, "shape / rate"), fact(0.08, "slack")) }}
check estimate var_b {{ within(variance(other()), fact(8, "shape / rate^2"), fact(0.6, "slack")) }}
check estimate coin {{ within(probability(won(false)), p, fact(0.015, "slack")) }}
// Normal margins have the correlations of the matrix, in its order.
check estimate first_two {{ within(correlation(normals(0), normals(1)), r, slack) }}
check estimate last_two {{ within(correlation(normals(1), normals(2)), -half, slack) }}
check estimate ends {{ within(correlation(normals(0), normals(2)), 0, slack) }}
// Ranks correlate at 6 / pi * asin(r / 2).
check estimate by_rank {{ within(correlation(ranks(true), ranks(false)), fact(0.58193, "closed form"), slack) }}
// Two fair signs of normals agree with chance 1/2 + asin(r) / pi, and true goes with true.
fn sign(first: Bool) -> Bool {{ normals(if first {{ 0 }} else {{ 1 }}) > 0 }}
check estimate signs {{ within(probability(sign(true) == sign(false)), fact(0.70483, "closed form"), slack) }}
check estimate true_with_true {{ within(probability(won(true) && won(false)), fact(0.2373, "numeric integral"), fact(0.015, "slack")) }}
"#
    ));
}

/// Without correlation the parts are independent, and one part is the law
/// alone up to the rounding of a normal score and back.
#[test]
fn an_unlinked_part_reads_its_own_uniform() {
    passes(
        r#"
facts "invented" { let tiny = 0.000001; }
check always same {
    let (x, _) = sample("k", GaussianCopula((Uniform01(), Uniform01()), [[1, 0], [0, 1]]), latent);
    let (y, _) = sample("k", GaussianCopula((Uniform01(), Uniform01()), [[1, 0], [0, 1]]), latent);
    x == y
}
check estimate apart {
    within(correlation(
        { let (x, _) = sample("k", GaussianCopula((Uniform01(), Uniform01()), [[1, 0], [0, 1]]), latent); x },
        { let (_, y) = sample("k", GaussianCopula((Uniform01(), Uniform01()), [[1, 0], [0, 1]]), latent); y }),
        0, fact(0.03, "slack"))
}
"#,
    );
}

#[test]
fn a_matrix_that_no_law_has_is_refused() {
    let ask = |matrix: &str| {
        error(&format!(
            r#"facts "invented" {{ let half = 0.5; let most = 0.9; let over = 1.2; }}
fn moved(x: Real) -> Real {{ x + sample("m", Uniform01(), latent) * 0 }}
fn first() -> Real {{ let (a, _, _) = sample("k", GaussianCopula((Normal(0, 1), Normal(0, 1), Normal(0, 1)), {matrix}), latent); a }}
report r = expected(first());"#
        ))
    };
    assert_eq!(ask("[[1, half, 0], [half, 1, 0], [0, 0, 1]]"), None);
    let bad = [
        ("[[1, half], [half, 1]]", "2 rows for 3 laws"),
        ("[[1, half, 0], [0, 1, 0], [0, 0, 1]]", "symmetric"),
        ("[[1, half, 0], [half, half, 0], [0, 0, 1]]", "(2, 2)"),
        ("[[1, 1, 0], [1, 1, 0], [0, 0, 1]]", "positive definite"),
        ("[[1, over, 0], [over, 1, 0], [0, 0, 1]]", "positive definite"),
        ("[[1, most, -most], [most, 1, most], [-most, most, 1]]", "positive definite"),
    ];
    for (matrix, why) in bad {
        // Known before any world runs, and again where only a world knows it.
        let (code, message) = ask(matrix).expect(matrix);
        assert!(code == "E-REFINEMENT" && message.contains(why), "{matrix}: {code} {message}");
        let drawn = matrix.replacen("[[1, ", "[[1, moved(0) + ", 1);
        let (code, _) = ask(&drawn).expect(&drawn);
        assert_eq!(code, "E-NUMERIC", "{drawn}");
    }
}

#[test]
fn a_copula_is_checked_like_other_laws() {
    let with = |body: &str| {
        let source = format!(
            r#"facts "invented" {{ let half = 0.5; let low = 0.2; }}
fn links(r: Rat) -> List<List<Rat>> {{ [[1, r], [r, 1]] }}
{body}"#
        );
        error(&source).map(|(code, _)| code)
    };
    let draw = |key: &str, laws: &str, r: &str| {
        format!(
            "{{ let (a, _) = sample(\"{key}\", GaussianCopula({laws}, links({r})), latent); a }}"
        )
    };
    let normals = "(Normal(0, 1), Normal(0, 1))";
    let sum = |a: String, b: String| with(&format!("report r = expected({a} + {b});"));
    assert_eq!(sum(draw("a", normals, "half"), draw("a", normals, "half")), None);
    // One address holds one joint law.
    let clash = Some("E-KEY".to_string());
    assert_eq!(sum(draw("a", normals, "half"), draw("a", normals, "low")), clash);
    let shifted = "(Normal(0, 1), Normal(1, 1))";
    assert_eq!(sum(draw("a", normals, "half"), draw("a", shifted, "half")), clash);
    let ty = Some("E-TYPE".to_string());
    assert_eq!(
        with("report r = sample(\"a\", GaussianCopula([Normal(0, 1)], [[1]]), latent)[0];"),
        ty
    );
    assert_eq!(
        with(&format!(
            "check exact e {{ assert_eq(expected({}), 0) }}",
            draw("a", normals, "half")
        )),
        ty
    );
}

/// A joint belief is one input per part, and a correlation is a constant like
/// any other.
#[test]
fn joint_beliefs_can_be_worth_learning() {
    let source = r#"
enum Act { Go, Stay }
policy Choose(view: Unit) -> Act { Stay }
let r = guess(0.5, "linked");
fn outcome() -> Real {
    let (gain, noise) = believe("both", GaussianCopula((Normal(0, 1), Normal(0, 1)), [[1, r], [r, 1]]));
    match decide @ now Choose(()) { Go => gain, Stay => noise * 0 }
}
report choice = compare_actions(EU, Choose, outcome());
"#;
    let response = respond_run("m.omn", &files(source), &options(20_000), &[]);
    assert_eq!(response.exit as u8, 0, "{:#?}", response.diagnostics);
    let report = response.report.unwrap();
    let rows = report["leverage"].as_array().unwrap();
    let evpi: Vec<f64> = rows.iter().filter_map(|l| l["evpi"].as_f64()).collect();
    // E[max(Z, 0)] is 0.3989, and a correlated part tells half as much.
    assert_eq!(evpi.len(), 2, "{rows:#?}");
    assert!((evpi[0] - 0.3989).abs() < 0.02 && (evpi[1] - 0.1995).abs() < 0.02, "{evpi:?}");
    let swept = rows.iter().find(|l| !l["sweep"].is_null()).expect("a sweep of the correlation");
    assert_eq!(swept["sweep"]["worlds"], 1000, "{swept:#}");
}

const HISTORY: &str = r#"
struct Month { stocks: Rat, bonds: Rat }
let history = [
    Month { stocks: guess(1, "a"), bonds: fact(0, "a") },
    Month { stocks: guess(2, "b"), bonds: fact(1, "b") },
    Month { stocks: guess(4, "c"), bonds: fact(1, "c") },
    Month { stocks: guess(7, "d"), bonds: fact(2, "d") }];
let long = fact(3, "block"); let two = fact(2, "block"); let five = fact(5, "horizon"); let fourth = fact(4, "position");
data Log: List<Rat>; provide Log = [1, 2, 4, 7];
"#;

#[test]
fn blocks_are_keyed_windows_end_to_end() {
    passes(&format!(
        r#"{HISTORY}
fn path() -> List<Month> {{ bootstrap_blocks("path", history, two, five, latent) }}
fn at(i: Int) -> Month {{ match get(path(), i) {{ Some(m) => m, None => Month {{ stocks: 0, bonds: 0 }} }} }}
fn block(j: Int) -> List<Month> {{ bootstrap_window(("path", j), history, two, latent) }}
check always as_windows {{
    path() == window(concat(concat(block(0), block(1)), block(2)), 0, five)
}}
check exact one_block {{ assert_eq(bootstrap_blocks("w", [1, 2, 0], long, long, latent), [1, 2, 0]) }}
check always length {{ assert_eq(len(path()), 5) }}
// Starts 0, 1 and 2 give (1,2), (2,4) and (4,7). The last block is cut short.
check exact first {{ assert_eq(expected(at(0).stocks), 7 / 3) }}
check exact second {{ assert_eq(expected(at(1).stocks), 13 / 3) }}
check exact last {{ assert_eq(expected(at(fourth).stocks), 7 / 3) }}
check exact within_block {{ assert_eq(expected(at(2).stocks * at(long).stocks), 38 / 3) }}
check exact across_blocks {{ assert_eq(expected(at(1).stocks * at(2).stocks), 13 / 3 * 7 / 3) }}
check exact rows_stay_whole {{ assert_eq(probability(at(2).stocks == 1 && at(2).bonds != 0), 0) }}
// A longer path begins with a shorter one.
check always longer {{ bootstrap_blocks("path", history, two, long, latent) == window(path(), 0, long) }}
check exact from_data {{ assert_eq(expected(sum(bootstrap_blocks("d", Log, two, long, latent))), 7 / 3 * 2 + 13 / 3) }}
"#
    ));
}

#[test]
fn blocks_that_do_not_fit_stop() {
    let ask = |args: &str| {
        let source = format!(
            "{HISTORY}fn n(k: Int) -> Int {{ k }} report r = expected(sum(bootstrap_blocks(\"b\", {args}, latent)));"
        );
        error(&source).map(|(code, _)| code)
    };
    assert_eq!(ask("Log, n(two), n(five)"), None);
    for bad in
        ["Log, n(two), n(1)", "Log, n(0), n(five)", "Log, n(-1), n(five)", "Log, n(five), n(five)"]
    {
        assert_eq!(ask(bad).as_deref(), Some("E-NUMERIC"), "{bad}");
    }
    for bad in ["Log, two, 1", "[1, 2, 0], five, five", "Log, 0, five"] {
        assert_eq!(ask(bad).as_deref(), Some("E-REFINEMENT"), "{bad}");
    }
    // An unmarked size or horizon is a number without a source.
    assert_eq!(ask("Log, 3, five").as_deref(), Some("E-PROVENANCE"));
}
