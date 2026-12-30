//! Accepted and rejected programs for every rule in ADRs 0001 to 0006.

use omen_diag::{Code, render_human_all};
use omen_types::{Checked, check};
use std::collections::BTreeMap;

fn run(files: &[(&str, &str)]) -> Checked {
    let map: BTreeMap<String, String> =
        files.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect();
    check(files[0].0, &map)
}

fn shown(checked: &Checked) -> String {
    render_human_all(&checked.diagnostics, &checked.sources)
}

#[track_caller]
fn accept_files(files: &[(&str, &str)], warnings: &[Code]) -> Checked {
    let checked = run(files);
    let codes: Vec<Code> = checked.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(codes, warnings, "{}\n{}", files[0].1, shown(&checked));
    assert!(checked.typed.is_some());
    checked
}

#[track_caller]
fn accept(text: &str) {
    accept_files(&[("m.omn", text)], &[]);
}

/// Exactly one error, with this code, at this source text.
#[track_caller]
fn refuse_files(files: &[(&str, &str)], code: Code, at: &str) {
    let checked = run(files);
    assert!(checked.typed.is_none(), "{} was accepted", files[0].1);
    let errors: Vec<_> = checked.diagnostics.iter().filter(|d| d.is_error()).collect();
    let [only] = errors.as_slice() else {
        panic!("expected one {code}:\n{}\n{}", files[0].1, shown(&checked));
    };
    let span = only.primary.as_ref().expect("a primary span");
    let text = files.iter().find(|(p, _)| *p == span.file).unwrap().1;
    let found = &text[span.start..span.end];
    assert!(only.code == code && found == at, "at `{found}`:\n{}\n{}", text, shown(&checked));
}

#[track_caller]
fn refuse(text: &str, code: Code, at: &str) {
    refuse_files(&[("m.omn", text)], code, at);
}

// ---- types, units and refinements ----------------------------------------

#[test]
fn units_are_checked() {
    accept("unit Share; report r = 2.USD / 1.Share * 1.Share - 1.USD;");
    accept("report r = days(2.Weeks) + 1.Days;");
    accept("report r = weeks(2.Days) - 1.Weeks;");
    accept(
        "let rate: Prob = guess(0.5, \"r\"); type Gross = PreTax<USD>; report r = after_tax(2.Gross, rate);",
    );
    accept(
        "type Speed = Rate<1/Year>; fn f(x: Speed) -> Rat { x * 1.Year } report r = f(1 / 1.Year);",
    );
    accept("report r = date(\"2030-01-01\") + 2.Days;");
    accept("fn f(x: USD) -> USD { x } report r = f(0);");
    refuse("unit Share; report r = 1.USD + 1.Share;", Code::EUnit, "1.Share");
    refuse("report r = 1.USD + 1;", Code::EUnit, "1");
    refuse("fn f(x: Days) -> Days { x } report r = f(1.Weeks);", Code::EUnit, "1.Weeks");
    refuse("fn f(x: Days) -> Days { x } report r = f(1.Month);", Code::EUnit, "1.Month");
    refuse(
        "type Gross = PreTax<USD>; fn f(x: USD) -> USD { x } report r = f(1.Gross);",
        Code::EUnit,
        "1.Gross",
    );
    refuse("fn f(x: RealUSD<2030>) -> USD { x } report r = 1;", Code::EUnit, "x");
    refuse("report r = after_tax(2.USD, 1);", Code::EUnit, "2.USD");
    refuse("fn f(x: PreTax<Weeks>) -> Rat { 1 } report r = 1;", Code::EUnit, "PreTax<Weeks>");
}

#[test]
fn numeric_domains_do_not_mix() {
    accept("fn f(x: Rat) -> Rat { x / 2 } report r = f(1);");
    accept("fn f(x: Real) -> Real { x / 2 } report r = f(1);");
    accept("report r = EULER * 2; report p = pi;");
    refuse("fn f(x: Real) -> Rat { x } report r = 1;", Code::EType, "x");
    refuse("fn f(x: Rat) -> Real { x } report r = 1;", Code::EType, "x");
    refuse("fn f() -> Rat { EULER } report r = 1;", Code::EType, "EULER");
    refuse("report r = e;", Code::EName, "e");
    accept("report r = { let e = 1; e };");
    refuse("fn f(x: Int) -> Int { x } report r = f(2 / 1);", Code::EType, "2 / 1");
    refuse("check exact c { sample(\"u\", Uniform01(), latent) < 1 }", Code::EType, "Uniform01()");
    refuse("check exact c { EULER > 2 }", Code::EType, "EULER");
}

#[test]
fn refinements_need_proof() {
    accept("type F = Real where 0 <= self && self <= 1; fn f(x: F) -> F { x } report r = f(1);");
    accept("fn f(x: Real) -> Prob { if 0 <= x && x <= 1 { x } else { 0 } } report r = f(2);");
    accept("fn f(x: Prob) -> Prob { 1 - x } report r = f(1);");
    accept("fn f(x: Prob, y: Prob) -> Prob { x * y } report r = f(1, 1);");
    accept(
        "fn f(x: Real) -> Prob { match Prob.check(x) { Some(p) => p, None => 0 } } report r = f(2);",
    );
    refuse("fn f(x: Real) -> Prob { x } report r = 1;", Code::ERefinement, "x");
    refuse("fn f(x: Prob) -> Prob { x + x } report r = 1;", Code::ERefinement, "x + x");
    refuse("fn f(x: Prob) -> Prob { x } report r = f(2);", Code::ERefinement, "2");
    refuse(
        "type F = Real where 0 <= self && self <= 1; fn f(x: F) -> F { x } report r = f(2);",
        Code::ERefinement,
        "2",
    );
    refuse("report r = 1 / 0;", Code::ENumeric, "0");
}

#[test]
fn simplex_and_categorical() {
    let mix = "enum Mix { Low, High } ";
    accept(&format!(
        "{mix}report r = sample(\"m\", Categorical([Low, High], guess(simplex([1 / 2, 1 / 2]), \"even\")), now);"
    ));
    accept(&format!(
        "{mix}check exact c {{ sample(\"m\", Categorical([Low, High], guess(simplex([1 / 2, 1 / 2]), \"even\")), latent) == Low }}"
    ));
    refuse("report r = simplex([1, 1]);", Code::ERefinement, "[1, 1]");
    refuse(
        &format!("{mix}report r = sample(\"m\", Categorical([Low], simplex([1, 0])), now);"),
        Code::EType,
        "simplex([1, 0])",
    );
    refuse(
        &format!("{mix}report r = sample(\"m\", Categorical([Low, Low], simplex([1, 0])), now);"),
        Code::ERefinement,
        "Low",
    );
}

#[test]
fn tuple_patterns() {
    accept("report r = { let (a, b) = (1, true); if b { a } else { 0 } };");
    accept("report r = { let (a,) = (1,); a };");
    accept("report r = match (true, 1) { (_, n) => n };");
    refuse("report r = { let (a, b) = (1, true, 2); a };", Code::EType, "(a, b)");
}

