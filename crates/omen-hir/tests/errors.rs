//! Golden name-resolution diagnostics.

#[path = "../../omen-syntax/tests/common/mod.rs"]
mod common;

use omen_diag::{Exit, render_human_all};
use omen_hir::check;
use std::collections::BTreeMap;

/// Splits a case into files. A line `// file: path` starts another one.
fn files(input: &str) -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    let mut path = "m.omn".to_string();
    for line in input.split_inclusive('\n') {
        match line.strip_prefix("// file: ") {
            Some(name) => path = name.trim().to_string(),
            None => files.entry(path.clone()).or_insert_with(String::new).push_str(line),
        }
    }
    files
}

#[test]
fn golden_messages() {
    let cases = include_str!("fixtures/errors.txt");
    let mut actual = String::new();
    for case in cases.split("=== ").skip(1) {
        let (title, rest) = case.split_once('\n').unwrap();
        let input = rest.split("---\n").next().unwrap();
        let checked = check("m.omn", &files(input));
        let shown = render_human_all(&checked.diagnostics, &checked.sources);
        actual += &format!("=== {title}\n{input}---\n{shown}");
    }
    if std::env::var_os("OMEN_BLESS").is_some() {
        let path = common::root().join("crates/omen-hir/tests/fixtures/errors.txt");
        std::fs::write(path, &actual).unwrap();
    } else {
        assert_eq!(actual, cases, "run with OMEN_BLESS=1 to accept");
    }
}

#[test]
fn requests_are_validated() {
    let files = files("let x = 1;\n");
    for entry in [
        "",
        "missing.omn",
        "/m.omn",
        "../m.omn",
        "a/../m.omn",
        "./m.omn",
        "m.txt",
        "a\\m.omn",
        "c:/m.omn",
    ] {
        let diagnostics = check(entry, &files).diagnostics;
        assert_eq!(Exit::from_diagnostics(&diagnostics), Exit::Request, "{entry}");
        assert!(diagnostics[0].primary.is_none());
    }
    assert!(check("m.omn", &files).diagnostics.is_empty());
}

#[test]
fn syntax_errors_do_not_cascade_into_names() {
    let files = files(
        "import \"lib.omn\" as lib;\nlet a = ;\nfn f() -> Int { a + lib.gone }\nfn a2() -> Int { 1 }\nfn a2() -> Int { 1 }\n// file: lib.omn\npub let gone = ;\n",
    );
    let codes: Vec<String> = check("m.omn", &files)
        .diagnostics
        .iter()
        .map(|d| format!("{} {}", d.primary.as_ref().unwrap().file, d.code))
        .collect();
    // The duplicate is independent of the syntax error, so it is still shown.
    assert_eq!(codes, ["lib.omn E-SYNTAX", "m.omn E-SYNTAX", "m.omn E-NAME"]);
}

/// Scenario axes have one spelling.
#[test]
fn removed_spellings_name_their_replacement() {
    let call = "enum M { A, B } fn f() -> M { model(M) }";
    let handler = "enum M { A, B } report r = by_model(M, scenario(M));";
    let row = "enum M { A, B } fn f() -> M needs { Model<M> } { scenario(M) }";
    for (source, old, new) in [
        (call, "model", "scenario"),
        (handler, "by_model", "by_scenario"),
        (row, "Model", "Scenario"),
    ] {
        let checked = check("m.omn", &files(source));
        let shown = render_human_all(&checked.diagnostics, &checked.sources);
        let [only] = checked.diagnostics.as_slice() else { panic!("{shown}") };
        assert_eq!(only.code.as_str(), "E-NAME", "{shown}");
        assert_eq!((&*only.context["name"], &*only.context["candidates"]), (old, new), "{shown}");
    }
}
