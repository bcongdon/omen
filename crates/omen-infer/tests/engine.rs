//! What programs do when they run, against results worked out by hand.

use omen_diag::Response;
use omen_infer::report::RunReport;
use omen_infer::{Options, Schedule, respond_run, respond_test, respond_xray, with_schedule};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn files(source: &str) -> BTreeMap<String, String> {
    BTreeMap::from([("m.omn".to_string(), source.to_string())])
}

fn day() -> Options {
    Options { as_of: Some("2030-01-01".into()), ..Options::default() }
}

fn run_with(source: &str, options: &Options, data: &[Value]) -> Response {
    respond_run("m.omn", &files(source), options, data)
}

/// Runs reports that must succeed.
fn run(source: &str) -> (RunReport, Vec<String>) {
    let response = run_with(source, &day(), &[]);
    assert_eq!(response.exit as u8, 0, "{:#?}", response.diagnostics);
    (report(&response), codes(&response))
}

fn report(response: &Response) -> RunReport {
    serde_json::from_value(response.report.clone().unwrap()).unwrap()
}

fn codes(response: &Response) -> Vec<String> {
    response.diagnostics.iter().map(|d| d.code.as_str().to_string()).collect()
}

fn test(source: &str) -> Response {
    // Enough for every tolerance here, and quick to resample.
    let options = Options { worlds: Some(2_000), ..Options::default() };
    respond_test("m.omn", &files(source), &options, &[])
}

/// The status of each check, in order.
fn statuses(response: &Response) -> Vec<String> {
    report(response).checks.into_iter().map(|c| c.status).collect()
}

fn near(actual: f64, expected: f64, tolerance: f64) {
    assert!((actual - expected).abs() <= tolerance, "{actual} is not {expected} ± {tolerance}");
}

// ---- checks ---------------------------------------------------------------

#[test]
fn false_checks_fail_with_evidence() {
    let response = test(
        r#"
fn coin() -> Bool { sample("coin", Bernoulli(guess(0.25, "bias")), now) }
check exact rate { assert_eq(probability(coin()), 1 / 2) }
check exact sure { coin() }
check always heads { coin() }
check possible never { coin() && !coin() }
check estimate far { within(probability(coin()), 0.5, 0.01) }
check estimate edge { within(probability(coin()), 0.26, 0.01) }
check estimate good { within(probability(coin()), 0.25, 0.05) }
check always vacuous { when(coin() && !coin(), coin()) }
"#,
    );
    let expected = ["fail", "fail", "fail", "inconclusive", "fail", "inconclusive", "pass", "fail"];
    assert_eq!(statuses(&response), expected);
    assert_eq!(response.exit as u8, 1);
    let of = |name: &str, code: &str| {
        let root = format!("check:m.{name}");
        let mut all = response.diagnostics.iter();
        all.find(|d| d.context.get("root") == Some(&root) && d.code.as_str() == code)
            .unwrap_or_else(|| panic!("{name} has no {code}"))
    };
    let rate = of("rate", "E-CHECK");
    assert_eq!((&*rate.context["actual"], &*rate.context["expected"]), ("0.25", "0.5"));
    assert!(rate.primary.is_some() && rate.replay.is_some());
    of("never", "W-INCONCLUSIVE");
    of("edge", "W-INCONCLUSIVE");
    of("vacuous", "W-VACUOUS-CHECK");
    let rows = report(&response).checks;
    assert_eq!((rows[1].visits, rows[1].hits, rows[1].violations), (2, 1, 1), "two branches");
    let heads = &rows[2];
    assert_eq!(heads.hits + heads.violations, 2_000);
    near(heads.hits as f64, 500.0, 90.0);
}

#[test]
fn every_stratum_must_pass() {
    let response = test(
        r#"
enum Side { Left, Right }
check exact left { scenario(Side) == Left }
check always both { scenario(Side) == Left || scenario(Side) == Right }
"#,
    );
    assert_eq!(statuses(&response), ["pass", "fail", "pass", "pass"]);
    let strata: Vec<_> = report(&response).checks.into_iter().map(|c| c.stratum).collect();
    assert_eq!(strata[..2], [vec!["Side=Left".to_string()], vec!["Side=Right".to_string()]]);
}

const FLAKY: &str = r#"
let faces = guess(6, "a die");
fn roll() -> Int { sample("roll", UniformInt(1, faces), now) }
check always low { roll() < faces }
check possible top { roll() == faces }
check exact chance { assert_eq(probability(roll() == faces), 1 / 7) }
"#;

fn replay(source: &str, token: &str, options: Options) -> Response {
    let options = Options { replay: Some(token.into()), ..options };
    respond_test("m.omn", &files(source), &options, &[])
}

#[test]
fn tokens_reproduce_failures_and_witnesses() {
    let options = Options { seed: Some("9".into()), worlds: Some(300), ..Options::default() };
    let first = respond_test("m.omn", &files(FLAKY), &options, &[]);
    let rows = report(&first).checks;
    for (row, exit, visits) in [(&rows[0], 1, 1), (&rows[1], 0, 1), (&rows[2], 1, 1)] {
        let token = row.replay.as_deref().unwrap();
        let again = replay(FLAKY, token, Options::default());
        assert_eq!(again.exit as u8, exit, "{:#?}", again.diagnostics);
        let own = report(&again);
        assert_eq!((own.seed.as_deref(), own.worlds), (Some("9"), 300));
        let [only] = own.checks.as_slice() else { panic!("one row") };
        assert_eq!((&only.root, &only.status, only.visits), (&row.root, &row.status, visits));
        assert_eq!(only.replay, row.replay, "the same result has the same token");
    }
}

#[test]
fn replays_refuse_drift() {
    let token = report(&test(FLAKY)).checks[0].replay.clone().unwrap();
    let field = |response: Response| {
        assert_eq!((codes(&response), response.exit as u8), (vec!["E-REPLAY".to_string()], 2));
        response.diagnostics[0].context["field"].clone()
    };
    let changed = FLAKY.replace("guess(6,", "guess(7,");
    assert_eq!(field(replay(&changed, &token, Options::default())), "modelDigest");
    let other = Options { seed: Some("1".into()), ..Options::default() };
    assert_eq!(field(replay(FLAKY, &token, other)), "seed");
    assert_eq!(field(replay(FLAKY, "om0_AAAA", Options::default())), "token");
}

