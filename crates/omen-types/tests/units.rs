//! Declared, scaled and derived units (ADR 0011).

use omen_diag::{Code, render_human_all};
use omen_types::{Checked, check};
use std::collections::BTreeMap;

const ENERGY: &str = "unit Wh; unit kWh = 1000 * Wh; unit MWh = 1000 * kWh; \
                      unit MW = MWh / Hours; unit Seat; ";

fn run(files: &[(&str, &str)]) -> Checked {
    let map: BTreeMap<String, String> =
        files.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect();
    check(files[0].0, &map)
}

#[track_caller]
fn accept_files(files: &[(&str, &str)]) -> Checked {
    let checked = run(files);
    let shown = render_human_all(&checked.diagnostics, &checked.sources);
    assert!(checked.typed.is_some() && checked.diagnostics.is_empty(), "{}\n{shown}", files[0].1);
    checked
}

#[track_caller]
fn accept(text: &str) {
    accept_files(&[("m.omn", &format!("{ENERGY}{text}"))]);
}

/// Exactly one error, with this code, that says all of `parts`.
#[track_caller]
fn refuse(text: &str, code: Code, parts: &[&str]) {
    let checked = run(&[("m.omn", text)]);
    let shown = render_human_all(&checked.diagnostics, &checked.sources);
    let errors: Vec<_> = checked.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.len() == 1 && errors[0].code == code, "{text}\n{shown}");
    assert!(parts.iter().all(|p| shown.contains(p)), "{parts:?} in\n{shown}");
}

#[track_caller]
fn mismatch(text: &str, parts: &[&str]) {
    refuse(&format!("{ENERGY}{text}"), Code::EUnit, parts);
}

#[test]
fn operators_take_the_unit_on_the_left() {
    accept("fn f(a: MWh, b: kWh) -> MWh { a + b - b }");
    accept("fn f(a: MWh, b: kWh) -> kWh { b + a }");
    accept("fn f(a: MWh, b: kWh) -> Bool { a < b && b >= a && a == b && a != b }");
    accept("fn f(a: MWh, b: kWh) -> MWh { max(a, min(a, b)) }");
    accept("fn f(a: Hours, b: Weeks) -> Hours { a + b }");
    // The right side may choose between values in its own unit.
    accept("fn f(a: MWh, b: kWh, c: Bool) -> Bool { a < if c { b } else { b + b } }");
    accept(
        "fn f(a: MWh, b: kWh, c: Bool) -> MWh { max(a, if c { b } else { 0 }) + if c { b } else { b } }",
    );
    accept("fn f(a: MWh, c: Bool) -> Bool { a > if c { 0 } else { 0 } }");
    mismatch("fn f(a: MWh, b: kWh) -> kWh { a + b }", &["Expected `kWh`, found `MWh`"]);
}

#[test]
fn products_cancel_across_scales() {
    accept("fn f(p: USD/MWh, e: kWh) -> USD { p * e }");
    accept("fn f(p: USD/MWh, e: kWh) -> USD { e * p }");
    accept("fn f(a: MWh, b: kWh) -> Rat { a / b }");
    accept("fn f(p: MW, t: Minutes) -> MWh { convert(p * t, MWh) }");
    accept("fn f(e: MWh, t: Hours) -> MW { e / t }");
    accept("fn f(a: USD, n: Seat) -> USD/Seat { a / n }");
}

#[test]
fn different_things_never_mix() {
    mismatch("report r = 1.MWh + 1.Seat;", &["`MWh`", "`Seat`"]);
    mismatch("report r = 1.USD < 1.Seat;", &["`USD`", "`Seat`"]);
    mismatch("fn f(a: PreTax<USD>, b: USD) -> Bool { a < b }", &["`PreTax<USD>`"]);
    mismatch("fn f(a: Year, b: Days) -> Year { a + b }", &["`Year`"]);
    mismatch("report r = convert(1.MWh, USD);", &["USD"]);
    mismatch("report r = convert(1.MWh * 1.Seat, kWh);", &["kWh"]);
}

/// Operators convert. Everything that names a type does not.
#[test]
fn boundaries_want_the_exact_unit() {
    let help = "convert(..., kWh)";
    mismatch("fn f(a: kWh) -> kWh { a } report r = f(1.MWh);", &[help]);
    mismatch("fn f(a: MWh) -> kWh { a }", &[help]);
    mismatch("fn f(a: MWh) -> kWh { let b: kWh = a; b }", &[help]);
    mismatch("struct Bill { used: kWh } fn f(a: MWh) -> Bill { Bill { used: a } }", &[help]);
    mismatch(
        "fn f(a: MWh, b: kWh, c: Bool) -> kWh { if c { b } else { a } }",
        &["Expected `kWh`, found `MWh`"],
    );
    accept("fn f(a: kWh) -> kWh { a } report r = f(convert(1.MWh, kWh));");
    accept("report r = date(\"2030-01-01\") + convert(1.Weeks, Days);");
}