#[test]
fn horizons_must_match() {
    let defs = "fn wait(h: Date) -> By<Date, Date> { by(h, Some(date(\"2030-02-01\"))) }
        let a = date(\"2030-01-01\"); let b = date(\"2030-03-01\"); ";
    accept(&format!("{defs}report r = reached(wait(a)) || reached(wait(b));"));
    accept(&format!("{defs}report r = wait(a) == wait(a);"));
    refuse(&format!("{defs}report r = wait(a) == wait(b);"), Code::EHorizon, "wait(b)");
    refuse(
        &format!("{defs}report r = if now < a {{ wait(a) }} else {{ wait(b) }};"),
        Code::EHorizon,
        "wait(b)",
    );
    refuse(&format!("{defs}fn f() -> Date {{ wait(a) }} report r = 1;"), Code::EHorizon, "wait(a)");
}

// ---- provenance ----------------------------------------------------------

const PHASE: &str = "enum Phase { Building, Online }
facts \"synthetic schedule\" { let building: Prob = 0.05; let online: Prob = 0.20; }
let hunch: Prob = guess(0.1, \"a hunch\");
fn stage() -> Phase { if sample(\"progress\", Bernoulli(guess(0.5, \"coin\")), latent) { Building } else { Online } }
";

#[test]
fn introduces_bounds_only_what_the_body_adds() {
    let rate = "fn rate(p: Phase) -> Prob introduces {Fact} { if p == Building { building } else { online } } ";
    accept(&format!("{PHASE}{rate}report r = expected(rate(stage()));"));
    // A total bound also counts where the input came from.
    let total =
        "fn rate(p: Phase) -> Prob / {Fact} { if p == Building { building } else { online } } ";
    accept(&format!("{PHASE}{total}report r = rate(Building);"));
    refuse(
        &format!("{PHASE}{total}report r = expected(rate(stage()));"),
        Code::EProvenance,
        "Prob / {Fact}",
    );
    refuse(
        &format!(
            "{PHASE}fn rate(x: Prob) -> Prob introduces {{Fact}} {{ if x > building {{ hunch }} else {{ online }} }} report r = 1;"
        ),
        Code::EProvenance,
        "rate",
    );
    // Passing the same guess as an argument hides nothing.
    refuse(
        &format!(
            "{PHASE}fn rate(x: Prob) -> Prob introduces {{Fact}} {{ if x > building {{ hunch }} else {{ online }} }} report r = rate(hunch);"
        ),
        Code::EProvenance,
        "rate",
    );
    // Nor does a helper.
    refuse(
        &format!(
            "{PHASE}fn aux() -> Prob {{ hunch }} fn rate(x: Prob) -> Prob introduces {{Fact}} {{ aux() }} report r = 1;"
        ),
        Code::EProvenance,
        "rate",
    );
    refuse(
        &format!("{PHASE}fn rate() -> Prob introduces {{}} {{ building }} report r = 1;"),
        Code::EProvenance,
        "rate",
    );
}

#[test]
fn control_flow_carries_sources() {
    refuse(
        &format!(
            "{PHASE}fn f(p: Prob) -> Rat / {{Fact}} {{ if p > 0 {{ 1 }} else {{ 2 }} }} report r = f(hunch);"
        ),
        Code::EProvenance,
        "Rat / {Fact}",
    );
}

#[test]
fn numbers_need_sources() {
    accept("report r = 1 + 2 - 1;");
    accept("report r = fact(7, \"a week\") + 1;");
    refuse("report r = 7;", Code::EProvenance, "7");
    refuse("report r = 1 + 0.5;", Code::EProvenance, "1 + 0.5");
    refuse("facts \"\" { let x = 1; } report r = x;", Code::EProvenance, "\"\"");
    refuse("report r = guess(7, \" \");", Code::EProvenance, "\" \"");
    refuse("facts \"f\" { let x = 1; let y = x + 1; } report r = y;", Code::EProvenance, "x");
    accept("report r = calibrated(0.4, 25, \"survey of 25\");");
    refuse("report r = calibrated(0.4, 0, \"survey\");", Code::EProvenance, "0");
}

#[test]
fn assert_eq_exempts_only_closed_payloads() {
    accept("facts \"f\" { let x = 3; } check exact c { assert_eq(x, 3) }");
    accept("check exact c { assert_eq(Beta(guess(5, \"a\"), guess(4, \"b\")), Beta(5, 4)) }");
    accept("check exact c { assert_eq(Gamma(guess(5, \"a\"), guess(4, \"b\")), Gamma(5, 4)) }");
    accept("facts \"f\" { let x = 3.USD; } check always c { when(x > 0, assert_eq(x, 3.USD)) }");
    // 1. Unmarked numbers on the tested side.
    refuse("check exact c { assert_eq(Beta(5, 1), Beta(5, 1)) }", Code::EProvenance, "5");
    // 2. A payload that is not a constant.
    refuse(
        "facts \"f\" { let x = 3; } fn helper(n: Int) -> Int { n } check exact c { assert_eq(x, helper(3)) }",
        Code::EProvenance,
        "helper(3)",
    );
    refuse("facts \"f\" { let x = 3; } check exact c { assert_eq(x, x) }", Code::EProvenance, "x");
    // 3. Wrong unit.
    refuse(
        "facts \"f\" { let x = 3.USD; } check exact c { assert_eq(x, 3.Days) }",
        Code::EUnit,
        "3.Days",
    );
    // 4. Invalid law.
    refuse(
        "check exact c { assert_eq(Beta(guess(5, \"a\"), guess(4, \"b\")), Beta(0, 4)) }",
        Code::ERefinement,
        "0",
    );
    // 5. Not the final assertion.
    refuse(
        "facts \"f\" { let x = 3; } check exact c { let b = assert_eq(x, 3); b }",
        Code::EProvenance,
        "assert_eq(x, 3)",
    );
    // 6. Not in this kind of check, and not in a function.
    refuse(
        "facts \"f\" { let x = 3; } check possible c { assert_eq(x, 3) }",
        Code::EProvenance,
        "assert_eq(x, 3)",
    );
    refuse(
        "facts \"f\" { let x = 3; } fn f() -> Bool { assert_eq(x, 3) } report r = f();",
        Code::EProvenance,
        "assert_eq(x, 3)",
    );
    // Ordinary equality keeps ordinary rules.
    refuse("facts \"f\" { let x = 3; } check exact c { x == 3 }", Code::EProvenance, "3");
}

// ---- effects and scenarios -----------------------------------------------

#[test]
fn rows_are_upper_bounds() {
    let site = "data Log: List<Bool>; provide Log = [true];
        pub fn complete() -> Prob needs { Data<Log>, Believe } {
            let q = Beta(guess(1, \"a\"), guess(1, \"b\")); let post = update q from Log using Bernoulli; believe(\"p\", post) }
        pub fn noisy() -> Bool { sample(\"n\", Bernoulli(complete()), latent) }";
    let using = |body: &str| format!("import \"site.omn\" as site; {body}");
    let ok = |body: &str| {
        accept_files(&[("m.omn", &using(body)), ("site.omn", site)], &[]);
    };
    ok(
        "fn f() -> Prob needs { DataOf<site.complete>, Believe } { site.complete() } report r = expected(f());",
    );
    ok("fn f() -> Prob { site.complete() } report r = expected(f());");
    let no = |body: &str, at: &str, code| {
        refuse_files(&[("m.omn", &using(body)), ("site.omn", site)], code, at);
    };
    no("fn f() -> Prob needs { Believe } { site.complete() } report r = 1;", "f", Code::EEffect);
    no(
        "fn f() -> Bool needs { DataOf<site.complete>, Believe } { site.noisy() } report r = 1;",
        "f",
        Code::EEffect,
    );
    no(
        "fn f() -> Prob needs { Data<site.Log>, Believe } { site.complete() } report r = 1;",
        "Log",
        Code::EName,
    );
    refuse(
        "fn f() -> Bool needs {} { sample(\"n\", Bernoulli(guess(0.5, \"h\")), latent) } report r = 1;",
        Code::EEffect,
        "f",
    );
}

const MIX: &str = "enum Mix { Low, High } fn high() -> Bool { scenario(Mix) == High } ";

#[test]
fn scenarios_are_never_averaged() {
    accept(&format!("{MIX}report r = by_scenario(Mix, probability(high()));"));
    accept(&format!(
        "{MIX}report r = probability(assume_prior(Mix, guess(simplex([1 / 3, 2 / 3]), \"prior\"), high()));"
    ));
    accept(&format!("{MIX}check always c {{ high() || true }}"));
    refuse(
        &format!("{MIX}report r = probability(high());"),
        Code::EScenario,
        "probability(high())",
    );
    refuse(&format!("{MIX}report r = high();"), Code::EScenario, "high()");
    refuse(
        &format!("{MIX}report r = probability(assume_prior(Mix, simplex([1, 0]), high()));"),
        Code::EProvenance,
        "simplex([1, 0])",
    );
    let weights = "guess(simplex([1 / 2, 1 / 2]), \"prior\")";
    refuse(
        &format!(
            "{MIX}report r = probability(assume_prior(Mix, {weights}, assume_prior(Mix, {weights}, high())));"
        ),
        Code::EScenario,
        "Mix",
    );
}

const TWIN: &str = "enum Play { Up, Down } policy P(view: Unit) -> Play { Up }
fn pay(a: Play) -> Rat { if a == Up { 1 } else { 0 } }
";

#[test]
fn linked_reads_need_a_binder() {
    accept(&format!(
        "{TWIN}report r = under(FDT, EU, P, pay(shadow(P, ())) + pay(decide @ now P(())));"
    ));
    accept(&format!("{TWIN}report r = natural(P, pay(shadow(P, ())));"));
    refuse(&format!("{TWIN}report r = pay(shadow(P, ()));"), Code::EEffect, "pay(shadow(P, ()))");
    refuse(
        &format!("{TWIN}report r = expected(pay(shadow(P, ())));"),
        Code::EEffect,
        "expected(pay(shadow(P, ())))",
    );
    // A measured prediction is still linked.
    refuse(
        &format!("{TWIN}sensor s(x: Play) -> Bool because \"seen\" {{ Bernoulli(if x == Up {{ 1 }} else {{ 0 }}) }}
            report r = measure(s, \"s\", shadow(P, ()), now);"),
        Code::EEffect,
        "measure(s, \"s\", shadow(P, ()), now)",
    );
    refuse(&format!("{TWIN}report r = decide @ now P(());"), Code::EEffect, "decide @ now P(())");
}

// ---- policies ------------------------------------------------------------

const NEWCOMB: &str = "enum Box { One, Two } enum Seen { Full, Empty }
policy Pick(view: Seen) -> Box {
    if sample(\"type\", Bernoulli(guess(0.5, \"population\")), latent) { One } else { Two }
}
sensor glass(one: Bool) -> Bool because \"the box is transparent\" {
    Bernoulli(if one { fact(0.99, \"rules\") } else { fact(0.01, \"rules\") })
}
fn money(full: Bool, a: Box) -> Rat { (if full { 2 } else { 0 }) + (if a == Two { 1 } else { 0 }) }
";

#[test]
fn transparent_newcomb_is_acyclic() {
    let play = "fn play() -> Rat {
        let predicted = shadow(Pick, Full) == One;
        let full = measure(glass, \"glass\", predicted, now);
        money(full, decide @ now Pick(if full { Full } else { Empty }))
    }
    report r = under(FDT, EU, Pick, play());";
    accept_files(&[("m.omn", &format!("{NEWCOMB}{play}"))], &[Code::WDeclassify]);
    // Without a sensor the prediction stays hidden from the player.
    let leak = "fn play() -> Rat {
        let full = shadow(Pick, Full) == One;
        money(full, decide @ now Pick(if full { Full } else { Empty }))
    }
    report r = 1;";
    refuse(&format!("{NEWCOMB}{leak}"), Code::EClairvoyance, "if full { Full } else { Empty }");
}

#[test]
fn a_view_cannot_depend_on_itself() {
    let text = format!(
        "{NEWCOMB}fn seen() -> Seen {{ if shadow(Pick, seen()) == One {{ Full }} else {{ Empty }} }}
        report r = 1;"
    );
    let checked = run(&[("m.omn", &text)]);
    let codes: Vec<Code> = checked.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(codes, [Code::ECycle], "{}", shown(&checked));
}

const CREDIT: &str = "enum Act { Repay, Default }
policy Pay(view: Unit) -> Act { Repay }
sensor approval(repays: Bool) -> Bool because \"the lender announces its decision\" {
    Bernoulli(if repays { 1 } else { 0 })
}
let apply = date(\"2030-01-01\"); let due = date(\"2030-06-01\");
fn worth(a: Act) -> Rat { if a == Repay { 1 } else { 2 } }
";

#[test]
fn an_act_may_be_conditional_but_happens_once() {
    let loan = "fn loan() -> Rat {
        let funded = measure(approval, \"underwriting\", shadow(Pay, ()) == Repay, apply);
        if funded { worth(decide @ due Pay(())) } else { 0 }
    } report r = under(FDT, EU, Pay, loan());";
    accept_files(&[("m.omn", &format!("{CREDIT}{loan}"))], &[Code::WDeclassify]);
    // One act in each branch is still one per world.
    accept(&format!(
        "{CREDIT}report r = under(CDT, EU, Pay,
        if now < due {{ worth(decide @ due Pay(())) }} else {{ worth(decide @ now Pay(())) }});"
    ));
    refuse(
        &format!(
            "{CREDIT}report r = under(CDT, EU, Pay, worth(decide @ now Pay(())) + worth(decide @ due Pay(())));"
        ),
        Code::EPolicy,
        "worth(decide @ now Pay(())) + worth(decide @ due Pay(()))",
    );
    refuse(
        &format!("{CREDIT}report r = under(CDT, EU, Pay, worth(shadow(Pay, ())));"),
        Code::EPolicy,
        "worth(shadow(Pay, ()))",
    );
    refuse(
        &format!(
            "{CREDIT}report r = under(CDT, EU, Pay,
            fold(weekdays(apply, due, [Mon]), 0, |s, d| s + worth(decide @ d Pay(()))));"
        ),
        Code::EPolicy,
        "fold(weekdays(apply, due, [Mon]), 0, |s, d| s + worth(decide @ d Pay(())))",
    );
    // Whether to act must itself be known at the time.
    refuse(
        &format!(
            "{CREDIT}fn loan() -> Rat {{
            if shadow(Pay, ()) == Repay {{ worth(decide @ due Pay(())) }} else {{ 0 }}
        }} report r = 1;"
        ),
        Code::EClairvoyance,
        "decide @ due Pay(())",
    );
}

#[test]
fn candidate_grids_and_table_limits() {
    let sell = "policy Sell(price: Rat) -> Bool { false }
        let quote = guess(1.5, \"quote\");
        fn rule(t: Rat, price: Rat) -> Bool { price > t }
        fn gain() -> Rat { if decide @ now Sell(quote) { quote } else { 0 } } ";
    accept(&format!("{sell}report r = under(CDT, EU, Grid(Sell, [0, 1, 2], rule), gain());"));
    refuse(&format!("{sell}report r = under(CDT, EU, Sell, gain());"), Code::EPolicy, "Sell");
    let wide = "struct V { a: Bool, b: Bool, c: Bool, d: Bool } policy W(v: V) -> Bool { true }
        report r = under(CDT, EU, W, if decide @ now W(V { a: true, b: true, c: true, d: true }) { 1 } else { 0 });";
    refuse(wide, Code::EBudget, "W");
}

// ---- time ----------------------------------------------------------------

const TRADE: &str = "enum Trade { Buy, Pass } policy Go(view: Bool) -> Trade { Pass }
let later = date(\"2030-02-01\"); let day = date(\"2030-01-01\");
fn pay(t: Trade) -> Rat { if t == Buy { 1 } else { 0 } }
fn demand() -> Bool { sample(\"demand\", Bernoulli(guess(0.5, \"coin\")), later) }
fn lesion() -> Bool { sample(\"lesion\", Bernoulli(guess(0.5, \"coin\")), latent) }
fn shock() -> Bool { sample(\"shock\", Bernoulli(guess(0.5, \"coin\")), hidden_at(later)) }
sensor scan(x: Bool) -> Bool because \"a perfect scan\" { Bernoulli(if x { 1 } else { 0 }) }
";

#[test]
fn choices_see_only_the_public_past() {
    let at = |view: &str, date: &str| {
        format!("{TRADE}report r = under(CDT, EU, Go, pay(decide @ {date} Go({view})));")
    };
    accept(&at("demand()", "later"));
    accept(&at("demand()", "(later + 1.Days)"));
    refuse(&at("demand()", "day"), Code::EClairvoyance, "demand()");
    refuse(&at("lesion()", "later"), Code::EClairvoyance, "lesion()");
    refuse(&at("shock()", "later"), Code::EClairvoyance, "shock()");
    // A visible draw with a hidden law stays hidden.
    refuse(
        &at("sample(\"x\", Bernoulli(if lesion() { 1 } else { 0 }), later)", "later"),
        Code::EClairvoyance,
        "sample(\"x\", Bernoulli(if lesion() { 1 } else { 0 }), later)",
    );
    // So does a constant chosen by a hidden branch.
    refuse(
        &at("if lesion() { true } else { false }", "later"),
        Code::EClairvoyance,
        "if lesion() { true } else { false }",
    );
    // And a helper changes nothing.
    refuse(
        &format!(
            "{TRADE}fn ask(v: Bool, t: Date) -> Rat {{ pay(decide @ t Go(v)) }}
            report r = under(CDT, EU, Go, ask(demand(), day));"
        ),
        Code::EClairvoyance,
        "v",
    );
    accept(&format!(
        "{TRADE}fn ask(v: Bool, t: Date) -> Rat {{ pay(decide @ t Go(v)) }}
            report r = under(CDT, EU, Go, ask(demand(), later));"
    ));
    refuse(
        &format!("{TRADE}report r = sample(\"x\", Bernoulli(guess(0.5, \"h\")), hidden);"),
        Code::EClairvoyance,
        "hidden",
    );
    refuse(
        &format!("{TRADE}fn f() -> Bool @ day {{ demand() }} report r = 1;"),
        Code::EClairvoyance,
        "Bool @ day",
    );
    refuse(
        &format!(
            "{TRADE}report r = sample(\"x\", Bernoulli(if demand() {{ 1 }} else {{ 0 }}), day);"
        ),
        Code::EClairvoyance,
        "Bernoulli(if demand() { 1 } else { 0 })",
    );
}

#[test]
fn measurement_is_the_only_disclosure() {
    let measured = |value: &str, release: &str, date: &str| {
        format!(
            "{TRADE}report r = under(CDT, EU, Go, pay(decide @ {date} Go(measure(scan, \"s\", {value}, {release}))));"
        )
    };
    let warn = [Code::WDeclassify];
    accept_files(&[("m.omn", &measured("lesion()", "day", "day"))], &warn);
    accept_files(&[("m.omn", &measured("shock()", "later", "later"))], &warn);
    refuse(&measured("shock()", "day", "later"), Code::EClairvoyance, "shock()");
    refuse(
        &measured("lesion()", "later", "day"),
        Code::EClairvoyance,
        "measure(scan, \"s\", lesion(), later)",
    );
    // Hidden state cannot choose whether, when or under which key to measure.
    refuse(
        &format!(
            "{TRADE}report r = if lesion() {{ measure(scan, \"s\", true, day) }} else {{ false }};"
        ),
        Code::EClairvoyance,
        "measure(scan, \"s\", true, day)",
    );
    refuse(
        &format!(
            "{TRADE}report r = measure(scan, (\"s\", if lesion() {{ 1 }} else {{ 2 }}), true, day);"
        ),
        Code::EClairvoyance,
        "measure(scan, (\"s\", if lesion() { 1 } else { 2 }), true, day)",
    );
    refuse(
        &format!(
            "{TRADE}report r = measure(scan, \"s\", true, if lesion() {{ day }} else {{ later }});"
        ),
        Code::EClairvoyance,
        "measure(scan, \"s\", true, if lesion() { day } else { later })",
    );
    refuse(
        "sensor s(x: Bool) -> Bool because \" \" { Bernoulli(1) } report r = 1;",
        Code::EProvenance,
        "s",
    );
    refuse(
        "sensor s(x: Bool) -> Bool because \"why\" { Bernoulli(if sample(\"k\", Bernoulli(1), latent) { 1 } else { 0 }) } report r = 1;",
        Code::EEffect,
        "s",
    );
}

#[test]
fn oracles_reveal_only_what_the_choice_cannot_change() {
    let ask = |view: &str| {
        format!("{TRADE}report r = under(CDT, EU, Go, pay(decide @ day Go(oracle({view}))));")
    };
    accept_files(&[("m.omn", &ask("demand()"))], &[Code::WOracle]);
    refuse(
        &format!("{TRADE}report r = oracle(demand());"),
        Code::EClairvoyance,
        "oracle(demand())",
    );
    // A prediction of the policy is fixed under CDT and rewritten under FDT.
    accept_files(&[("m.omn", &ask("shadow(Go, true) == Buy"))], &[Code::WOracle]);
    refuse(
        &ask("shadow(Go, true) == Buy").replace("CDT", "FDT"),
        Code::EClairvoyance,
        "oracle(shadow(Go, true) == Buy)",
    );
    // Proceeds of the act cannot be revealed, even through a helper.
    refuse(
        &format!(
            "{TRADE}fn peek_at(x: Rat) -> Rat {{ oracle(x) }}
            report r = under(CDT, EU, Go, {{ let a = pay(decide @ day Go(true)); peek_at(a) }});"
        ),
        Code::EClairvoyance,
        "oracle(x)",
    );
    // Conditioning on one is a leak too, though the result does not use it.
    refuse(
        &format!("{TRADE}report r = {{ let _ = observe(oracle(demand())); 1 }};"),
        Code::EClairvoyance,
        "{ let _ = observe(oracle(demand())); 1 }",
    );
    refuse(
        &format!("{TRADE}report r = measure(scan, \"s\", oracle(demand()), day);"),
        Code::EClairvoyance,
        "oracle(demand())",
    );
}

#[test]
fn vintage_series_are_cut_as_of_a_date() {
    let log = "require date(\"2030-01-08\") <= now;
        data Px: Series<Real>;
        provide Px = [
            (\"a\", date(\"2030-01-01\"), date(\"2030-01-03\"), 0, Some(1)),
            (\"a\", date(\"2030-01-01\"), date(\"2030-01-06\"), 1, Some(2)),
            (\"b\", date(\"2030-01-02\"), date(\"2030-01-02\"), 0, None)
        ];
        fn seen(t: Date) -> List<Record<Real>> @ t { as_of_cut(Px, t) } ";
    accept(&format!("{log}report r = seen(date(\"2030-01-05\"));"));
    accept(&format!(
        "{log}enum A {{ X, Y }} policy C(v: Bool) -> A {{ X }}
        let t = date(\"2030-01-05\");
        fn any(rs: List<Record<Real>>) -> Bool {{ fold(rs, false, |s, r| s || r.value > 0) }}
        report r = under(CDT, EU, C, if (decide @ t C(any(seen(t)))) == X {{ 1 }} else {{ 0 }});"
    ));
    // The whole log is only known now, and a later cut may not exist yet.
    refuse(&format!("{log}report r = seen(date(\"2030-02-01\"));"), Code::EClairvoyance, "t");
    refuse(&format!("{log}fn f() -> List<Real> {{ Px }} report r = 1;"), Code::EType, "Px");
    refuse(
        "data Px: Series<Real>; provide Px = [(\"a\", date(\"2030-01-03\"), date(\"2030-01-01\"), 0, Some(1))]; report r = 1;",
        Code::EData,
        "[(\"a\", date(\"2030-01-03\"), date(\"2030-01-01\"), 0, Some(1))]",
    );
}

#[test]
fn entry_guards_supply_premises() {
    let trade = |guard: &str| {
        format!("{guard} data Log: List<Bool>; provide Log = [true];
        enum A {{ X, Y }} policy C(v: Prob) -> A {{ X }}
        let t = date(\"2030-03-01\");
        fn p() -> Prob {{ let q = Beta(guess(1, \"a\"), guess(1, \"b\")); mean(update q from Log using Bernoulli) }}
        fn cut(q: Real) -> A {{ if q > 0 {{ X }} else {{ Y }} }}
        policy D(v: Bool) -> A {{ X }}
        report r = under(CDT, EU, D, if (decide @ t D(p() > 0)) == X {{ 1 }} else {{ 0 }});")
    };
    accept(&trade("require now <= date(\"2030-03-01\");"));
    refuse(&trade(""), Code::EClairvoyance, "p() > 0");
    refuse("data N: Int; provide N = 1; require N < 2; report r = 1;", Code::EType, "N < 2");
}

#[test]
fn branches_can_prove_dates() {
    let ask = |test: &str| {
        format!("{TRADE}fn wait(d: Date) -> Rat {{ if {test} {{ pay(decide @ d Go(demand())) }} else {{ 0 }} }}
        report r = under(CDT, EU, Go, wait(now));")
    };
    accept(&ask("later <= d"));
    refuse(&ask("d <= later"), Code::EClairvoyance, "demand()");
}

// ---- keys ----------------------------------------------------------------

#[test]
fn one_key_names_one_draw() {
    accept(
        "fn f() -> Bool { sample(\"k\", Bernoulli(guess(0.5, \"h\")), latent) } report r = f() == f();",
    );
    refuse(
        "report r = sample(\"k\", Bernoulli(guess(0.5, \"h\")), latent) == sample(\"k\", Bernoulli(1), latent);",
        Code::EKey,
        "\"k\"",
    );
    // A stochastic function has its own namespace.
    accept(
        "stochastic fn f() -> Bool { sample(\"k\", Bernoulli(guess(0.5, \"h\")), latent) }
        report r = f() == sample(\"k\", Bernoulli(1), latent);",
    );
}

// ---- resources -----------------------------------------------------------

const LOT: &str = "unit Share; linear struct Lot { shares: Share, basis: USD }
fn grant() -> Lot { Lot { shares: 1.Share, basis: 2.USD } }
fn sell(l: Lot) -> USD { let Lot { shares, basis } = l; shares * (2.USD / 1.Share) - basis }
";

#[test]
fn resources_are_used_exactly_once() {
    accept(&format!(
        "{LOT}report r = {{ let l = grant(); let a = l.basis; let b = l.basis; a + b + sell(l) }};"
    ));
    accept(&format!(
        "{LOT}report r = {{ let l = grant(); let info = peek(l); sell(l) + info.basis }};"
    ));
    accept(&format!(
        "{LOT}report r = {{ let l = grant(); if now < date(\"2030-01-01\") {{ sell(l) }} else {{ sell(l) + 1.USD }} }};"
    ));
    accept(&format!("{LOT}report r = fold([grant(), grant()], 0.USD, |s, l| s + sell(l));"));
    refuse(
        &format!("{LOT}report r = {{ let l = grant(); sell(l) + sell(l) }};"),
        Code::ELinear,
        "l",
    );
    refuse(
        &format!("{LOT}report r = {{ let l = grant(); let x = sell(l); x + l.basis }};"),
        Code::ELinear,
        "l",
    );
    refuse(
        &format!("{LOT}report r = {{ let l = grant(); let x = sell(l); x + peek(l).basis }};"),
        Code::ELinear,
        "l",
    );
    refuse(&format!("{LOT}report r = {{ let l = grant(); 1.USD }};"), Code::ELinear, "l");
    refuse(
        &format!(
            "{LOT}report r = {{ let l = grant(); if now < date(\"2030-01-01\") {{ sell(l) }} else {{ 0.USD }} }};"
        ),
        Code::ELinear,
        "0.USD",
    );
    refuse(
        &format!("{LOT}report r = {{ let l = grant(); fold([1, 2], 0.USD, |s, n| s + sell(l)) }};"),
        Code::ELinear,
        "l",
    );
    refuse(&format!("{LOT}report r = fold([grant()], 0.USD, |s, _| s);"), Code::ELinear, "_");
    refuse(&format!("{LOT}report r = grant();"), Code::ELinear, "grant()");
}

#[test]
fn replayed_models_create_their_own_resources() {
    let policy = "enum A { X, Y } policy C(v: Unit) -> A { X } ";
    accept(&format!(
        "{LOT}{policy}report r = under(CDT, EU, C, {{ let l = grant(); let a = decide @ now C(()); if a == X {{ sell(l) }} else {{ sell(l) + 1.USD }} }});"
    ));
    refuse(
        &format!(
            "{LOT}{policy}report r = {{ let l = grant(); under(CDT, EU, C, {{ let a = decide @ now C(()); sell(l) }}) }};"
        ),
        Code::ELinear,
        "l",
    );
    refuse(
        &format!("{LOT}report r = {{ let l = grant(); expected(sell(l)) }};"),
        Code::ELinear,
        "l",
    );
}

#[test]
fn only_the_defining_module_issues_resources() {
    let bank =
        "pub unit Share; pub linear struct Lot { shares: Share } pub fn issue() -> Lot { Lot { shares: 1.Share } }
        pub fn close(l: Lot) -> Share { let Lot { shares } = l; shares }";
    accept_files(
        &[
            ("m.omn", "import \"bank.omn\" as bank; report r = bank.close(bank.issue());"),
            ("bank.omn", bank),
        ],
        &[],
    );
    refuse_files(
        &[
            (
                "m.omn",
                "import \"bank.omn\" as bank; report r = bank.close(bank.Lot { shares: 1.bank.Share });",
            ),
            ("bank.omn", bank),
        ],
        Code::ELinear,
        "bank.Lot { shares: 1.bank.Share }",
    );
}

// ---- uncertain constants and updates --------------------------------------

#[test]
fn a_range_guess_is_one_hidden_draw() {
    let cost = "let cost = guess(uniform(1.USD, 2.USD), \"bounds\"); ";
    accept(&format!("{cost}report r = expected(cost + cost);"));
    accept("let fee = guess(lognormal90(1.USD, 2.USD), \"fees\"); report r = expected(fee);");
    refuse(
        &format!("{cost}{TRADE}report r = under(CDT, EU, Go, pay(decide @ day Go(cost > 1.USD)));"),
        Code::EClairvoyance,
        "cost > 1.USD",
    );
    refuse(
        "let c = guess(uniform(2.USD, 1.USD), \"bounds\"); report r = 1;",
        Code::ERefinement,
        "uniform(2.USD, 1.USD)",
    );
    refuse(
        &format!("{cost}check exact c {{ cost > 0 }}"),
        Code::EType,
        "guess(uniform(1.USD, 2.USD), \"bounds\")",
    );
}

#[test]
fn conjugate_updates() {
    let log = "data Xs: List<Real>; provide Xs = [2]; ";
    accept(&format!(
        "{log}fn p() -> Dist<Real> {{ let q = Normal(0, 1); update q from Xs using Normal(1) }} report r = mean(p());"
    ));
    // A mean over probabilities is still a mean.
    accept(&format!(
        "{log}report r = {{ let q = Beta(1, 1); mean(update q from Xs using Normal(1)) }};"
    ));
    refuse(
        &format!(
            "{log}report r = {{ let q = Normal(0, 1); mean(update q from Xs using Normal(0)) }};"
        ),
        Code::ERefinement,
        "0",
    );
}

const LOGS: &str = "data Flips: List<Bool>; provide Flips = [true];
data Counts: List<Int>; provide Counts = [3];
let coin = Categorical([guess(0.2, \"low\"), guess(0.8, \"high\")], guess(simplex([0.5, 0.5]), \"two coins\"));
";

fn update(prior: &str, log: &str, likelihood: &str) -> String {
    format!("{LOGS}report r = {{ let q = {prior}; mean(update q from {log} using {likelihood}) }};")
}

#[test]
fn any_law_that_fits_the_parameter_is_a_prior() {
    for prior in ["Uniform01()", "coin", "Beta(1, 1)", "UniformInt(0, 1)"] {
        accept(&update(prior, "Flips", "Bernoulli"));
    }
    for prior in ["Gamma(2, 1)", "uniform(0, guess(9, \"cap\"))", "coin", "Beta(1, 1)"] {
        accept(&update(prior, "Counts", "Poisson"));
    }
    accept(&format!(
        "{LOGS}data Seen: List<Real>; provide Seen = [1]; report r = {{ let q = uniform(-1, 1); mean(update q from Seen using Normal(1)) }};"
    ));
    // A declared type is proof enough, and a posterior is a prior again.
    accept(&format!(
        "{LOGS}fn learn(q: Dist<Prob>) -> Dist<Prob> {{ update q from Flips using Bernoulli }}
        report r = mean(learn(learn(coin)));"
    ));
    accept(&format!(
        "{LOGS}fn once() -> Dist<Prob> {{ Categorical([guess(0.2, \"l\"), guess(0.8, \"h\")], guess(simplex([0.5, 0.5]), \"w\")) }}
        report r = {{ let q = update coin from Flips using Bernoulli;
            mean(update q from Flips using Bernoulli) }};"
    ));
}

#[test]
fn a_prior_must_fit_its_likelihood() {
    for prior in ["Normal(0, 1)", "Gamma(2, 1)", "uniform(0, guess(9, \"cap\"))", "Bernoulli(1)"] {
        refuse(&update(prior, "Flips", "Bernoulli"), Code::EType, "q");
    }
    for prior in ["Normal(0, 1)", "uniform(-1, 1)", "UniformInt(-1, 1)"] {
        refuse(&update(prior, "Counts", "Poisson"), Code::EType, "q");
    }
    refuse(&update("1", "Flips", "Bernoulli"), Code::EType, "q");
}

#[test]
fn exact_checks_take_conjugate_and_finite_posteriors() {
    let exact = |prior: &str, log: &str, likelihood: &str| {
        format!(
            "{LOGS}check exact c {{ let q = {prior}; mean(update q from {log} using {likelihood}) >= 0 }}"
        )
    };
    accept(&exact("Beta(1, 1)", "Flips", "Bernoulli"));
    accept(&exact("coin", "Flips", "Bernoulli"));
    refuse(
        &exact("Beta(1, 1)", "Counts", "Poisson"),
        Code::EType,
        "update q from Counts using Poisson",
    );
}

// ---- comparisons without a named theory ----------------------------------

#[test]
fn compare_actions_needs_a_model_where_the_theories_agree() {
    let model = "policy P(v: Unit) -> Trade { Pass }
        fn predicted() -> Trade { shadow(P, ()) }
        fn plain() -> Rat { pay(decide @ day P(())) }
        fn linked() -> Rat { if predicted() == decide @ day P(()) { 1 } else { 0 } }
        ";
    accept(&format!("{TRADE}{model}report r = compare_actions(EU, P, plain());"));
    accept(&format!("{TRADE}{model}report r = under(CDT, EU, P, linked());"));
    accept(&format!(
        "{TRADE}{model}report r = compare_actions(EU, P, plain() + pay(natural(P, predicted())));"
    ));
    for body in ["linked()", "plain() + pay(shadow(P, ()))"] {
        let call = format!("compare_actions(EU, P, {body})");
        refuse(&format!("{TRADE}{model}report r = {call};"), Code::EPolicy, &call);
    }
    accept(&format!("{TRADE}{model}reject \"E-POLICY\" {{ compare_actions(EU, P, linked()) }}"));
}

// ---- credal sets ---------------------------------------------------------

const URN: &str = "enum Mix { BlackRich, YellowRich } enum Market { Up, Down }
policy P(v: Unit) -> Bool { false }
fn one() -> Rat { if decide @ now P(()) == (scenario(Mix) == BlackRich) { 1 } else { 0 } }
fn two() -> Rat { let x = one(); if scenario(Market) == Up { x } else { 0 } }
";

fn urn(axes: &str, bounds: &str, model: &str) -> String {
    format!(
        "{URN}credal C({axes}) because \"draw records\" {{ {bounds} }}
        report r = best(under(CDT, EAdmissible(C), P, {model}));"
    )
}

#[test]
fn a_credal_set_bounds_the_open_scenarios() {
    let bounds = "BlackRich >= 3 / 5, BlackRich <= 4 / 5";
    accept(&urn("Mix", bounds, "one()"));
    accept(&urn("Mix", "2 * BlackRich - YellowRich / 2 == 1, -(BlackRich) <= 0", "one()"));
    accept(&urn("Mix, Market", "(BlackRich, Down) + (BlackRich, Up) >= 1 / 2", "two()"));
    accept(&urn("Market, Mix", "(Down, BlackRich) == 1", "two()"));
    let short = format!(
        "{URN}credal C(Mix) because \"records\" {{ {bounds} }}
        report r = best(compare_actions(EAdmissible(C), P, one()));"
    );
    let checked = accept_files(&[("m.omn", &short)], &[]);
    let typed = checked.typed.unwrap();
    let source = typed.ledger.iter().position(|s| s.id == "m.C").unwrap();
    assert_eq!(typed.ledger[source].detail, "records");
    let graph = typed.graphs[0].as_ref().unwrap();
    let cited = graph.nodes.iter().any(|n| n.sources.contains(&(source as u32)));
    assert!(cited, "the set's source is missing from the graph");
}

#[test]
fn a_credal_set_is_imported_by_name() {
    accept_files(
        &[
            (
                "m.omn",
                "import \"urn.omn\" as urn; policy P(v: Unit) -> Bool { false }
                fn win() -> Rat { if decide @ now P(()) == (scenario(urn.Mix) == urn.A) { 1 } else { 0 } }
                report r = best(under(FDT, EAdmissible(urn.C), P, win()));",
            ),
            ("urn.omn", "pub enum Mix { A, B } pub credal C(Mix) because \"r\" { A >= 1 / 2 }"),
        ],
        &[],
    );
}

#[test]
fn bad_credal_sets_are_refused() {
    let refused = |bounds: &str, code, at: &str| refuse(&urn("Mix", bounds, "one()"), code, at);
    refused("BlackRich >= 4 / 5, BlackRich <= 3 / 5", Code::ERefinement, "C");
    refused("BlackRich >= 2", Code::ERefinement, "C");
    refused("BlackRich > 0", Code::EType, "BlackRich > 0");
    refused("BlackRich >= 0 && BlackRich <= 1", Code::EType, "BlackRich >= 0 && BlackRich <= 1");
    refused("BlackRich * YellowRich >= 0", Code::EType, "BlackRich * YellowRich");
    refused("1 / BlackRich >= 0", Code::EType, "1 / BlackRich");
    refused("BlackRich >= 1 / 0", Code::ENumeric, "1 / 0");
    refused("Up >= 0", Code::EScenario, "Up");
    refused("(BlackRich, Up) >= 0", Code::EScenario, "(BlackRich, Up)");
    refused("GreenRich >= 0", Code::EName, "GreenRich");
    refuse(&urn("Mix, Market", "BlackRich >= 0", "two()"), Code::EScenario, "BlackRich");
    refuse(&urn("Mix, Mix", "(BlackRich, BlackRich) >= 0", "one()"), Code::EScenario, "Mix");
    refuse(
        &format!("{URN}credal C(Mix) because \" \" {{ BlackRich >= 0 }}"),
        Code::EProvenance,
        "C",
    );
}

#[test]
fn a_credal_set_names_exactly_the_open_scenarios() {
    let rule = "EAdmissible(C)";
    refuse(&urn("Mix", "BlackRich >= 0", "two()"), Code::EScenario, rule);
    refuse(&urn("Mix, Market", "(BlackRich, Up) >= 0", "one()"), Code::EScenario, rule);
    accept(&urn("Mix", "BlackRich >= 0", "one()"));
    // A stratified axis is no longer open.
    accept(&format!(
        "{URN}credal C(Mix) because \"records\" {{ BlackRich >= 0 }}
        report r = by_scenario(Market, best(under(CDT, EAdmissible(C), P, two())));"
    ));
    refuse(
        &format!("{URN}report r = best(under(CDT, EAdmissible(P), P, one()));"),
        Code::EType,
        "P",
    );
}

// ---- reject blocks -------------------------------------------------------

#[test]
fn reject_blocks_are_judged() {
    accept("unit Share; reject \"E-UNIT\" { 1.USD + 1.Share }");
    accept("reject \"E-NAME\" { missing }");
    refuse(
        "reject \"E-UNIT\" { 1.USD + 1.USD }",
        Code::ECheck,
        "reject \"E-UNIT\" { 1.USD + 1.USD }",
    );
    let checked = run(&[("m.omn", "unit Share; reject \"E-TYPE\" { 1.USD + 1.Share }")]);
    let codes: Vec<Code> = checked.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(codes.len(), 2, "{}", shown(&checked));
    assert!(codes.contains(&Code::ECheck) && codes.contains(&Code::EUnit));
}

#[test]
fn a_fold_takes_its_type_from_the_step() {
    accept(
        "fn first(days: List<Date>) -> Option<Date> {
            let found = fold(days, None, |done, day| match done { Some(d) => done, None => Some(day) });
            found
        } report r = first([date(\"2030-01-01\")]);",
    );
}

#[test]
fn censored_values_do_not_compare_with_dates() {
    refuse(
        "fn done(x: By<Date, Date>) -> Bool { x < date(\"2030-01-01\") } report r = 1;",
        Code::EHorizon,
        "x",
    );
}

#[test]
fn a_match_depends_on_every_pattern_it_tests() {
    const STATE: &str = "enum State { Good, Bad }
        fn state() -> State { if demand() { Good } else { Bad } }
        policy See(view: Bool) -> Trade { Pass }";
    let act = |seen: &str| {
        format!(
            "{TRADE}{STATE} report r = under(CDT, EU, See, {{
                let seen = {seen}; pay(decide @ day See(seen))
            }});"
        )
    };
    // The outer constructor is known. What it holds is not.
    for seen in [
        "match Some(state()) { Some(Good) => true, Some(Bad) => false, None => false }",
        "match Some((1, state())) { Some((_, Good)) => true, Some((_, Bad)) => false, None => true }",
        "match (1, state()) { (_, Good) => true, (_, Bad) => false }",
        "match Some(if demand() { Some(1) } else { None }) {
            Some(Some(_)) => true, Some(None) => false, None => false
        }",
    ] {
        refuse(&act(seen), Code::EClairvoyance, "seen");
    }
    // A pattern that looks at nothing reveals nothing.
    for seen in [
        "match Some(state()) { Some(_) => true, None => false }",
        "match (true, state()) { (known, _) => known }",
    ] {
        accept(&act(seen));
    }
}

#[test]
fn folds_over_computed_dates_settle() {
    const HIT: &str =
        "fn hit(d: Date) -> Bool { sample((\"hit\", d), Bernoulli(guess(0.5, \"even\")), d) }
        enum Trade { Buy, Pass } policy Go(view: Bool) -> Trade { Pass }";
    let checked = run(&[(
        "m.omn",
        &format!(
            "{HIT} fn walk(start: Date) -> Date {{
                fold([1, 2, 2], start, |x, n| if hit(x) {{ x + 1.Days }} else {{
                    x + (if hit(x + 1.Days) {{ 1.Days }} else {{ 2.Days }})
                }})
            }}
            report r = probability(walk(now) < date(\"2030-01-31\"));"
        ),
    )]);
    let text = shown(&checked);
    assert!(checked.typed.is_none());
    assert_eq!(checked.diagnostics.len(), 1, "{text}");
    assert!(text.contains("a computed date") && text.len() < 1_000, "{text}");

    // The dates of two steps have one name but no known order.
    refuse(
        "fn walk() -> Bool {
            let end = fold([1, 2], (now, false), |s, n| {
                let (day, seen) = s;
                let next = if n == 1 { day + 1.Days } else { day - 2.Days };
                (next, sample((\"k\", n), Bernoulli(if seen { 1 } else { 0 }), next))
            });
            let (_, seen) = end;
            seen
        }
        report r = probability(walk());",
        Code::EClairvoyance,
        "Bernoulli(if seen { 1 } else { 0 })",
    );
    // A long shift through a wide state takes many rounds, and is still seen.
    let names: Vec<String> = (0..40).map(|i| format!("a{i}")).collect();
    let falses = vec!["false"; 40].join(", ");
    refuse(
        &format!(
            "{TRADE} report r = under(CDT, EU, Go, {{
                let end = fold([1, 2], ({falses}), |s, n| {{
                    let ({}) = s; ({}, demand())
                }});
                let ({}) = end;
                pay(decide @ day Go(a0))
            }});",
            names.join(", "),
            names[1..].join(", "),
            names.join(", "),
        ),
        Code::EClairvoyance,
        "a0",
    );
}

#[test]
fn short_circuits_guard_like_if() {
    const SEEN: &str = "measure(scan, \"s\", lesion(), day)";
    // Skipping a reading on a later fact would tell that fact to its date.
    for body in [
        format!("demand() || {SEEN}"),
        format!("demand() && {SEEN}"),
        format!("if demand() {{ true }} else {{ {SEEN} }}"),
    ] {
        refuse(&format!("{TRADE}report r = probability({body});"), Code::EClairvoyance, SEEN);
    }
    // Reading first is fine, and so is a guard known by then.
    for body in
        [format!("{{ let seen = {SEEN}; demand() || seen }}"), format!("{SEEN} || demand()")]
    {
        let source = format!("{TRADE}report r = probability({body});");
        accept_files(&[("m.omn", &source)], &[Code::WDeclassify]);
    }
    refuse(
        &format!(
            "{TRADE}report r = under(CDT, EU, Go, if demand() && decide @ day Go(true) == Buy {{ 1 }} else {{ 0 }});"
        ),
        Code::EClairvoyance,
        "decide @ day Go(true)",
    );
}

// ---- fixed values: tail shares, grids and learning logs -------------------

const SALE: &str = "policy Sell(price: Rat) -> Bool { false }
let quote = guess(1.5, \"quote\");
fn rule(t: Rat, price: Rat) -> Bool { price > t }
fn gain() -> Rat { if decide @ now Sell(quote) { quote } else { 0 } }
fn coin() -> Bool { sample(\"c\", Bernoulli(guess(0.5, \"coin\")), latent) }
type TailShare = Rat where 0 < self && self <= 1;
data Tail: TailShare; provide Tail = 1;
";

#[test]
fn a_tail_share_is_part_of_the_row() {
    let ranked = |needs: &str| {
        format!(
            "{SALE}fn ranked() -> Rat {needs} {{
                value(under(CDT, CVaR(Tail), Grid(Sell, [0, 1], rule), gain())) }}
            report r = ranked();"
        )
    };
    accept(&ranked("needs { Data<Tail> }"));
    refuse(&ranked("needs { Sample }"), Code::EEffect, "ranked");
}

#[test]
fn grid_parameters_are_distinct_and_fixed() {
    let under = |params: &str| {
        format!("{SALE}report r = value(under(CDT, EU, Grid(Sell, {params}, rule), gain()));")
    };
    accept(&under("[0, Tail]"));
    accept(&under("[0, expected(if coin() { 1 } else { 2 })]"));
    refuse(&under("[Tail, 1, 1]"), Code::EPolicy, "1");
    let drawn = "[0, if coin() { 1 } else { 2 }]";
    refuse(&under(drawn), Code::EPolicy, drawn);
    let through_a_local = format!(
        "{SALE}report r = {{ let t = if coin() {{ 1 }} else {{ 2 }};
            value(under(CDT, EU, Grid(Sell, [0, t], rule), gain())) }};"
    );
    refuse(&through_a_local, Code::EPolicy, "[0, t]");
    let through_a_helper = format!(
        "{SALE}fn ranked(t: Rat) -> Rat {{ value(under(CDT, EU, Grid(Sell, [0, t], rule), gain())) }}
        report r = ranked(if coin() {{ 1 }} else {{ 2 }});"
    );
    refuse(&through_a_helper, Code::EPolicy, "if coin() { 1 } else { 2 }");
}

#[test]
fn a_normal_update_keeps_its_units() {
    let program = |log: &str, variance: &str| {
        format!(
            "data Xs: List<{log}>; provide Xs = [];
            let squared = guess(4.USD * 1.USD, \"noise\");
            let linear = guess(4.USD, \"noise\");
            let plain = guess(4, \"noise\");
            report r = {{ let q = Normal(0.USD, 1.USD * 1.USD); mean(update q from Xs using Normal({variance})) }};"
        )
    };
    accept(&program("USD", "squared"));
    refuse(&program("Real", "squared"), Code::EType, "Xs");
    refuse(&program("USD", "plain"), Code::EUnit, "plain");
    refuse(&program("USD", "linear"), Code::EUnit, "linear");
}

#[test]
fn a_categorical_prior_is_exact_only_for_bernoulli_data() {
    let exact = |log: &str, likelihood: &str| {
        format!("{LOGS}check exact c {{ mean(update coin from {log} using {likelihood}) >= 0 }}")
    };
    accept(&exact("Flips", "Bernoulli"));
    refuse(&exact("Counts", "Poisson"), Code::EType, "update coin from Counts using Poisson");
}

#[test]
fn a_log_is_the_same_in_every_world() {
    let head = "fn coin() -> Bool { sample(\"c\", Bernoulli(guess(0.5, \"coin\")), latent) }
        data Flips: List<Bool>; provide Flips = [true];
        fn learned(log: List<Bool>) -> Prob { let q = Beta(1, 1); mean(update q from log using Bernoulli) }
        ";
    let program = |rest: &str| format!("{head}{rest}");
    accept(&program("report r = learned(Flips);"));
    accept(&program("report r = learned([probability(coin()) > guess(0.5, \"half\")]);"));
    let inline = "report r = { let log = [coin()]; let q = Beta(1, 1); mean(update q from log using Bernoulli) };";
    refuse(&program(inline), Code::EEffect, "log");
    let helper = "fn draws() -> List<Bool> { [coin()] }
        report r = { let log = draws(); let q = Beta(1, 1); mean(update q from log using Bernoulli) };";
    refuse(&program(helper), Code::EEffect, "log");
    refuse(&program("report r = learned([coin()]);"), Code::EEffect, "[coin()]");
    let nested = "fn outer(seen: List<Bool>) -> Prob { learned(seen) } report r = outer([coin()]);";
    refuse(&program(nested), Code::EEffect, "[coin()]");
    let folded = "report r = learned(fold(Flips, [], |all, x| if coin() { [x] } else { all }));";
    refuse(
        &program(folded),
        Code::EEffect,
        "fold(Flips, [], |all, x| if coin() { [x] } else { all })",
    );
}

#[test]
fn a_known_variance_reaches_the_fit_in_the_graph() {
    let checked = accept_files(
        &[(
            "m.omn",
            "data Xs: List<Real>; provide Xs = [2];
            report r = { let q = Normal(0, 1); mean(update q from Xs using Normal(guess(1, \"noise\"))) };",
        )],
        &[],
    );
    let typed = checked.typed.unwrap();
    let graph = typed.graphs.iter().flatten().next().unwrap();
    let fit = graph.nodes.iter().find(|n| n.symbol == "update").unwrap();
    assert!(fit.inputs.iter().any(|i| i.port == "variance"));
}

// ---- record updates ------------------------------------------------------

const FUND: &str = "struct Fund { cash: USD, bonds: USD, target: Prob }\n\
    let start = Fund { cash: fact(5.USD, \"ledger\"), bonds: guess(7.USD, \"mark\"), target: 0 };\n";

#[test]
fn an_update_keeps_the_other_fields() {
    accept(&format!("{FUND} report r = (Fund {{ ..start, cash: 1.USD, target: 1 }}).bonds;"));
    accept(&format!(
        "{FUND} fn spend(f: Fund, x: USD) -> Fund {{ Fund {{ ..f, cash: f.cash - x }} }} \
         report r = spend(spend(start, 1.USD), 2.USD).cash;"
    ));
    // The base is any expression of the right type, and it runs once.
    accept(&format!(
        "{FUND} report r = (Fund {{ ..if start.cash > 0.USD {{ start }} else {{ start }}, cash: 0.USD }}).cash;"
    ));
}

/// The source of a field that was replaced is gone, and the others stay apart.
#[test]
fn an_update_tracks_each_field_alone() {
    let read = |field: &str, contract: &str| {
        format!(
            "{FUND} fn f(x: Fund) -> USD / {contract} {{ x.{field} }} \
             report r = f(Fund {{ ..start, cash: preference(1.USD, \"taste\") }});"
        )
    };
    accept(&read("bonds", "{Guess}"));
    accept(&read("cash", "{Preference}"));
    let checked = run(&[("m.omn", &read("cash", "{Guess}"))]);
    assert_eq!(checked.diagnostics[0].code, Code::EProvenance, "{}", shown(&checked));
    let checked = run(&[("m.omn", &read("bonds", "{Fact}"))]);
    assert_eq!(checked.diagnostics[0].code, Code::EProvenance, "{}", shown(&checked));
}

/// A date in one field does not make the others late.
#[test]
fn an_update_keeps_dates_apart() {
    let text = |field: &str| {
        format!(
            "enum Act {{ A, B }} struct S {{ known: Bool, late: Bool }} \
             policy P(v: Bool) -> Act {{ if v {{ A }} else {{ B }} }} \
             let early = date(\"2030-02-01\"); let end = date(\"2030-03-01\"); \
             fn go() -> Real {{ let s = S {{ known: true, late: true }}; \
             let s = S {{ ..s, late: sample(\"k\", Bernoulli(guess(0.5, \"g\")), end) }}; \
             let a = decide @ early P(s.{field}); if a == A {{ 1 }} else {{ 0 }} }} \
             report r = compare_actions(EU, P, go());"
        )
    };
    accept(&text("known"));
    let checked = run(&[("m.omn", &text("late"))]);
    assert_eq!(checked.diagnostics[0].code, Code::EClairvoyance, "{}", shown(&checked));
}

#[test]
fn a_bad_update_is_refused() {
    let one = |update: &str| format!("unit Share; {FUND} report r = ({update}).cash;");
    refuse(&one("Fund { ..start, cash: 1.USD, cash: 2.USD }"), Code::EName, "cash");
    refuse(&one("Fund { ..start, gold: 1.USD }"), Code::EType, "1.USD");
    refuse(&one("Fund { ..start, cash: 1.Share }"), Code::EUnit, "1.Share");
    refuse(&one("Fund { ..2.USD, cash: 1.USD }"), Code::EType, "2.USD");
}

#[test]
fn an_update_never_copies_a_resource() {
    let text = "unit Share; linear struct Lot { shares: Share, basis: USD } \
        fn f(l: Lot) -> Lot { Lot { ..l, basis: 0.USD } } \
        report r = 1;";
    refuse(text, Code::ELinear, "Lot { ..l, basis: 0.USD }");
}

// ---- positions -----------------------------------------------------------

const TABLE: &str = "struct Row { stocks: Prob, bonds: Prob }
let rows = [Row { stocks: guess(0.1, \"a\"), bonds: fact(0.05, \"b\") }, Row { stocks: guess(0.2, \"a\"), bonds: fact(0.04, \"b\") }];
let xs = fact([0.1, 0.2, 0.3], \"a table\");
let w = fact(simplex([0.5, 0.25, 0.25]), \"weights\");
data Log: List<Prob>; provide Log = [0.5];
fn at(i: Int) -> Int { i }
";

fn table(expr: &str) -> String {
    format!("{TABLE}report r = {{ {expr} }};")
}

#[test]
fn an_index_in_bounds_is_strict() {
    for expr in [
        "xs[2]",
        "[1, 2][1]",
        "xs[len(xs) - 1]",
        "expected(xs[sample(\"i\", UniformInt(0, 2), latent)])",
        "expected(xs[sample(\"i\", UniformInt(0, 1), latent) + 1])",
        "expected(xs[sample(\"i\", UniformIndex(xs), latent)])",
        "expected(xs[sample(\"i\", WeightedIndex(xs, w), latent)])",
        // The hook's length is known only at run time.
        "expected(Log[sample(\"i\", UniformIndex(Log), latent)])",
        "expected({ let same = Log; let i = sample(\"i\", UniformIndex(same), latent); Log[i] })",
        "let i = at(2); if i >= 0 && i < len(xs) { xs[i] } else { 0 }",
        "months(date(\"2030-01-01\"), date(\"2030-12-01\"))[month(now) - 1]",
        "expected(concat(xs, xs)[sample(\"i\", UniformInt(0, 2), latent) + len(xs)])",
        // A row of literals keeps the bounds of its literals.
        "let p: Prob = xs[sample(\"i\", UniformIndex(xs), latent)]; expected(p)",
    ] {
        accept(&table(expr));
    }
}

#[test]
fn an_index_without_proof_is_refused() {
    for (expr, at) in [
        ("xs[3]", "3"),
        ("xs[-1]", "-1"),
        ("Log[0]", "0"),
        ("xs[at(1)]", "at(1)"),
        (
            "expected(xs[sample(\"i\", UniformIndex(Log), latent)])",
            "sample(\"i\", UniformIndex(Log), latent)",
        ),
        (
            "expected(Log[sample(\"i\", UniformIndex(xs), latent)])",
            "sample(\"i\", UniformIndex(xs), latent)",
        ),
        // One past a proved position is no longer proved.
        (
            "expected(Log[sample(\"i\", UniformIndex(Log), latent) + 1])",
            "sample(\"i\", UniformIndex(Log), latent) + 1",
        ),
        ("let i = at(1); if i < len(xs) { xs[i] } else { 0 }", "i"),
    ] {
        let source = table(expr);
        let checked = run(&[("m.omn", &source)]);
        assert!(shown(&checked).contains("Use `get(xs, i)`"), "{expr}: {}", shown(&checked));
        refuse(&source, Code::ERefinement, at);
    }
}

#[test]
fn a_law_over_positions_needs_a_list_and_its_weights() {
    refuse(
        &table("let none: List<Int> = []; expected(sample(\"i\", UniformIndex(none), latent))"),
        Code::ERefinement,
        "none",
    );
    refuse(&table("expected(sample(\"i\", WeightedIndex(rows, w), latent))"), Code::EType, "w");
    refuse(&table("expected(sample(\"i\", WeightedIndex(xs, xs), latent))"), Code::EType, "xs");
    refuse(&table("expected(sample(\"i\", UniformIndex(w), latent))"), Code::EType, "w");
    // Outcomes stay distinct. Positions of equal rows are distinct already.
    refuse(
        &table("expected(sample(\"i\", Categorical([1, 1, 2], w), latent))"),
        Code::ERefinement,
        "1",
    );
    accept(&table(
        "let same = [1, 1, 2]; expected(same[sample(\"i\", WeightedIndex(same, w), latent)])",
    ));
}

#[test]
fn a_position_keeps_the_sources_of_its_item() {
    let bonds = |from: &str, result: &str| {
        format!("{TABLE}fn f() -> Prob / {{{from}}} {{ {result} }} report r = expected(f());")
    };
    let drawn = "rows[sample(\"i\", UniformIndex(rows), latent)]";
    accept(&bonds("Fact", &format!("{drawn}.bonds")));
    refuse(&bonds("Fact", &format!("{drawn}.stocks")), Code::EProvenance, "Prob / {Fact}");
    accept(&bonds("Fact, Guess", &format!("{drawn}.stocks")));
    // The choice of row is part of what the value rests on.
    let chosen = "rows[sample(\"i\", UniformInt(0, guess(1, \"last\")), latent)].bonds";
    refuse(&bonds("Fact", chosen), Code::EProvenance, "Prob / {Fact}");
    // Whether a row exists says nothing about what it holds.
    accept(&bonds("Fact", "match get(rows, 1) { Some(row) => row.bonds, None => 0 }"));
    accept(&bonds("Preference", "match get(rows, 1) { Some(_) => 1, None => 0 }"));
}

#[test]
fn a_window_must_fit() {
    let boot = |list: &str, count: &str| {
        table(&format!("expected(sum(bootstrap_window(\"b\", {list}, {count}, latent)))"))
    };
    for count in ["1", "2", "len(xs)"] {
        accept(&boot("xs", count));
    }
    // Lengths known only at run time are checked there.
    accept(&boot("Log", "2"));
    accept(&boot("xs", "at(2)"));
    refuse(&boot("xs", "0"), Code::ERefinement, "0");
    refuse(&boot("xs", "len(xs) + 1"), Code::ERefinement, "len(xs) + 1");
    refuse(&boot("xs", "true"), Code::EType, "true");
    accept(&table("window(xs, 1, 2)[1]"));
    accept(&table("window(xs, 0, 0)"));
    refuse(&table("window(xs, 2, 2)"), Code::ERefinement, "2");
    refuse(&table("window(xs, -1, 1)"), Code::ERefinement, "-1");
    refuse(&table("window(xs, 1, 2)[2]"), Code::ERefinement, "2");
    let series = "data S: Series<Prob>; report r = len({});";
    refuse(&series.replace("{}", "window(S, 0, 1)"), Code::EType, "S");
    accept(&series.replace("{}", "window(as_of_cut(S, now), 0, 1)"));
}

#[test]
fn a_window_keeps_the_sources_of_its_rows() {
    let field = |from: &str, count: &str, field: &str| {
        format!("{TABLE}fn f() -> Prob / {{{from}}} {{ bootstrap_window(\"b\", rows, {count}, latent)[0].{field} }}
        report r = expected(f());")
    };
    let bound = "Prob / {Fact}";
    accept(&field("Fact", "1", "bonds"));
    refuse(&field("Fact", "1", "stocks"), Code::EProvenance, bound);
    accept(&field("Fact, Guess", "1", "stocks"));
    // The length of the block is an input like any other.
    refuse(&field("Fact", "guess(2, \"block\")", "bonds"), Code::EProvenance, bound);
}

#[test]
fn a_window_drawn_for_later_is_hidden_until_then() {
    let ask = |event: &str| {
        format!("{TRADE}let days = fact([true, false, true], \"past\");
        report r = under(CDT, EU, Go, pay(decide @ now Go(bootstrap_window(\"b\", days, 1, {event})[0])));")
    };
    accept(&ask("now"));
    for event in ["later", "latent"] {
        let checked = run(&[("m.omn", &ask(event))]);
        let codes: Vec<Code> = checked.diagnostics.iter().map(|d| d.code).collect();
        assert_eq!(codes, [Code::EClairvoyance], "{}", shown(&checked));
    }
}

#[test]
fn a_list_of_resources_has_no_index() {
    let lots =
        format!("{LOT}fn f() -> USD {{ let lots = [grant()]; sell(lots[0]) }} report r = f();");
    refuse(&lots, Code::ELinear, "lots");
}

/// A function may stand above the enum whose constructors it uses.
#[test]
fn a_constructor_is_checked_above_its_enum() {
    let toss = |reply: &str| {
        format!(
            "fn toss(p: Prob) -> Bool {{ sample(\"k\", {reply}, latent) }}
        report a = probability(toss(1)); enum Reply {{ Pay, Refuse }}"
        )
    };
    accept(&toss("Bernoulli(p)"));
    refuse(&toss("Refuse(p)"), Code::EType, "Refuse(p)");
    refuse(&toss("Refuse"), Code::EType, "Refuse");
    // What a constructor holds decides whether the enum may be copied.
    let twice = "fn twice(h: Held) -> List<Held> { [h, h] }
        enum Held { One(Lot), Nothing } linear struct Lot { n: Int } report a = 1;";
    refuse(twice, Code::ELinear, "h");
}

#[test]
fn a_scan_or_map_has_one_result_per_item() {
    accept(&table("scan(xs, 0, |a, x| a + x)[2]"));
    refuse(&table("scan(xs, 0, |a, x| a + x)[3]"), Code::ERefinement, "3");
    accept(&table("map(xs, |x| x / 2)[2]"));
    refuse(&table("map(xs, |x| x / 2)[3]"), Code::ERefinement, "3");
    accept(&table("sum(map(Log, |x| 1 - x))"));
    // A length known only at run time proves no index.
    refuse(&table("map(Log, |x| x)[0]"), Code::ERefinement, "0");
    // The state keeps the type of the start, and dates may differ from it.
    let pair = "|s, x| { let (t, day) = s; (t + x, day + 1.Days) }";
    accept(&table(&format!("let (t, _) = scan([1, 2], (0, now), {pair})[0]; t")));
    accept(
        "fn f(xs: List<Rat>) -> List<USD> { map(xs, |x| x * 1.USD) } report r = sum(f([1, 2]));",
    );
}

#[test]
fn a_scan_or_map_refuses_what_it_cannot_walk() {
    for (expr, at) in [
        ("map(now, |x| x)", "now"),
        ("scan(now, 0, |a, x| a)", "now"),
        ("map(xs, 1)", "1"),
        ("map(xs, |a, x| a)", "|a, x| a"),
        ("scan(xs, 0, |x| x)", "|x| x"),
        ("scan(xs, 0, |a, x| true)", "true"),
    ] {
        refuse(&table(expr), Code::EType, at);
    }
    // A list of every state would hold one resource many times.
    let lots = |expr: &str| format!("{LOT}report r = len({expr});");
    refuse(&lots("map([grant()], |l| sell(l))"), Code::ELinear, "[grant()]");
    refuse(&lots("map([1, 2], |n| grant())"), Code::ELinear, "|n| grant()");
    refuse(&lots("scan([1, 2], grant(), |l, n| l)"), Code::ELinear, "|l, n| l");
    let twice = format!("{LOT}report r = {{ let l = grant(); map([1, 2], |n| sell(l)) }};");
    refuse(&twice, Code::ELinear, "l");
}

/// As in `fold`, a result carries every source of the items it passed.
#[test]
fn a_scan_or_map_keeps_the_sources_of_its_items() {
    let ask = |from: &str, expr: &str| {
        format!("{TABLE}fn f() -> Rat / {{{from}}} {{ {expr}[0] }} report r = expected(f());")
    };
    let start = |kind: &str| format!("scan([1, 2], {kind}(0.5, \"c\"), |_, _| fact(0.5, \"c\"))");
    accept(&ask("Fact", "map(xs, |x| x)"));
    accept(&ask("Fact", &start("fact")));
    for expr in ["map(rows, |r| r.bonds)", &start("guess")] {
        accept(&ask("Fact, Guess", expr));
        refuse(&ask("Fact", expr), Code::EProvenance, "Rat / {Fact}");
    }
}

/// Seeing any step means seeing the draws behind all of them.
#[test]
fn a_scan_or_map_is_as_hidden_as_its_steps() {
    let ask = |walk: &str, event: &str| {
        let coin = format!("sample((\"c\", k), Bernoulli(guess(0.5, \"fair\")), {event})");
        let expr = walk.replace("coin", &coin);
        format!(
            "{}report r = under(CDT, EU, Go, pay(decide @ now Go({expr}[0])));",
            TRADE.replace("sensor scan", "sensor look")
        )
    };
    for walk in ["map([1, 2], |k| coin)", "scan([1, 2], false, |s, k| s || coin)"] {
        accept(&ask(walk, "now"));
        let checked = run(&[("m.omn", &ask(walk, "latent"))]);
        let codes: Vec<Code> = checked.diagnostics.iter().map(|d| d.code).collect();
        assert_eq!(codes, [Code::EClairvoyance], "{}", shown(&checked));
    }
}

/// An uncertain constant lies wherever its range does.
#[test]
fn a_range_bounds_what_it_draws() {
    let ask = |ty: &str, range: &str| {
        format!(
            "type Cost = USD where self >= 1.USD; type Some5 = Real where 0 < self && self <= 5;
             let x: {ty} = guess({range}, \"range\"); report r = x;"
        )
    };
    for (ty, range) in [
        ("Prob", "uniform(0.02, 0.04)"),
        ("Prob", "uniform(0, 1)"),
        ("Cost", "uniform(1.USD, 4.USD)"),
        ("Some5", "uniform(0.1, 5)"),
        ("Real", "uniform(-3, 5)"),
    ] {
        accept(&ask(ty, range));
    }
    for (ty, range) in [
        ("Prob", "uniform(-0.1, 0.5)"),
        ("Prob", "uniform(0.5, 1.2)"),
        ("Prob", "uniform(2, 3)"),
        ("Prob", "lognormal90(0.1, 0.2)"),
        ("Cost", "uniform(0.USD, 4.USD)"),
        ("Some5", "uniform(0, 5)"),
        ("Some5", "uniform(0.1, 5.1)"),
    ] {
        refuse(&ask(ty, range), Code::ERefinement, &format!("guess({range}, \"range\")"));
    }
    // Without a type the bounds still reach every use.
    let used = |range: &str| {
        format!(
            "let p = guess({range}, \"range\"); report r = probability(sample(\"k\", Bernoulli(p), latent));"
        )
    };
    accept(&used("uniform(0.02, 0.04)"));
    refuse(&used("uniform(0.5, 1.2)"), Code::ERefinement, "p");
}

/// Where units may differ, a clash of domains is about domains.
#[test]
fn a_product_of_two_domains_is_a_type_error() {
    let ask = |a: &str, b: &str, expr: &str| {
        format!("fn f(a: {a}, b: {b}) -> Real {{ let x = {expr}; 1 }} report r = 1;")
    };
    for (a, b, expr) in [
        ("Real * USD", "Rat", "a * b"),
        ("Real * USD", "Rat", "a / b"),
        ("Rat * USD", "Real", "a * b"),
        ("Real", "Rat * USD", "a * b"),
        ("Real", "Rat", "a * b"),
        ("Real * USD", "Rat / USD", "a * b"),
    ] {
        let text = ask(a, b, expr);
        refuse(&text, Code::EType, "b");
        let shown = shown(&run(&[("m.omn", &text)]));
        assert!(shown.contains("nothing converts one to the other"), "{shown}");
        assert!(!shown.contains("rate"), "{shown}");
    }
    accept(&ask("Real * USD", "Int", "a * b"));
    accept(&ask("Rat * USD", "Int", "a / b"));
    accept(&ask("Real * USD", "Prob", "a * b"));
    // Sums need one unit first.
    refuse(&ask("Real * USD", "Rat", "a + b"), Code::EUnit, "b");
}

/// The first branch does not fix a number's type for the others.
#[test]
fn a_whole_number_in_one_branch_widens_to_the_other() {
    let ask = |ty: &str, expr: &str| {
        format!(
            "let half: Rat = guess(0.5, \"h\"); fn f(c: Bool) -> {ty} {{ let y = {expr}; y }} report r = 1;"
        )
    };
    let walk = "fold([1, 2], half, |a, x| a + x)";
    for (ty, expr) in [
        ("Rat", format!("(if c {{ 0 }} else {{ {walk} }}) + 0")),
        ("Rat", format!("if c {{ 1 }} else {{ {walk} }}")),
        ("Rat", format!("if c {{ {walk} }} else {{ 1 }}")),
        ("Option<Rat>", "if c { Some(0) } else { Some(half) }".into()),
        (
            "Option<Rat>",
            format!("if c {{ None }} else {{ if c {{ Some(1) }} else {{ Some({walk}) }} }}"),
        ),
        ("List<Rat>", "if c { [0] } else { [half] }".into()),
        ("List<Rat>", "if c { [half] } else { [] }".into()),
        ("Int", "if c { 0 } else { fold([1, 2], 0, |a, x| a + x) }".into()),
    ] {
        accept(&ask(ty, &expr));
    }
    // A fraction is still no `Int`, and 1 still has no unit.
    let whole = format!("let y = if c {{ 0 }} else {{ {walk} }}; y");
    refuse(&ask("Int", &whole[8..whole.len() - 3]), Code::EType, &format!("{{ {whole} }}"));
    refuse(&ask("USD", "if c { 1 } else { half * 1.USD }"), Code::EUnit, "half * 1.USD");
    refuse(
        &ask("Real", "if c { half } else { ar1(\"k\", now, now, 0) }"),
        Code::EType,
        "ar1(\"k\", now, now, 0)",
    );
}