#[test]
fn keys_name_one_draw() {
    let response = test(
        r#"
fn draw(p: Prob) -> Bool { sample("same", Bernoulli(p), now) }
check always clash { draw(guess(0.2, "a")) || !draw(guess(0.8, "b")) }
"#,
    );
    let clash = &response.diagnostics[0];
    assert_eq!(clash.code.as_str(), "E-KEY");
    assert_eq!(clash.context["root"], "check:m.clash");
    assert_eq!(statuses(&response), ["fail"]);
}

#[test]
fn short_circuits_skip_the_right_operand() {
    // A literal zero divisor never compiles, so this one comes from data.
    let response = test(
        r#"
data Zero: Rat;
provide Zero = 0;
check exact and { !(false && (1 / Zero == 0)) }
check exact or { true || (1 / Zero == 0) }
check always sampled { !(false && (1 / Zero == 0)) }
"#,
    );
    assert_eq!(statuses(&response), ["pass", "pass", "pass"], "{:#?}", response.diagnostics);
    let reached =
        test("data Zero: Rat; provide Zero = 0; check exact reached { true && (1 / Zero == 0) }");
    assert!(codes(&reached).contains(&"E-NUMERIC".to_string()), "{:#?}", reached.diagnostics);
}

#[test]
fn exact_checks_have_a_budget() {
    let response = test(
        r#"
let sides = guess(300, "two large dice");
fn roll(key: String) -> Int { sample(key, UniformInt(1, sides), now) }
check exact many { roll("a") + roll("b") > 0 }
"#,
    );
    assert_eq!(codes(&response), ["E-BUDGET"]);
    assert_eq!(response.diagnostics[0].context["limit"], "65536");
}

#[test]
fn guards_and_data_come_first() {
    let source = r#"
require now <= date("2030-01-01");
data Log: List<Bool>;
provide Log = [true];
fn learned() -> Dist<Prob> {
    let prior = Beta(guess(1, "a"), guess(1, "b"));
    update prior from Log using Bernoulli
}
report share = mean(learned());
"#;
    let late = Options { as_of: Some("2030-01-02".into()), ..Options::default() };
    let response = run_with(source, &late, &[]);
    assert_eq!((codes(&response), response.exit as u8), (vec!["E-DATA".to_string()], 2));
    near(run(source).0.outcomes[0].mean.unwrap(), 2.0 / 3.0, 1e-12);
    let entry = json!({"hook": "m.Log", "schema": "List<Bool>", "standing": "Fact",
        "source_uri": "urn:fixture:x", "synced_at": "2029-12-31T00:00:00Z",
        "max_age_days": null, "n": null, "value": [false, false]});
    let supplied = report(&run_with(source, &day(), &[entry]));
    near(supplied.outcomes[0].mean.unwrap(), 0.25, 1e-12);
    assert_eq!(supplied.sources[0].source_uri.as_deref(), Some("urn:fixture:x"));
    assert_ne!(supplied.data_digest, run(source).0.data_digest);
}

// ---- decision theories ----------------------------------------------------

/// Predictor accuracy is a parameter. The act happens only after a rescue.
const HITCHHIKER: &str =
    include_str!("../../../tests/decision-theory/08_imp_and_transparent_newcomb.omn");

#[test]
fn evidential_ranking_needs_support() {
    let exact = format!(
        "{HITCHHIKER}\ncheck exact lost {{ best(under(EDT, EU, Settle, ride(1))) == [Pay] }}\n"
    );
    let response = test(&exact);
    let error = response.diagnostics.iter().find(|d| d.code.as_str() == "E-SUPPORT").unwrap();
    assert_eq!((&*error.context["policy"], &*error.context["support"]), ("Refuse", "impossible"));
    assert_eq!(statuses(&response).last().unwrap(), "fail");

    let sampled = format!("{HITCHHIKER}\nreport lost = under(EDT, EU, Settle, ride(1));\n");
    let (report, codes) = run(&sampled);
    assert!(codes.contains(&"W-INCONCLUSIVE".to_string()));
    let ranking = report.rankings.iter().find(|r| r.root.ends_with(".lost")).unwrap();
    assert!(ranking.best.is_empty(), "nothing is certified");
    let refuse = |o: &&omen_infer::report::Outcome| {
        o.root == ranking.root && o.policy.as_deref() == Some("Refuse")
    };
    assert_eq!(report.outcomes.iter().find(refuse).unwrap().mean, None);
}

#[test]
fn sampled_theories_agree_with_exact_ones() {
    let source = format!(
        "{HITCHHIKER}
report causal = under(CDT, EU, Take, open_boxes());
report evidence = under(EDT, EU, Take, open_boxes());
report functional = under(FDT, EU, Take, open_boxes());
"
    );
    let (report, _) = run(&source);
    for (ranking, expected) in report.rankings.iter().zip([501_000.0, 501_000.0, 990_010.0]) {
        let top = ranking.scores.iter().find(|s| s.policy == ranking.best[0]).unwrap();
        near(top.score.unwrap(), expected, 20_000.0);
    }
    let methods: Vec<_> = report.deltas.iter().map(|d| (&*d.root, d.win.is_some())).collect();
    assert!(methods.contains(&("report:m.causal", true)));
    assert!(methods.contains(&("report:m.evidence", false)), "conditioning breaks the pairs");
}

