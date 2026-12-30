//! Regressions for defects the oracles found.

use omen_testgen::oracle::{ENTRY, files};

fn internal(source: &str) -> Vec<String> {
    let checked = omen_mir::check(ENTRY, &files(source));
    let internal = checked.diagnostics.iter().filter(|d| d.code.as_str() == "E-INTERNAL");
    internal.map(|d| d.message.clone()).collect()
}

/// The syntax guide's own counting fold, over a list with a draw.
#[test]
fn fold_that_ignores_its_item() {
    let source = r#"
fn count() -> Int {
    fold([sample("x", Bernoulli(guess(0.5, "w")), now)], 0, |n, _| n + 1)
}
report r = count();
"#;
    assert_eq!(internal(source), Vec::<String>::new());
}

#[test]
fn fold_under_a_drawn_branch() {
    let source = r#"
fn f() -> Int {
    if sample("x", Bernoulli(guess(0.5, "w")), now) { fold([0], 0, |n, _| n) } else { 0 }
}
report r = f();
"#;
    assert_eq!(internal(source), Vec::<String>::new());
}
