mod common;
use common::{check_format, programs};
use omen_diag::SourceFile;
use omen_syntax::{format_source, lex, parse};

#[test]
fn programs_parse_and_round_trip() {
    for (name, text) in programs() {
        let parsed = parse(&SourceFile::new(name.clone(), text.clone()));
        assert!(parsed.diagnostics.is_empty(), "{name}: {:#?}", parsed.diagnostics);
        check_format(&name, &text);
    }
}

const EVERY_FORM: &str = include_str!("fixtures/every_form.omn");

#[test]
fn every_grammar_form_round_trips() {
    let parsed = parse(&SourceFile::new("every_form.omn", EVERY_FORM));
    assert!(parsed.diagnostics.is_empty(), "{:#?}", parsed.diagnostics);
    let formatted = check_format("every_form.omn", EVERY_FORM);
    if std::env::var_os("OMEN_BLESS").is_some() {
        let path = "crates/omen-syntax/tests/fixtures/every_form.formatted.omn";
        std::fs::write(common::root().join(path), &formatted).unwrap();
    } else {
        let expected = include_str!("fixtures/every_form.formatted.omn");
        assert_eq!(formatted, expected, "run with OMEN_BLESS=1 to accept");
    }
}

/// Puts a comment at every token boundary, one at a time and all at once.
#[test]
fn comments_survive_anywhere() {
    let mut sources = programs();
    sources.push(("every_form.omn".into(), EVERY_FORM.into()));
    std::thread::scope(|scope| {
        for (name, text) in &sources {
            scope.spawn(move || inject_comments(name, text));
        }
    });
}

fn inject_comments(name: &str, text: &str) {
    let (tokens, _) = lex(&SourceFile::new(name, text));
    let glued = |i: usize| {
        // `1.USD` is one contiguous literal.
        i > 0 && {
            let (a, b) = (tokens.list[i - 1].span, tokens.list[i].span);
            let near = &text[a.start..b.end];
            a.end == b.start && (near.starts_with('.') || near.ends_with('.') || a.end == b.end)
        }
    };
    for (style, before) in ["\n// own\n", " // tail\n", "\n\n// a\n\n// b\n"].iter().enumerate() {
        let mut all = text.to_string();
        for (i, token) in tokens.list.iter().enumerate().rev() {
            if glued(i) {
                continue;
            }
            let mut one = text.to_string();
            one.insert_str(token.span.start, before);
            check_format(&format!("{name}#{style}@{i}"), &one);
            all.insert_str(token.span.start, before);
        }
        check_format(&format!("{name}#{style}@all"), &all);
    }
}

/// Layout must not depend on how the input was laid out.
#[test]
fn whitespace_does_not_matter() {
    for (name, text) in programs() {
        let expected = check_format(&name, &text);
        let bare: String = expected
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let canonical = check_format(&name, &bare);
        let crlf = check_format(&name, &bare.replace('\n', "\r\n"));
        assert_eq!(canonical, crlf);
        let squeezed = check_format(&name, &bare.split_whitespace().collect::<Vec<_>>().join(" "));
        assert_eq!(canonical.replace("\n\n", "\n"), squeezed, "{name}");
    }
}

#[test]
fn small_layouts() {
    let cases = [
        ("", ""),
        ("\n\n// only\n\n\n\n// comments  \n", "// only\n\n// comments\n"),
        ("let x=1;let y = [1,2,];", "let x = 1;\nlet y = [1, 2];\n"),
        ("let t = (1,);", "let t = (1,);\n"),
        ("let t = ( );", "let t = ();\n"),
        ("enum A { X, // first\n Y, // last\n}", "enum A {\n    X, // first\n    Y // last\n}\n"),
        ("fn f() -> Int { // why\n 1 }", "fn f() -> Int { // why\n    1\n}\n"),
        ("fn f() -> Int { 1 // why\n }", "fn f() -> Int {\n    1 // why\n}\n"),
        ("fn f() -> Int { 1\n // end\n }", "fn f() -> Int {\n    1\n    // end\n}\n"),
        ("let x = 1 // why\n;", "let x = 1; // why\n"),
    ];
    for (input, expected) in cases {
        assert_eq!(format_source(&SourceFile::new("a.omn", input)).unwrap(), expected, "{input}");
        check_format("a.omn", input);
    }
}

#[test]
fn long_code_stays_within_the_margin() {
    let text = "report r = under(CDT, MinimaxRegret, SomePolicyName, outcome_function(first_argument, second_argument, third_argument));\nlet s = alpha_value + beta_value + gamma_value + delta_value + epsilon_value + zeta_value + eta_value;\nfn f(alpha: List<Option<Date>>, beta: List<Option<Date>>, gamma: List<Option<Date>>, delta: Int) -> Int { 1 }\n";
    let out = check_format("a.omn", text);
    assert!(out.lines().all(|l| l.len() <= 100), "{out}");
}

#[test]
fn syntax_errors_are_not_formatted() {
    assert!(format_source(&SourceFile::new("a.omn", "let x = ;")).is_err());
}

#[test]
fn a_whole_else_block_of_one_if_chains() {
    let chained = "fn f(n: Int) -> Int {\n    if n > 2 {\n        2\n    } else if n > 1 {\n        1\n    } else {\n        0\n    }\n}\n";
    let braced = "fn f(n: Int) -> Int { if n > 2 { 2 } else { if n > 1 { 1 } else { 0 } } }";
    let written = "fn f(n: Int) -> Int { if n > 2 { 2 } else if n > 1 { 1 } else { 0 } }";
    for text in [chained, braced, written] {
        assert_eq!(check_format("m.omn", text), chained, "{text}");
    }
}

#[test]
fn braces_around_a_comment_stay() {
    for text in [
        "report r = if a { 1 } else { // why\n if b { 2 } else { 3 } };",
        "report r = if a { 1 } else // why\n { if b { 2 } else { 3 } };",
        "report r = if a { 1 } else { if b { 2 } else { 3 } // why\n };",
    ] {
        let formatted = check_format("m.omn", text);
        assert!(formatted.contains("// why") && !formatted.contains("else if"), "{formatted}");
    }
    let outside = "report r = if a { 1 } else { if b { 2 } else { 3 } }; // why";
    assert!(check_format("m.omn", outside).contains("else if"));
}

#[test]
fn comments_in_a_chain_survive() {
    let text = "report r = if a { 1 } else // one\n if b { // two\n 2 } else { 3 };";
    let formatted = check_format("m.omn", text);
    assert!(formatted.contains("// one") && formatted.contains("// two"), "{formatted}");
}