#[test]
fn definitions_are_exact_positive_constants() {
    let bad = |value: &str| refuse(&format!("unit A; unit B = {value};"), Code::EUnit, &[]);
    for value in ["0 * A", "-1 * A", "12", "A + A", "A * A + 1", "guess(2, \"x\") * A"] {
        bad(value);
    }
    let text = "let dozen = fact(12, \"count\"); unit A; unit B = dozen * A;";
    refuse(text, Code::EUnit, &["dozen"]);
    refuse("unit A = 2 * B; unit B = 2 * A;", Code::ECycle, &[]);
    refuse("unit A = 2 * A;", Code::ECycle, &[]);
    accept_files(&[("m.omn", "unit A; unit Half = A / 2; unit Third = 2 * Half * 1 / 3;")]);
    accept_files(&[("m.omn", "unit Dozen = 12 * Each; unit Each; report r = 1.Dozen - 1.Each;")]);
}

#[test]
fn an_unscaled_definition_is_another_name() {
    let text = "unit Meter; unit Speed = Meter / Seconds; unit Same = 1 * Meter; \
                fn f(d: Same, t: Seconds) -> Speed { d / t } fn g(a: Meter) -> Same { a }";
    accept_files(&[("m.omn", text)]);
}

#[test]
fn units_need_a_declaration() {
    refuse("report r = 1.Share;", Code::EName, &["unit Share;"]);
    refuse("fn f(a: Share) -> Rat { 1 }", Code::EName, &["unit Share;"]);
    refuse("unit Seat; report r = Seat;", Code::EType, &["Seat"]);
    refuse("unit Seat; unit Seat;", Code::EName, &["Seat"]);
}

#[test]
fn money_wrappers_take_declared_units() {
    accept_files(&[(
        "m.omn",
        "unit EUR; let rate: Prob = guess(0.5, \"r\"); \
         fn net(a: PreTax<EUR>) -> AfterTax<EUR> { after_tax(a, rate) }",
    )]);
    refuse(
        "unit EUR; fn f(a: PreTax<EUR>, b: PreTax<USD>) -> Bool { a < b }",
        Code::EUnit,
        &["`PreTax<EUR>`", "`PreTax<USD>`"],
    );
}

#[test]
fn refinements_compare_in_one_scale() {
    accept(
        "type Big = kWh where self >= 1.MWh; fn f(a: Big) -> kWh { a } \
            facts \"x\" { let two = 2000.kWh; } report r = f(two);",
    );
    let small =
        "type Big = kWh where self >= 1.MWh; fn f(a: Big) -> kWh { a } report r = f(2.kWh);";
    refuse(&format!("{ENERGY}{small}"), Code::ERefinement, &["2"]);
}

/// Numerals in two scales do not add up to one number that needs a source.
#[test]
fn small_amounts_in_two_scales_need_no_source() {
    accept("report r = 1.MWh + 1.kWh + 1.MWh;");
    let odd = "report r = 1.MWh + 7.kWh;";
    refuse(&format!("{ENERGY}{odd}"), Code::EProvenance, &["7"]);
}

#[test]
fn modules_export_units() {
    let energy = "pub unit kWh; pub unit MWh = 1000 * kWh; unit Hidden;";
    let import = "import \"energy.omn\" as energy; ";
    let with = |text: &str| run(&[("m.omn", &format!("{import}{text}")), ("energy.omn", energy)]);
    let uses = "fn f(a: energy.kWh) -> energy.MWh { 1.energy.MWh + a }";
    let checked = with(uses);
    assert!(checked.typed.is_some(), "{:#?}", checked.diagnostics);
    let hidden = with("report r = 1.energy.Hidden;");
    assert_eq!(hidden.diagnostics[0].code, Code::EName);
    // One name in two modules is two units, and messages tell them apart.
    let clash = with("unit kWh; fn f(a: energy.kWh) -> kWh { a }");
    let shown = render_human_all(&clash.diagnostics, &clash.sources);
    assert!(clash.diagnostics[0].code == Code::EUnit, "{shown}");
    assert!(shown.contains("`m.kWh`") && shown.contains("`energy.kWh`"), "{shown}");
}
