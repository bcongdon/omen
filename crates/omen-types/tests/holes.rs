//! What a hole reports, and which names are offered for it or for a late view.

use omen_diag::{Code, Diagnostic};
use omen_types::{Checked, check};
use std::collections::BTreeMap;

const MODEL: &str = "enum Trade { Buy, Pass }
unit Share;
linear struct Lot { shares: Share }
let later = date(\"2030-02-01\");
let strike: USD/Share = fact(2.USD/1.Share, \"contract\");
let hoped: USD/Share = guess(2.USD/1.Share, \"a hope\");
fn demand() -> Bool { sample(\"demand\", Bernoulli(guess(0.5, \"even\")), later) }
fn survey() -> Bool { sample(\"survey\", Bernoulli(guess(0.5, \"even\")), now) }
fn rain(day: Date) -> Bool { sample((\"rain\", day), Bernoulli(guess(0.5, \"even\")), day) }
sensor scan(x: Bool) -> Bool because \"a perfect scan\" { Bernoulli(if x { 1 } else { 0 }) }
policy Go(view: Bool) -> Trade { if view { Buy } else { Pass } }
fn go(view: Bool) -> Rat { if (decide @ now Go(view)) == Buy { 1 } else { 0 } }
fn settle(l: Lot) -> Share { let Lot { shares } = l; shares }
";

fn run(rest: &str) -> (String, Checked) {
    let text = format!("{MODEL}{rest}");
    let checked = check("m.omn", &BTreeMap::from([("m.omn".into(), text.clone())]));
    (text, checked)
}

fn errors(checked: &Checked) -> Vec<&Diagnostic> {
    checked.diagnostics.iter().filter(|d| d.is_error()).collect()
}

/// The only error of a program, which must be a hole.
#[track_caller]
fn hole(rest: &str) -> Diagnostic {
    let (_, checked) = run(rest);
    let found = errors(&checked);
    let [only] = found.as_slice() else { panic!("{found:#?}") };
    assert!(only.code == Code::EType && only.context["kind"] == "hole", "{only:#?}");
    assert!(checked.typed.is_none());
    (*only).clone()
}

fn names(d: &Diagnostic) -> Vec<&str> {
    d.fixes.iter().flat_map(|f| &f.edits).map(|e| e.text.as_str()).collect()
}

#[test]
fn a_hole_reports_the_type_of_its_place() {
    let expects = |rest: &str, ty: &str| {
        let d = hole(rest);
        assert_eq!(d.context["expected"], ty, "{rest}");
        assert_eq!(d.guide, "E-TYPE");
    };
    expects("report r = { let x: USD = ?; x };", "USD");
    expects("report r = 2.USD + ?;", "USD");
    expects("report r = ? - 2.USD;", "USD");
    expects("report r = now + ?;", "Days");
    expects("report r = probability(? < now);", "Date");
    expects("report r = if ? { 1 } else { 0 };", "Bool");
    expects("report r = if survey() { 1.USD } else { ? };", "USD");
    expects("report r = if survey() { ? } else { 1.USD };", "USD");
    expects("report r = settle(Lot { shares: ? });", "Share");
    expects("report r = probability(rain(?));", "Date");
    expects("report r = { let x = ?; 1 };", "any");
    assert_eq!(hole("report r = 2.USD * strike / ?;").context["expected"], "any");
    let priced = hole("report r = { let x: USD/Share = ?; x };");
    assert_eq!(priced.context["unit"], "USD/Share");
}

#[test]
fn a_hole_reports_the_limits_it_meets_later() {
    // The hole is named, passed to a function and only then used for a choice.
    let d = hole(
        "report r = under(CDT, EU, Go, { let seen = if ? { true } else { false }; go(seen) });",
    );
    assert_eq!((d.context["public"].as_str(), d.context["happened"].as_str()), ("now", "any"));
    assert!(d.message.contains("public by now"), "{}", d.message);
    // A sensor may read something hidden, but not something that is yet to happen.
    let d = hole("report r = probability(measure(scan, \"s\", ?, now));");
    assert_eq!((d.context["public"].as_str(), d.context["happened"].as_str()), ("any", "now"));
    // Carried from one step to the next, it still has a deadline.
    let d = hole(
        "report r = under(CDT, EU, Go, go(fold([1, 2], ?, |seen, n| if n == 1 { seen } else { !seen })));",
    );
    assert_eq!((d.context["expected"].as_str(), d.context["public"].as_str()), ("Bool", "now"));

    let d = hole("fn price() -> USD/Share / {Fact} { ? } report r = price();");
    assert_eq!((d.context["sources"].as_str(), names(&d)), ("Fact", vec!["strike"]));
    let d = hole("fn price() -> USD/Share introduces {Fact} { ? } report r = price();");
    assert_eq!((d.context["sources"].as_str(), names(&d)), ("Fact", vec!["strike"]));
    let d = hole(
        "fn dry() -> Bool needs { Data<Seen> } { ? } data Seen: Int; report r = probability(dry());",
    );
    assert_eq!(d.context["effects"], "Data<m.Seen>");
    assert!(names(&d).is_empty(), "a draw is not allowed there: {:?}", names(&d));
}

#[test]
fn a_hole_owes_what_nothing_else_uses_up() {
    let body = |last: &str| {
        format!(
            "report r = {{
                let lot = Lot {{ shares: 1.Share }};
                let early: Bool = {};
                if survey() {{ settle(lot) }} else {{ {last} }}
            }};",
            if last == "?" { "survey()" } else { "?" }
        )
    };
    assert_eq!(hole(&body("?")).context["held"], "lot: Lot");
    // Both branches use it, so the hole before them does not have to.
    assert_eq!(hole(&body("settle(lot)")).context["held"], "");
    let d = hole("fn f(lot: Lot) -> Share { ? } report r = f(Lot { shares: 1.Share });");
    assert_eq!((d.context["held"].as_str(), names(&d)), ("lot: Lot", vec!["settle(lot)"]));
}

#[test]
fn offered_names_pass_the_whole_checker() {
    let late = "report r = under(CDT, EU, Go, {
        let early = survey();
        let late = demand();
        go({})
    });";
    let d = hole(&late.replace("{}", "?"));
    // `demand` and `late` have the right type and come too late. `rain` would
    // add a draw, and `oracle` and `measure` are never proposed.
    assert_eq!(names(&d), ["early", "survey()"]);
    for fix in &d.fixes {
        assert!(!fix.safe);
        for edit in &fix.edits {
            let (mut text, _) = run(&late.replace("{}", "?"));
            text.replace_range(edit.start..edit.end, &edit.text);
            let checked = check("m.omn", &BTreeMap::from([("m.omn".into(), text)]));
            assert!(errors(&checked).is_empty(), "{edit:?}");
        }
    }
}

#[test]
fn a_late_view_gets_the_same_suggestions() {
    let (_, checked) = run("report r = under(CDT, EU, Go, {
        let early = survey();
        let late = demand();
        if (decide @ now Go(late)) == Buy { 1 } else { 0 }
    });");
    let found = errors(&checked);
    let [only] = found.as_slice() else { panic!("{found:#?}") };
    assert_eq!(only.code, Code::EClairvoyance);
    assert_eq!(names(only), ["early", "survey()"]);
    assert_eq!(only.context["candidates"], "early, survey()");
}

/// The declaration and the report both find the same late view.
#[test]
fn each_name_is_offered_once() {
    let (_, checked) = run("fn gain() -> Rat { go(demand()) }
report r = compare_actions(EU, Go, gain());");
    let found = errors(&checked);
    let [late] = found.as_slice() else { panic!("{found:#?}") };
    let mut offered = names(late);
    assert!(offered.contains(&"survey()"), "{offered:?}");
    let count = offered.len();
    offered.sort();
    offered.dedup();
    assert_eq!(offered.len(), count);
}

#[test]
fn a_late_part_of_a_view_is_blamed_alone() {
    let view = |view: &str| {
        format!(
            "struct Seen {{ sky: Bool, sales: Bool }}
            struct Both {{ seen: Seen, rain: Bool }}
            policy Pair(view: Both) -> Trade {{ Pass }}
            policy Whole(view: Seen) -> Trade {{ Pass }}
            report r = under(CDT, EU, {view} == Buy {{ 1 }} else {{ 0 }});"
        )
    };
    for text in [
        view(
            "Pair, if (decide @ now Pair(Both {
                seen: Seen { sky: survey(), sales: demand() }, rain: survey()
            }))",
        ),
        view("Whole, if (decide @ now Whole(Seen { sales: demand(), sky: survey() }))"),
    ] {
        let (text, checked) = run(&text);
        let found = errors(&checked);
        let [only] = found.as_slice() else { panic!("{found:#?}") };
        let at = only.primary.as_ref().unwrap();
        assert_eq!((only.code, &text[at.start..at.end]), (Code::EClairvoyance, "demand()"));
        assert_eq!(names(only), ["survey()"]);
    }
}

#[test]
fn holes_do_not_hide_or_add_other_errors() {
    let (_, checked) = run("report r = { let x: USD = ?; let y: Share = ?; x };");
    assert_eq!(errors(&checked).len(), 2);
    // Nothing is claimed about timing while types are wrong.
    let (_, checked) = run("fn f() -> USD { 1.Share } report r = probability(go(?) < 1);");
    let found = errors(&checked);
    let hole = found.iter().find(|d| d.context.get("kind").is_some_and(|k| k == "hole")).unwrap();
    assert!(hole.context["public"].contains("other errors") && names(hole).is_empty());
    assert!(found.iter().any(|d| d.code == Code::EUnit));
    let (_, checked) = run("reject \"E-TYPE\" { let x: USD = ?; x }");
    assert!(errors(&checked).is_empty(), "{:#?}", checked.diagnostics);
}
