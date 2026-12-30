mod common;
use common::programs;
use omen_diag::{Code, Diagnostic, SourceFile, SourceMap, render_human_all};
use omen_syntax::{MAX_DEPTH, lex, parse};

fn errors(text: &str) -> Vec<Diagnostic> {
    parse(&SourceFile::new("m.omn", text)).diagnostics
}

fn human(text: &str) -> String {
    let mut map = SourceMap::new();
    map.insert(SourceFile::new("m.omn", text));
    render_human_all(&errors(text), &map)
}

#[test]
fn golden_messages() {
    let cases = include_str!("fixtures/errors.txt");
    let mut actual = String::new();
    for case in cases.split("=== ").skip(1) {
        let (title, rest) = case.split_once('\n').unwrap();
        let input = rest.split("--- \n").next().unwrap();
        let input = input.split("---\n").next().unwrap();
        actual += &format!("=== {title}\n{input}---\n{}", human(input));
    }
    if std::env::var_os("OMEN_BLESS").is_some() {
        let path = common::root().join("crates/omen-syntax/tests/fixtures/errors.txt");
        std::fs::write(path, &actual).unwrap();
    } else {
        assert_eq!(actual, cases, "run with OMEN_BLESS=1 to accept");
    }
}

/// One mistake gives one report, and later independent mistakes still show.
#[test]
fn recovery_is_local() {
    let text = "fn f() -> Int { let a = ; let b = 2; let c = ); a }\nlet x = 3 +;\nfn ok() -> Int { 1 }\nlet y 4;\nlet z = 1;\n";
    let found: Vec<usize> = errors(text).iter().map(|d| d.primary.as_ref().unwrap().line).collect();
    assert_eq!(found, [1, 1, 2, 4]);
    let names: Vec<String> = parse(&SourceFile::new("m.omn", text))
        .file
        .items
        .iter()
        .map(|i| i.kind.describe())
        .collect();
    assert_eq!(names, ["fn f", "fn ok", "let z"]);
}

#[test]
fn unclosed_brace_does_not_hide_the_next_item() {
    let text = "fn f() -> Int { g(1, { 2 }\nlet z = 1;\nfn g() -> Int { 1 }\n";
    let parsed = parse(&SourceFile::new("m.omn", text));
    assert_eq!(parsed.diagnostics.len(), 1, "{:#?}", parsed.diagnostics);
    assert_eq!(parsed.file.items.len(), 2);
}

/// Deleting, duplicating or replacing any token never panics, and every error is
/// an in-range `E-SYNTAX`.
#[test]
fn mutations_never_panic() {
    let programs = programs();
    std::thread::scope(|scope| {
        for (name, text) in &programs {
            scope.spawn(move || {
                let (tokens, _) = lex(&SourceFile::new(name, text));
                for token in &tokens.list {
                    let (start, end) = (token.span.start, token.span.end);
                    let own = &text[start..end];
                    for new in [
                        "", "{", "}", "(", ")", ";", ",", "|", "@", "\"", "$", ".", "let", "é", own,
                    ] {
                        let extra = if new == own { own } else { "" };
                        let mutated = format!("{}{new} {extra}{}", &text[..start], &text[end..]);
                        for d in parse(&SourceFile::new(name, &mutated)).diagnostics {
                            assert_eq!(d.code, Code::ESyntax);
                            let span = d.primary.unwrap();
                            assert!(span.start <= span.end && span.end <= mutated.len());
                            assert!(
                                mutated.is_char_boundary(span.start)
                                    && mutated.is_char_boundary(span.end)
                            );
                        }
                    }
                    // Truncation, as while typing.
                    parse(&SourceFile::new(name, &text[..start]));
                }
            });
        }
    });
}

#[test]
fn runaway_nesting_is_reported_once() {
    let deep = 100_000;
    let cases = [
        format!("let x = {}1;", "(".repeat(deep)),
        format!("let x = {}1;", "-".repeat(deep)),
        format!("let x = {}1;", "f(".repeat(deep)),
        format!("let x = {}1;", "{".repeat(deep)),
        format!("let x = {}1;", "[".repeat(deep)),
        format!("let x = {}1;", "|a| ".repeat(deep)),
        format!("let x = 1{};", " + 1".repeat(deep)),
        format!("let x = f{};", "()".repeat(deep)),
        format!("let x = f(){};", ".a".repeat(deep)),
        format!("let x: {}Int = 1;", "List<".repeat(deep)),
        format!("fn f() -> Int {{ match a {{ {}b => 1 }} }}", "Some(".repeat(deep)),
        format!("fn f() -> Int {{ {} }}", "if a { 1 } else ".repeat(deep)),
    ];
    for text in cases {
        let found = errors(&text);
        let deep: Vec<_> = found.iter().filter(|d| d.context.contains_key("limit")).collect();
        assert_eq!(deep.len(), 1, "{}", &text[..40]);
    }
    let fine = format!("let x = 1{};", " + 1".repeat(MAX_DEPTH as usize - 2));
    assert!(errors(&fine).is_empty());
}

#[test]
fn a_record_update_starts_with_its_base() {
    for text in [
        "report r = S { x: 1, ..s };",
        "report r = S { ..s };",
        "report r = S { ..s, };",
        "report r = S { ..s, ..t, x: 1 };",
    ] {
        let parsed = omen_syntax::parse(&omen_diag::SourceFile::new("a.omn", text));
        let first = parsed.diagnostics.first().expect(text);
        assert!(format!("{first:?}").contains("..fund"), "{text}: {first:#?}");
    }
}
