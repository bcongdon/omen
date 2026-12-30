//! What the library functions refuse.

use omen_diag::{Code, render_human_all};
use omen_types::check;
use std::collections::BTreeMap;

#[track_caller]
fn refuse(text: &str, code: Code) {
    let files = BTreeMap::from([("m.omn".to_string(), text.to_string())]);
    let checked = check("m.omn", &files);
    let errors: Vec<_> = checked.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(
        errors.len() == 1 && errors[0].code == code,
        "{text}\n{}",
        render_human_all(&checked.diagnostics, &checked.sources)
    );
}

#[test]
fn exact_checks_cannot_use_binary64_functions() {
    let bodies = [
        "exp(1) > 2",
        "ln(2) > 0",
        "sqrt(2) == 2",
        "pow(2, h) > 1",
        "normal_cdf(0) > 0",
        "normal_icdf(h) == 0",
        "floor(exp(1)) == 2",
    ];
    for body in bodies {
        refuse(&format!("let h = guess(0.5, \"h\");\ncheck exact r {{ {body} }}"), Code::EType);
    }
    refuse(
        "fn x() -> Int { sample(\"x\", UniformInt(1, 2), now) }\ncheck exact r { stddev(x()) > 0 }",
        Code::EType,
    );
    refuse("fn f() -> Rat { ln(2) }\nreport r = f();", Code::EType);
}

#[test]
fn units_must_fit_the_function() {
    refuse("report r = exp(1.USD);", Code::EUnit);
    refuse("report r = pow(1.USD, 2);", Code::EUnit);
    refuse("report r = sqrt(1.USD);", Code::EUnit);
    refuse("unit Share; report r = min(1.USD, 1.Share);", Code::EUnit);
    refuse("unit Share; report r = sum([1.USD, 1.Share]);", Code::EUnit);
}

#[test]
fn arguments_have_their_types() {
    refuse("report r = year(1);", Code::EType);
    refuse("report r = len(1);", Code::EType);
    refuse("report r = sum([true]);", Code::EType);
    refuse("report r = concat([1], [true]);", Code::EType);
    refuse("report r = variance(true);", Code::EType);
}

#[test]
fn resources_are_not_joined_or_counted() {
    refuse(
        "linear struct Lot { n: Int }\nfn f(a: List<Lot>) -> Int { len(a) }\nreport r = 1;",
        Code::ELinear,
    );
}

#[test]
fn only_a_written_power_of_something_computed_is_free() {
    let accept = |text: &str| {
        let files = BTreeMap::from([("m.omn".to_string(), text.to_string())]);
        assert!(check("m.omn", &files).typed.is_some(), "{text}");
    };
    accept("fn cube(x: Rat) -> Rat { pow(x, 3) }\nreport r = cube(2);");
    refuse("report r = pow(2, 30);", Code::EProvenance);
    refuse("fn f(x: Real) -> Real { pow(x, 1 + 2) }\nreport r = f(1);", Code::EProvenance);
}