#[test]
fn compared_actions_still_name_the_theory() {
    let (report, _) = run(r#"
policy Go(view: Unit) -> Bool { false }
fn win() -> Rat {
    let up = sample("state", Bernoulli(guess(0.75, "rate")), latent);
    if decide @ now Go(()) { if up { 1 } else { -1 } } else { 0 }
}
report plain = compare_actions(EU, Go, win());
report named = under(CDT, EU, Go, win());
"#);
    let [plain, named] = report.rankings.as_slice() else { panic!("two rankings") };
    assert_eq!((&*plain.theory, &*plain.rule), ("CDT", "EU"));
    assert_eq!((&plain.best, &plain.scores), (&named.best, &named.scores));
    assert_eq!(plain.best, ["true"]);
    let [delta, _] = report.deltas.as_slice() else { panic!("two contrasts") };
    near(delta.mean.unwrap(), 0.5, 0.05);
    near(delta.win.unwrap(), 0.75, 0.03);
    near(delta.se.unwrap(), 0.75f64.sqrt() / 100.0, 1e-3);
}

#[test]
fn tail_risk_splits_the_atom_at_its_edge() {
    let source = r#"
policy Go(view: Unit) -> Bool { false }
fn win() -> Rat {
    let up = sample("state", Bernoulli(guess(3 / 4, "rate")), latent);
    if decide @ now Go(()) { if up { 8 } else { 0 } } else { 3 }
}
check exact half { assert_eq(value(compare_actions(CVaR(guess(1 / 2, "x")), Go, win())), 4) }
check exact fifth { assert_eq(value(compare_actions(CVaR(guess(1 / 5, "x")), Go, win())), 3) }
check exact whole { assert_eq(value(compare_actions(CVaR(1), Go, win())), 6) }
"#
    .replace("{ 8 }", "{ fact(8, \"prize\") }")
    .replace("{ 3 }", "{ fact(3, \"sure\") }");
    assert_eq!(statuses(&test(&source)), ["pass"; 3], "{:#?}", test(&source).diagnostics);
}

// ---- evidence -------------------------------------------------------------

#[test]
fn only_likelihoods_give_evidence() {
    let model = |factor: &str| {
        format!(
            r#"
fn rain() -> Bool {{ sample("rain", Bernoulli(guess(0.25, "climate")), latent) }}
fn wet() -> Bool {{ rain() || sample("sprinkler", Bernoulli(guess(0.5, "habit")), latent) }}
fn posterior() -> Bool {{
    let seen = {factor};
    let _ = seen;
    rain()
}}
report chance = posterior();
"#
        )
    };
    // P(wet) = 1 - 3/4 * 1/2 = 5/8, and P(rain | wet) = 2/5.
    let (event, _) = run(&model("observe(wet())"));
    let row = &event.inference[0];
    near(event.outcomes[0].mean.unwrap(), 0.4, 0.02);
    near(row.log_evidence.unwrap(), (5.0f64 / 8.0).ln(), 0.02);
    assert_eq!(row.log_normalizer, None);
    near(row.survival.unwrap(), 0.625, 0.02);
    near(row.ess.unwrap(), 6250.0, 200.0);

    // A score has an arbitrary scale. It may reweigh worlds but never counts
    // as evidence, or a model could buy itself any amount.
    let score = |high: &str| {
        model(&format!("observe(if wet() {{ guess({high}, \"score\") }} else {{ 0 }})"))
    };
    let (one, _) = run(&score("3"));
    let (ten, _) = run(&score("3000"));
    for report in [&one, &ten] {
        assert_eq!(report.inference[0].log_evidence, None);
        near(report.outcomes[0].mean.unwrap(), 0.4, 0.02);
    }
    let gap = ten.inference[0].log_normalizer.unwrap() - one.inference[0].log_normalizer.unwrap();
    near(gap, 1000f64.ln(), 1e-9);
}

#[test]
fn thin_and_surprising_evidence_warns() {
    let (_, thin) = run(r#"
fn hit() -> Bool { sample("hit", Bernoulli(guess(1 / 2000, "rare")), latent) }
fn seen() -> Rat {
    let _ = observe(hit());
    if hit() { 1 } else { 0 }
}
report rare = seen();
"#);
    assert_eq!(thin, ["W-LOW-ESS", "W-SURPRISE"]);
    let response = run_with(
        r#"
fn seen() -> Rat {
    let _ = observe(false);
    1
}
report none = seen();
"#,
        &day(),
        &[],
    );
    assert_eq!(codes(&response), ["E-SUPPORT"]);
}

#[test]
fn particles_match_the_conjugate_answer() {
    let model = |prior: &str| {
        format!(
            r#"
data Log: List<Bool>;
provide Log = [true, true, false, true, true, true, false, true];
fn learned() -> Dist<Prob> {{
    let prior = {prior};
    update prior from Log using Bernoulli
}}
report rate = learned();
"#
        )
    };
    let (closed, _) = run(&model(r#"Beta(guess(1, "flat"), guess(1, "flat"))"#));
    let (sampled, _) = run(&model("Uniform01()"));
    let (a, b) = (&closed.outcomes[0], &sampled.outcomes[0]);
    near(a.mean.unwrap(), 0.7, 1e-12);
    near(b.mean.unwrap(), 0.7, 0.01);
    for (x, y) in a.quantiles.iter().zip(&b.quantiles) {
        near(y.value.as_f64().unwrap(), x.value.as_f64().unwrap(), 0.02);
    }
    let (x, y) = (&closed.inference[0], &sampled.inference[0]);
    assert_eq!((&*x.method, x.particles), ("conjugate", 0));
    assert!(y.particles > 0 && y.ess.unwrap() > 100.0);
    // B(7, 3) / B(1, 1) = 6! 2! / 9!
    near(x.log_evidence.unwrap(), (1.0f64 / 252.0).ln(), 1e-9);
    near(y.log_evidence.unwrap(), (1.0f64 / 252.0).ln(), 0.05);
}

#[test]
fn evidence_stays_in_its_stratum() {
    let (report, _) = run(r#"
enum Coin { Fair, Loaded }
fn toss(key: String) -> Bool {
    let p = match scenario(Coin) {
        Fair => guess(0.5, "fair"),
        Loaded => guess(0.9, "loaded")
    };
    sample(key, Bernoulli(p), latent)
}
fn both() -> Bool {
    let _ = observe(toss("first"));
    toss("second")
}
report next = by_scenario(Coin, both());
"#);
    let [fair, loaded] = report.outcomes.as_slice() else { panic!("two strata") };
    assert_eq!(
        (&fair.stratum[0], &loaded.stratum[0]),
        (&"Coin=Fair".into(), &"Coin=Loaded".into())
    );
    near(fair.mean.unwrap(), 0.5, 0.03);
    near(loaded.mean.unwrap(), 0.9, 0.02);
    let survival: Vec<f64> = report.inference.iter().map(|i| i.survival.unwrap()).collect();
    near(survival[0], 0.5, 0.02);
    near(survival[1], 0.9, 0.02);
}

#[test]
fn priors_mix_scenarios_once_per_world() {
    let response = test(
        r#"
enum Side { Left, Right }
fn left() -> Bool { scenario(Side) == Left }
check exact mixed {
    assert_eq(
        probability(assume_prior(Side, guess(simplex([1 / 4, 3 / 4]), "split"), left() == left())),
        1
    )
}
check exact share {
    assert_eq(
        probability(assume_prior(Side, guess(simplex([1 / 4, 3 / 4]), "split"), left())),
        0.25
    )
}
"#,
    );
    assert_eq!(statuses(&response), ["pass", "pass"], "{:#?}", response.diagnostics);
}

// ---- outcomes -------------------------------------------------------------

#[test]
fn censored_results_keep_their_mass() {
    let (report, codes) = run(r#"
let horizon = date("2030-01-10");
fn finish() -> By<Date, Date> {
    by(horizon, Some(now + sample("wait", UniformInt(1, guess(20, "queue")), now) * 1.Days))
}
report done = finish();
"#);
    assert_eq!(codes, ["W-NONTERMINATION"]);
    let done = &report.outcomes[0];
    near(done.completed_mass.unwrap(), 0.45, 0.02);
    near(done.completed_mass.unwrap() + done.pending.unwrap(), 1.0, 1e-12);
    assert_eq!((done.mean, done.horizon.as_deref()), (None, Some("2030-01-10")));
    let at = |p: f64, conditional: bool| {
        let found = done.quantiles.iter().find(|q| q.p == p && q.conditional == conditional);
        found.map(|q| (q.value.clone(), q.pending)).unwrap()
    };
    assert_eq!(at(0.5, false), (Value::Null, true), "the median world is still pending");
    assert_eq!(at(0.5, true), (json!("2030-01-06"), false));
}

#[test]
fn aggregates_have_bootstrap_errors() {
    let (report, _) = run(r#"
fn coin() -> Bool { sample("coin", Bernoulli(guess(0.5, "fair")), now) }
report rate = probability(coin());
report coin_law = coin();
report fixed = fact(3.USD, "price");
"#);
    let [rate, law, fixed] = report.outcomes.as_slice() else { panic!("three outcomes") };
    near(rate.se.unwrap(), 0.005, 0.001);
    near(law.se.unwrap(), 0.005, 1e-4);
    assert_eq!(rate.mean, law.mean, "one address is one draw across reports");
    assert_eq!((fixed.mean, fixed.se, &*fixed.unit), (Some(3.0), Some(0.0), "USD"));
}

#[test]
fn runs_are_reproducible_and_seeded() {
    let source = r#"
fn walk() -> Real { ar1("w", now, now + 30.Days, guess(0.8, "rho")) }
report end = walk();
"#
    .replace("30.Days", "guess(30.Days, \"span\")");
    let text = |seed: &str| {
        run_with(&source, &Options { seed: Some(seed.into()), ..day() }, &[]).to_json()
    };
    assert_eq!(text("4"), text("4"));
    assert_ne!(text("4"), text("5"));
    let (report, _) = run(&source);
    near(report.outcomes[0].mean.unwrap(), 0.0, 0.04);
}

#[test]
fn processes_have_their_declared_correlation() {
    let response = test(
        r#"
let rho = guess(0.6, "persistence");
stochastic fn at(day: Date) -> Real { ar1("w", now, day, rho) }
check estimate two_days {
    within(correlation(at(date("2030-01-05")), at(date("2030-01-07"))), 0.36, 0.1)
}
fn above(p: Real) -> Bool { at(date("2030-01-05")) < p }
check estimate rising {
    monotone_increasing([-1, 0, 1], |p| probability(above(p)))
}
check estimate falling {
    monotone_increasing([-1, 0, 1], |p| 1 - probability(above(p)))
}
"#,
    );
    assert_eq!(statuses(&response), ["pass", "pass", "fail"], "{:#?}", response.diagnostics);
}

// ---- analysis -------------------------------------------------------------

const RESEARCH: &str = r#"
fn good() -> Prob { believe("quality", Beta(guess(2, "a"), guess(2, "b"))) }
fn noise() -> Prob { believe("noise", Beta(guess(3, "a"), guess(3, "b"))) }
let bar = preference(0.55, "how picky");
policy Buy(view: Unit) -> Bool { false }
fn gain() -> Real {
    let bought = decide @ now Buy(());
    let chatter = sample("chatter", Bernoulli(noise()), latent);
    let quality = good();
    if bought { quality - bar } else { if chatter { 0 } else { 0 } }
}
report choice = compare_actions(EU, Buy, gain());
"#;

#[test]
fn leverage_separates_what_to_learn_from_what_to_decide() {
    let (report, _) = run(RESEARCH);
    let row = |part: &str| {
        let mut all = report.leverage.iter();
        all.find(|l| l.source.contains(part)).unwrap_or_else(|| panic!("no {part}"))
    };
    // E[max(0, q - 0.55)] for q ~ Beta(2, 2), against zero for never buying.
    let bar: f64 = 0.55;
    let above = |q: f64| 2.0 * q.powi(3) - 1.5 * q.powi(4) - bar * (3.0 * q * q - 2.0 * q.powi(3));
    let evpi = above(1.0) - above(bar);
    let quality = row("good");
    near(quality.evpi.unwrap(), evpi, 0.006);
    assert_eq!((&*quality.action, quality.rank), ("Research", Some(1)));
    assert!(quality.lower.unwrap() > 0.0 && quality.upper.unwrap() > evpi - 0.004);
    let noise = row("noise");
    assert_eq!((&*noise.action, noise.rank), ("Ignore", None));
    let bar = row("bar");
    assert_eq!((&*bar.action, bar.evpi), ("Reflect", None), "a preference has no EVPI");
    let [flip] = bar.flips.as_slice() else { panic!("one flip: {:?}", bar.flips) };
    assert_eq!((&*flip.a, &*flip.b), ("false", "true"));
    assert!(flip.lo <= 0.51 && 0.49 <= flip.hi, "{flip:?}");
}

/// The row of an input that must have a value, and checks its interval.
fn worth(report: &RunReport, part: &str) -> (f64, f64, String) {
    let row = report.leverage.iter().find(|l| l.source.contains(part)).unwrap();
    let (evpi, lower, upper) = (row.evpi.unwrap(), row.lower.unwrap(), row.upper.unwrap());
    assert!(lower <= evpi + 1e-9 && evpi <= upper + 1e-9, "{evpi} in [{lower}, {upper}]");
    (evpi, upper, row.action.clone())
}

/// `Y = max(0, q - 1/2)` with the input and 0 without it. The worst 0.8 of `Y`
/// is half a unit of zeros and `q` from 1/2 to 0.8.
#[test]
fn a_tail_values_an_input_by_the_tail_of_the_whole_plan() {
    let source = r#"
let half = fact(0.5, "made up");
fn good() -> Prob { believe("quality", Beta(guess(1, "a"), guess(1, "b"))) }
fn noise() -> Prob { believe("noise", Beta(guess(1, "a"), guess(1, "b"))) }
policy Buy(view: Unit) -> Bool { false }
fn gain() -> Real {
    let chatter = sample("chatter", Bernoulli(noise()), latent);
    if decide @ now Buy(()) { good() - half } else { if chatter { 0 } else { 0 } }
}
report choice = compare_actions(CVaR(fact(0.8, "made up")), Buy, gain());
report worst = compare_actions(CVaR(fact(0.4, "made up")), Buy, gain());
"#;
    let (report, _) = run(source);
    let of = |root: &str| RunReport {
        leverage: report.leverage.iter().filter(|l| l.root.ends_with(root)).cloned().collect(),
        ..report.clone()
    };
    let (evpi, _, action) = worth(&of("choice"), "good");
    near(evpi, 0.3 * 0.3 / 2.0 / 0.8, 0.004);
    assert_eq!(action, "Research");
    let (evpi, _, action) = worth(&of("choice"), "noise");
    near(evpi, 0.0, 0.002);
    assert_eq!(action, "Ignore");
    // Half the worlds stay at zero whatever is learned.
    near(worth(&of("worst"), "good").0, 0.0, 0.002);
}

/// Buying gains `q - 0.2` when calm and `q - 0.8` when wild. An even coin has
/// regret 0.15, and buying above 1/2 has 0.025.
#[test]
fn regret_values_an_input_against_the_best_coin() {
    let source = r#"
enum Mood { Calm, Wild }
let low = fact(0.2, "made up");
let high = fact(0.8, "made up");
fn good() -> Prob { believe("quality", Beta(guess(1, "a"), guess(1, "b"))) }
fn noise() -> Prob { believe("noise", Beta(guess(1, "a"), guess(1, "b"))) }
policy Buy(view: Unit) -> Bool { false }
fn gain() -> Real {
    let chatter = sample("chatter", Bernoulli(noise()), latent);
    let bar = if scenario(Mood) == Calm { low } else { high };
    if decide @ now Buy(()) { good() - bar } else { if chatter { 0 } else { 0 } }
}
report choice = compare_actions(MinimaxRegret, Buy, gain());
"#;
    let (report, _) = run(source);
    let (evpi, _, action) = worth(&report, "good");
    near(evpi, 0.125, 0.006);
    assert_eq!(action, "Research");
    let (evpi, upper, _) = worth(&report, "noise");
    near(evpi, 0.0, 0.004);
    assert!(upper < 0.02, "a coin is worth nothing: {upper}");
}

#[test]
fn the_worst_scenario_and_admissibility_get_no_information_value() {
    let source = RESEARCH.replace("compare_actions(EU,", "compare_actions(Maximin,");
    let (report, _) = run(&source);
    assert!(report.leverage.iter().all(|l| l.evpi.is_none() && l.rank.is_none()));
}

#[test]
fn variance_is_attributed_to_its_source() {
    let (report, _) = run(r#"
let big = guess(uniform(0.USD, 12.USD), "wide");
let small = guess(uniform(0.USD, 1.USD), "narrow");
report total = big + small;
"#);
    near(report.outcomes[0].mean.unwrap(), 6.5, 0.15);
    let of = |name: &str| {
        report.variance.iter().find(|v| v.group == name).and_then(|v| v.estimate).unwrap()
    };
    near(of("m.big"), 12.0, 0.4);
    near(of("m.small"), 1.0 / 12.0, 0.1);
}

/// Summaries of a graph's nodes of one kind.
fn summaries(source: &str, kind: &str) -> Vec<Value> {
    let response = respond_xray("m.omn", &files(source), &day(), &[]);
    assert_eq!(response.exit as u8, 0, "{:#?}", response.diagnostics);
    let graph = response.graph.unwrap();
    let nodes = graph["nodes"].as_array().unwrap().iter().filter(|n| n["kind"] == kind);
    nodes.map(|n| n["summary"].clone()).collect()
}

#[test]
fn a_draw_read_again_counts_once_in_a_graph() {
    // Waiting goes on for all ten days in the worlds with a shortage or much
    // noise, so they read both draws most. By reads the means would be far off.
    let source = r#"
let start = date("2030-01-07");
let days = weekdays(start, date("2030-01-16"), [Mon, Tue, Wed, Thu, Fri, Sat, Sun]);
fn short() -> Bool { believe("crews", Bernoulli(guess(0.25, "rate"))) }
fn noise() -> Real { ar1("noise", start, start, guess(0.5, "persistence")) }
fn stuck() -> Bool { short() || noise() > 1 }
report waited = fold(days, None, |found, day| if found == None && !stuck() { Some(day) } else { found }) == None;
"#;
    let believe = &summaries(source, "believe")[0];
    assert_eq!(believe["count"], 10_000);
    near(believe["mean"].as_f64().unwrap(), 0.25, 0.015);
    near(believe["variance"].as_f64().unwrap(), 0.1875, 0.01);
    let kinds = summaries(source, "sample");
    let noise = &kinds[0];
    near(noise["mean"].as_f64().unwrap(), 0.0, 0.03);
    near(noise["variance"].as_f64().unwrap(), 1.0, 0.04);
}

#[test]
fn draws_with_keys_of_their_own_all_count_in_a_graph() {
    // Tries until the first success. Each try is a draw, so the pooled rate is
    // the law's, while a mean of world means would be 0.46.
    let source = r#"
let turns = fact([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20], "count");
fn hit(n: Int) -> Bool { sample(n, Bernoulli(guess(0.25, "rate")), latent) }
report tries = fold(turns, 0,
    |done, n| if done > 0 { done } else if hit(n) || hit(n) { n } else { 0 });
"#;
    let sample = &summaries(source, "sample")[0];
    let count = sample["count"].as_f64().unwrap();
    near(count, 40_000.0, 1_200.0);
    near(sample["mean"].as_f64().unwrap(), 0.25, 0.01);
}

#[test]
fn weighted_graphs_carry_simulated_values() {
    let source = r#"
fn rate() -> Prob { believe("rate", Beta(guess(2, "a"), guess(2, "b"))) }
fn event() -> Bool { sample("event", Bernoulli(rate()), latent) }
report happens = event();
"#;
    let response = respond_xray("m.omn", &files(source), &day(), &[]);
    let graph = response.graph.unwrap();
    assert_eq!((&graph["worlds"], &graph["seed"]), (&json!(10_000), &json!("0")));
    let node = |kind: &str| {
        graph["nodes"].as_array().unwrap().iter().find(|n| n["kind"] == kind).unwrap().clone()
    };
    let (believe, sample, root) = (node("believe"), node("sample"), node("report"));
    near(believe["summary"]["variance"].as_f64().unwrap(), 0.05, 0.003);
    near(sample["summary"]["mean"].as_f64().unwrap(), 0.5, 0.02);
    assert_eq!(root["summary"]["mean"], sample["summary"]["mean"]);
    let edges = graph["edges"].as_array().unwrap();
    let edge = |from: &Value, to: &Value| {
        edges.iter().find(|e| e["from"] == from["id"] && e["to"] == to["id"]).unwrap()
    };
    // Var(E[event | rate]) is the variance of the rate.
    near(edge(&believe, &sample)["variance"].as_f64().unwrap(), 0.05, 0.01);
    near(edge(&sample, &root)["variance"].as_f64().unwrap(), 0.25, 0.01);
    assert!(edge(&believe, &sample)["method"].is_string());
    let still = respond_xray("m.omn", &files(source), &Options::default(), &[]).graph.unwrap();
    assert_eq!((&still["worlds"], &still["asOf"]), (&json!(0), &Value::Null));
}

// ---- addresses, strata and budgets ------------------------------------------

#[test]
fn a_certain_sensor_still_records_its_release() {
    let response = test(
        r#"
sensor tell(x: Bool) -> Bool because "a posted notice" { Bernoulli(if x { 1 } else { 0 }) }
fn read(day: Date) -> Bool { measure(tell, "notice", true, day) }
check exact clash { read(date("2030-01-02")) && read(date("2030-01-03")) }
check exact fine { read(date("2030-01-02")) && read(date("2030-01-02")) }
"#,
    );
    assert_eq!(statuses(&response), ["fail", "pass"], "{:#?}", response.diagnostics);
    assert!(codes(&response).contains(&"E-KEY".to_string()), "{:#?}", response.diagnostics);
}

/// Cells once hashed to `member + 1` in base 31, so (0, 31) and (1, 0) met.
#[test]
fn scenario_cells_never_collide() {
    let members: Vec<String> = (0..32).map(|i| format!("M{i}")).collect();
    let arms = |wanted: usize| {
        let arm = |i: usize| format!("M{i} => {}", i == wanted);
        (0..32).map(arm).collect::<Vec<_>>().join(", ")
    };
    let source = format!(
        r#"
enum Pair {{ First, Second }}
enum Wide {{ {} }}
fn draw() -> Bool {{
    let first = match scenario(Pair) {{ First => true, Second => false }};
    let last = match scenario(Wide) {{ {} }};
    let zeroth = match scenario(Wide) {{ {} }};
    let p = if first {{
        if last {{ guess(0.2, "a") }} else {{ guess(0.5, "b") }}
    }} else {{
        if zeroth {{ guess(0.8, "c") }} else {{ guess(0.5, "b") }}
    }};
    sample("same", Bernoulli(p), now)
}}
report all = by_scenario(Pair, by_scenario(Wide, draw()));
"#,
        members.join(", "),
        arms(31),
        arms(0)
    );
    let options = Options { worlds: Some(10), ..day() };
    let response = run_with(&source, &options, &[]);
    assert_eq!(response.exit as u8, 0, "{:#?}", response.diagnostics);
}

#[test]
fn a_revisited_cell_still_sees_its_conflict() {
    let response = test(
        r#"
enum Side { Left, Right }
fn draw(p: Prob) -> Bool { sample("same", Bernoulli(p), now) }
fn low() -> Prob {
    match scenario(Side) { Left => guess(0.2, "l"), Right => guess(0.4, "r") }
}
check possible clash {
    let _ = by_scenario(Side, draw(low()));
    let _ = by_scenario(Side, draw(guess(0.7, "after")));
    true
}
"#,
    );
    assert_eq!(codes(&response)[0], "E-KEY", "{:#?}", response.diagnostics);
}

#[test]
fn scores_in_one_stratum_leave_the_others_as_evidence() {
    let (report, _) = run(r#"
enum Kind { Scored, Seen }
fn wet() -> Bool { sample("wet", Bernoulli(guess(0.5, "habit")), latent) }
fn look() -> Bool {
    let _ = match scenario(Kind) { Scored => observe(guess(3, "score")), Seen => observe(wet()) };
    wet()
}
report seen = by_scenario(Kind, look());
"#);
    let [scored, seen] = report.inference.as_slice() else { panic!("{:?}", report.inference) };
    assert_eq!((scored.log_evidence, seen.log_normalizer), (None, None));
    near(seen.log_evidence.unwrap(), 0.5f64.ln(), 0.02);
}

#[test]
fn the_leaf_budget_covers_all_cells_of_a_root() {
    let response = test(
        r#"
enum Side { Left, Right }
let sides = guess(40000, "a big die");
check exact both {
    let _ = scenario(Side);
    sample("roll", UniformInt(1, sides), now) > 0
}
"#,
    );
    assert_eq!(codes(&response), ["E-BUDGET"], "{:#?}", response.diagnostics);
}

#[test]
fn every_distinct_fit_is_reported_in_its_stratum() {
    let (report, _) = run(r#"
enum Camp { A, B }
data Log: List<Bool>;
provide Log = [true, false, true];
fn rate() -> Prob {
    let prior = match scenario(Camp) {
        A => Beta(guess(1, "a"), guess(1, "b")),
        B => Beta(guess(2, "c"), guess(5, "d"))
    };
    let posterior = update prior from Log using Bernoulli;
    believe("rate", posterior)
}
report chance = by_scenario(Camp, probability(sample("x", Bernoulli(rate()), now)));
"#);
    let strata: Vec<_> = report.inference.iter().map(|i| i.stratum.join(",")).collect();
    assert_eq!(strata, ["Camp=A", "Camp=B"], "{:?}", report.inference);
}

#[test]
fn the_division_of_work_never_shows() {
    // Each world picks one of two priors, so fits race to be noted.
    let source = r#"
enum Camp { A, B }
data Log: List<Bool>;
provide Log = [true, false, true, true];
fn rate() -> Prob {
    let prior = if sample("which", Bernoulli(guess(0.5, "w")), latent) {
        Beta(guess(1, "a"), guess(1, "b"))
    } else {
        Beta(guess(2, "c"), guess(3, "d"))
    };
    let posterior = update prior from Log using Bernoulli;
    let flat = Uniform01();
    let free = update flat from Log using Bernoulli;
    let _ = believe("free", free);
    believe("rate", posterior)
}
fn seen() -> Bool {
    let _ = observe(sample("rare", Bernoulli(guess(0.0005, "rare")), latent));
    sample("x", Bernoulli(rate()), now)
}
policy Go(view: Unit) -> Bool { false }
fn gain() -> Real { if decide @ now Go(()) { if seen() { 1 } else { -1 } } else { 0 } }
report chance = by_scenario(Camp, probability(seen()));
report choice = compare_actions(EU, Go, gain());
"#;
    let options = Options { worlds: Some(4_000), ..day() };
    let under = |workers, reversed| {
        let schedule = Schedule { workers, reversed };
        let response = with_schedule(schedule, || run_with(source, &options, &[]));
        serde_json::to_string(&response).unwrap()
    };
    let one = under(1, false);
    for _ in 0..3 {
        for (workers, reversed) in [(4, false), (4, true), (7, false), (64, true)] {
            assert!(under(workers, reversed) == one, "{workers} {reversed}");
        }
    }
    let wire: Value = serde_json::from_str(&one).unwrap();
    assert!(wire["report"].is_object(), "{one}");
    let report: RunReport = serde_json::from_value(wire["report"].clone()).unwrap();
    let conjugate = report.inference.iter().filter(|i| i.method == "conjugate");
    assert!(conjugate.count() >= 2, "{:?}", report.inference);
}

#[test]
fn a_fold_over_data_runs_inside_another_fold() {
    let (report, _) = run(r#"
data Holidays: List<Date>;
provide Holidays = [date("2030-01-07")];
let start = date("2030-01-01");
let end = guess(date("2030-02-01"), "horizon");
report r = fold(weekdays(start, end, [Mon, Thu]), 0, |n, day| {
    let open = fold(Holidays, true, |ok, slot| ok && slot != day);
    if open { n + 1 } else { n }
});
"#);
    // Nine Mondays and Thursdays, one of them a holiday.
    near(report.outcomes[0].mean.unwrap(), 8.0, 0.0);
}

#[test]
fn rounding_noise_is_a_tie() {
    let (report, _) = run(r#"
fn part(key: String) -> Real { sample(key, Uniform01(), latent) }
policy Order(view: Unit) -> Bool { false }
fn total() -> Real {
    if decide @ now Order(()) {
        (part("a") + part("b")) + part("c")
    } else {
        part("a") + (part("b") + part("c"))
    }
}
report same = compare_actions(EU, Order, total());
"#);
    let delta = &report.deltas[0];
    assert_eq!((delta.win, delta.tie), (Some(0.0), Some(1.0)));
    assert_eq!(report.rankings[0].best.len(), 2);
}

#[test]
fn a_grid_parameter_that_repeats_at_run_time_is_refused() {
    let source = r#"
data Floor: Int;
provide Floor = 1;
policy Sell(price: Int) -> Bool { false }
fn rule(t: Int, price: Int) -> Bool { price > t }
fn gain() -> Rat { if decide @ now Sell(2) { 1 } else { 0 } }
report r = value(under(CDT, EU, Grid(Sell, [Floor, 1], rule), gain()));
"#;
    let response = run_with(source, &day(), &[]);
    assert_eq!(codes(&response), ["E-POLICY"], "{:#?}", response.diagnostics);
}

/// Whether an input was drawn at all would tell something here.
#[test]
fn an_input_some_world_never_draws_has_no_value() {
    let source = RESEARCH.replace(
        "let quality = good();",
        "let quality = if sample(\"open\", Bernoulli(guess(0.5, \"h\")), latent) { good() } else { 0 };",
    );
    let (report, _) = run(&source);
    let row = report.leverage.iter().find(|l| l.source.contains("good")).unwrap();
    assert_eq!((&*row.action, row.evpi, row.rank), ("Unresolved", None, None));
    assert!(row.reason.as_deref().unwrap().contains("never draw"), "{:?}", row.reason);
}

/// A draw has one value whatever the action, so it does not matter which
/// candidates look at it. A key that names the action makes two draws.
#[test]
fn an_input_that_one_action_reads_has_the_same_value() {
    let good = |source: &str| {
        let (report, _) = run(source);
        report.leverage.into_iter().find(|l| l.source.contains("good")).unwrap()
    };
    let lazy =
        RESEARCH.replace("let quality = good();", "").replace("quality - bar", "good() - bar");
    let (always, once) = (good(RESEARCH), good(&lazy));
    assert_eq!((always.evpi, always.lower), (once.evpi, once.lower));
    assert!(once.evpi.unwrap() > 0.0);
    let split = RESEARCH
        .replace("fn good()", "fn good(way: Int)")
        .replace("believe(\"quality\"", "believe((\"quality\", way)")
        .replace("good();", "good(if bought { 1 } else { 0 });");
    let split = good(&split);
    assert_eq!((split.evpi, split.reason.as_deref()), (None, Some("several draws per world")));
}

#[test]
fn every_constant_says_what_its_sweep_found() {
    let (report, _) = run(r#"
let idle = preference(0.001, "too small to matter");
let bar = preference(0.5, "how picky");
let floor = guess(3, "lowest face");
let nothing = guess(0, "no offset");
policy Buy(view: Unit) -> Bool { false }
fn face() -> Int { sample("face", UniformInt(floor, fact(5, "die")), latent) }
fn gain() -> Real {
    let stake = if decide @ now Buy(()) { fact(0.6, "quote") - bar + idle + nothing } else { 0 };
    if face() > 0 { stake } else { 0 }
}
report choice = compare_actions(EU, Buy, gain());
"#);
    let of = |name: &str| {
        let mut all = report.leverage.iter();
        let row = all.find(|l| l.source.starts_with(&format!("m.{name}"))).unwrap_or_else(|| {
            panic!("{name}: {:?}", report.leverage.iter().map(|l| &l.source).collect::<Vec<_>>())
        });
        (row.sweep.clone().unwrap(), row.flips.len())
    };
    let (idle, _) = of("idle");
    assert_eq!(
        (&*idle.status, idle.lo, idle.hi, idle.worlds),
        ("stable", Some(0.5), Some(2.0), 1000)
    );
    let (bar, flips) = of("bar");
    assert_eq!((&*bar.status, flips), ("flips", 1));
    let (floor, _) = of("floor");
    assert_eq!((&*floor.status, floor.reason.as_deref()), ("failed", Some("E-NUMERIC")));
    let (nothing, _) = of("nothing");
    assert_eq!((&*nothing.status, nothing.lo, nothing.worlds), ("skipped", None, 0));
}

/// 0.9 doubled is no probability, so the sweep ends at the largest one.
#[test]
fn a_number_used_as_a_probability_is_swept_inside_its_range() {
    let (report, _) = run(r#"
let often = guess(0.9, "named");
policy Go(view: Unit) -> Bool { false }
fn a() -> Bool { sample("a", Bernoulli(often), latent) }
fn b() -> Bool {
    sample("b", Bernoulli(if a() { guess(0.95, "inline") } else { 0 }), latent)
}
report choice = compare_actions(EU, Go, if decide @ now Go(()) && b() { 1 } else { 0 });
"#);
    for row in report.leverage.iter().filter(|l| l.sweep.is_some()) {
        let sweep = row.sweep.as_ref().unwrap();
        assert_eq!((&*sweep.status, sweep.lo, sweep.hi), ("stable", Some(0.5), Some(1.0)));
    }
}

/// 0.65 doubled is no persistence, so the sweep ends at the largest one. The
/// same goes for one that reaches `ar1` through a type of its own.
#[test]
fn a_persistence_is_swept_inside_its_range() {
    let sweeps = |rho: &str| {
        let (report, _) = run(&format!(
            r#"
type Persistence = Real where -1 < self && self < 1;
let start = date("2030-01-07");
let named = guess({rho}, "named");
let typed = guess({rho}, "typed");
policy Go(view: Unit) -> Bool {{ false }}
fn walk(key: String, rho: Persistence) -> Real {{ ar1(key, start, start + 2.Days, rho) }}
fn total() -> Real {{
    ar1("a", start, start + 2.Days, named) + walk("b", typed)
        + ar1("c", start, start + 2.Days, guess({rho}, "inline"))
}}
report choice = compare_actions(EU, Go, if decide @ now Go(()) && total() > 2 {{ 1 }} else {{ 0 }});
"#
        ));
        let rows = report.leverage.iter().filter_map(|l| l.sweep.as_ref());
        rows.map(|s| (s.status.clone(), s.lo, s.hi)).collect::<Vec<_>>()
    };
    let ends = |lo, hi| vec![("stable".to_string(), Some(lo), Some(hi)); 3];
    assert_eq!(sweeps("0.65"), ends(0.5, 1.25));
    assert_eq!(sweeps("-0.65"), ends(0.5, 1.25));
    // The end itself is no persistence.
    assert_eq!(sweeps("0.5"), ends(0.5, 1.25));
    assert_eq!(sweeps("0.8"), ends(0.5, 1.0));
    assert_eq!(sweeps("0.4"), ends(0.5, 2.0));
}

/// An uncertain constant keeps the bounds of its range, and draws inside them.
#[test]
fn an_uncertain_probability_runs() {
    let (report, _) = run(r#"
let rate: Prob = guess(uniform(0.2, 0.4), "range");
report often = probability(sample("k", Bernoulli(rate), latent));
"#);
    near(report.outcomes[0].mean.unwrap(), 0.3, 0.02);
}

#[test]
fn constants_past_the_cap_are_listed_as_skipped() {
    let names: Vec<String> = (0..34).map(|i| format!("c{i}")).collect();
    let consts: String =
        names.iter().map(|n| format!("let {n} = preference(0.001, \"{n}\");\n")).collect();
    let source = format!(
        "{consts}policy Buy(view: Unit) -> Bool {{ false }}\n\
         report choice = compare_actions(EU, Buy, if decide @ now Buy(()) {{ {} }} else {{ 0 }});",
        names.join(" + ")
    );
    let (report, _) = run(&source);
    let status = |wanted: &str| {
        report.leverage.iter().filter(|l| l.sweep.as_ref().unwrap().status == wanted).count()
    };
    assert_eq!((status("stable"), status("skipped")), (32, 2));
}

#[test]
fn fold_captures_real_start_and_one_keyed_uniform() {
    let response = run_with(
        r#"
let start = guess(0.5, "initial");
let xs: List<Real> = [1, 2];
report r = expected(fold(xs, start, |a, x| a + x * sample("u", Uniform01(), latent)));
xray r;
"#,
        &day(),
        &[],
    );
    assert_eq!(response.exit as u8, 0, "{:?}", response.diagnostics);
    assert!(response.graph.is_some());
    near(report(&response).outcomes[0].mean.unwrap(), 2.0, 0.05);
}

#[test]
fn no_sweeps_preserves_the_decision() {
    let full = report(&run_with(RESEARCH, &day(), &[]));
    let quick = report(&run_with(RESEARCH, &Options { no_sweeps: true, ..day() }, &[]));
    assert_eq!(quick.rankings, full.rankings);
    assert_eq!(quick.outcomes, full.outcomes);
    assert!(full.leverage.iter().any(|l| l.sweep.as_ref().is_some_and(|s| s.worlds > 0)));
    assert_eq!(full.leverage.len(), quick.leverage.len());
    for (a, b) in full.leverage.iter().zip(&quick.leverage) {
        if a.sweep.is_some() {
            let s = b.sweep.as_ref().unwrap();
            assert_eq!((s.status.as_str(), s.worlds), ("skipped", 0));
            assert!(b.flips.is_empty());
        } else {
            assert_eq!(a, b);
        }
    }
}

#[test]
fn process_prefixes_survive_reverse_reads_and_replay() {
    let source = r#"
stochastic fn at(day: Date) -> Real { ar1("w", now, day, guess(0.65, "persistence")) }
check always reverse {
    let later = at(date("2030-01-09"));
    let earlier = at(date("2030-01-08"));
    later == at(date("2030-01-09")) && earlier == at(date("2030-01-08"))
}
check possible seen { at(date("2030-01-09")) > 0 }
"#;
    let rows = report(&test(source)).checks;
    assert_eq!(rows[0].status, "pass");
    let token = rows[1].replay.as_deref().unwrap();
    let again = replay(source, token, Options::default());
    assert_eq!(report(&again).checks[0].replay, rows[1].replay);
}

#[test]
fn sweep_paths_keep_order_and_respect_upstream_marks() {
    let source = r#"
let cutoff = preference(0.4, "threshold");
let offset = guess(0.5, "baseline");
fn total() -> Real {
    fold([1, 2], offset, |a,x| a + x * 0)
}
policy Go(v: Unit) -> Bool { false }
report choice = compare_actions(EU, Go, if decide @ now Go(()) { total() - cutoff } else { 0 });
xray choice;
"#;
    let options = Options { worlds: Some(129), ..day() };
    let run = |workers, reversed| {
        with_schedule(Schedule { workers, reversed }, || run_with(source, &options, &[]))
    };
    let one = run(1, false);
    assert_eq!(one.exit as u8, 0, "{:?}", one.diagnostics);
    let changes: Vec<_> =
        report(&one).leverage.into_iter().filter(|r| !r.flips.is_empty()).collect();
    assert_eq!(changes.len(), 2, "{changes:?}");
    for (workers, reversed) in [(4, true), (4, false)] {
        assert_eq!(run(workers, reversed).to_json(), one.to_json());
    }
}
