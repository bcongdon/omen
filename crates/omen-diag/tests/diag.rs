use omen_diag::*;

fn spec() -> String {
    std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/spec/DIAGNOSTICS.md"))
        .unwrap()
}

/// Rows of the closed registry table: code and trigger text.
fn registry() -> Vec<(String, String)> {
    spec()
        .lines()
        .filter(|l| l.starts_with("| E-") || l.starts_with("| W-"))
        .map(|l| {
            let (code, text) = l.trim_matches('|').split_once('|').unwrap();
            (code.trim().to_string(), text.trim().to_string())
        })
        .collect()
}

#[test]
fn registry_matches_the_specification() {
    let expected = registry();
    let actual: Vec<_> =
        Code::ALL.iter().map(|c| (c.to_string(), c.summary().to_string())).collect();
    assert_eq!(actual, expected);
    for code in Code::ALL {
        assert_eq!(Code::parse(code.as_str()), Some(*code));
        let warning = code.as_str().starts_with("W-");
        assert_eq!(code.severity(), if warning { Severity::Warning } else { Severity::Error });
    }
}

#[test]
fn schema_matches_the_specification() {
    let text = spec();
    let after = text.split("## Diagnostic.schema.json").nth(1).unwrap();
    let block = after.split("~~~json\n").nth(1).unwrap().split("~~~").next().unwrap();
    assert_eq!(DIAGNOSTIC_SCHEMA, block);
}

#[test]
fn host_schemas_match_the_specification() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/spec/HOST_ABI.md"
    ))
    .unwrap();
    for (name, schema) in [("RunReport", RUN_REPORT_SCHEMA), ("XRay", XRAY_SCHEMA)] {
        let after = text.split(&format!("## {name}.schema.json")).nth(1).unwrap();
        let block = after.split("~~~json\n").nth(1).unwrap().split("~~~").next().unwrap();
        assert_eq!(schema, block, "{name}");
    }
}

#[test]
fn every_code_and_topic_has_a_card() {
    for (code, _) in registry() {
        let card = guide::card(&code).unwrap_or_else(|| panic!("no card for {code}"));
        assert!(card.starts_with(&format!("# {code}: ")), "{code} has the wrong title");
        assert!(card.lines().count() >= 8, "{code} is a stub");
    }
    let host = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/spec/HOST_ABI.md"
    ))
    .unwrap();
    assert!(
        host.contains("Cards include syntax, std, effects, keys, time, policies, testing, host")
    );
    for topic in ["syntax", "std", "effects", "keys", "time", "policies", "testing", "host"] {
        assert!(guide::TOPICS.contains(&topic));
        assert!(guide::card(topic).unwrap().lines().count() >= 15, "{topic} is a stub");
        assert!(guide::OVERVIEW.contains(topic));
    }
}

/// Cards may only mention codes that exist.
#[test]
fn cards_mention_registered_codes() {
    let cards = guide::names().map(|n| guide::card(n).unwrap());
    for text in cards.chain([guide::OVERVIEW]) {
        for word in text.split(|c: char| !(c.is_ascii_uppercase() || c == '-')) {
            let word = word.trim_matches('-');
            if (word.starts_with("E-") || word.starts_with("W-")) && word.len() > 3 {
                assert!(Code::parse(word).is_some(), "unknown code {word}");
            }
        }
    }
}

fn example() -> (Diagnostic, SourceMap) {
    let file = SourceFile::new("trade.omn", "decide @ now Invest(news)\n");
    let diagnostic = Diagnostic::new(Code::EClairvoyance, "Cannot prove later <= now.")
        .at(&file, Span::new(20, 24), "available at later")
        .related(&file, Span::new(9, 12), "decision epoch")
        .context("required", "now")
        .context("available", "later")
        .context("path", "news -> Invest.view")
        .fix(Fix::suggest(
            "If the trade can wait, move its decision to later.",
            vec![Edit::new(&file, Span::new(9, 12), "later")],
        ))
        .help("Otherwise use a forecast available at now.");
    let mut sources = SourceMap::new();
    sources.insert(file);
    (diagnostic, sources)
}

/// The JSON example in the specification, field for field.
#[test]
fn json_matches_the_specified_example() {
    let text = spec();
    let start = text.find("{\n  \"code\":\"E-CLAIRVOYANCE\"").unwrap();
    let block = text[start..].split("~~~").next().unwrap();
    let expected: serde_json::Value = serde_json::from_str(block).unwrap();
    let (diagnostic, _) = example();
    let actual: serde_json::Value = serde_json::from_str(&render_json(&diagnostic)).unwrap();
    assert_eq!(actual, expected);
    assert_eq!(serde_json::from_str::<Diagnostic>(block).unwrap(), diagnostic);
}

/// The terminal example, apart from its longer explanation of the message.
#[test]
fn human_matches_the_specified_example() {
    let text = spec();
    let start = text.find("error[E-CLAIRVOYANCE]").unwrap();
    let block = text[start..].split("~~~").next().unwrap();
    let block = block.replace("The policy must choose at now. ", "");
    let (diagnostic, sources) = example();
    assert_eq!(render_human(&diagnostic, &sources), block);
}

#[test]
fn unknown_fields_and_codes_are_rejected() {
    let (diagnostic, _) = example();
    let mut value = serde_json::to_value(&diagnostic).unwrap();
    value["code"] = "E-NOPE".into();
    assert!(serde_json::from_value::<Diagnostic>(value.clone()).is_err());
    value["code"] = "E-KEY".into();
    value["extra"] = 1.into();
    assert!(serde_json::from_value::<Diagnostic>(value).is_err());
}

#[test]
fn positions_count_scalars() {
    let file = SourceFile::new("a.omn", "ab\r\né𝒳z\n\nend");
    let at = |offset| {
        let p = file.position(offset);
        (p.line, p.column)
    };
    assert_eq!(at(0), (1, 1));
    assert_eq!(at(3), (1, 4));
    assert_eq!(at(4), (2, 1));
    assert_eq!(at(5), (2, 1), "inside a scalar");
    assert_eq!(at(6), (2, 2));
    assert_eq!(at(10), (2, 3));
    assert_eq!(at(12), (3, 1));
    assert_eq!(at(16), (4, 4));
    assert_eq!(at(999), (4, 4));
    let line = |n| file.lines.line_span(&file.text, n).map(|s| s.text(&file.text));
    assert_eq!((line(1), line(3), line(5), line(0)), (Some("ab"), Some(""), None, None));
}

#[test]
fn excerpts_handle_tabs_wide_spans_and_control_characters() {
    let file = SourceFile::new("a.omn", "\tlet é = \u{1b}[31mx;\nnext");
    let mut sources = SourceMap::new();
    let error = |start, end| {
        Diagnostic::new(Code::ESyntax, "Bad.").at(&file, Span::new(start, end), "here")
    };
    let shown = [error(5, 7), error(5, 25), error(0, 0)];
    sources.insert(file.clone());
    let text: Vec<String> = shown.iter().map(|d| render_human(d, &sources)).collect();
    assert!(
        text[0].contains("1 |     let é = \u{fffd}[31mx;\n  |         ^ here\n"),
        "{}",
        text[0]
    );
    assert!(text[1].contains("^^^^^^^^^^^... here"), "{}", text[1]);
    assert!(text[2].contains("  | ^ here"), "{}", text[2]);
    assert!(!text.concat().contains('\u{1b}'));
}

#[test]
fn order_is_path_then_offset_then_phase_then_code() {
    let (a, b) = (SourceFile::new("a.omn", "0123456789"), SourceFile::new("b.omn", "0123456789"));
    let make = |code, phase, file, at| {
        Diagnostic::in_phase(code, phase, "m").at(file, Span::new(at, at), "")
    };
    let expected = vec![
        Diagnostic::new(Code::ERequest, "m"),
        make(Code::EType, Phase::Types, &a, 2),
        make(Code::EName, Phase::Hir, &a, 10),
        make(Code::EProvenance, Phase::Types, &a, 10),
        make(Code::EUnit, Phase::Types, &a, 10),
        make(Code::ESyntax, Phase::Syntax, &b, 0),
    ];
    // Rotations and reversal cover every relative input order of neighbours.
    for shift in 0..expected.len() {
        let mut input = expected.clone();
        input.rotate_left(shift);
        input.reverse();
        sort_diagnostics(&mut input);
        assert_eq!(input, expected);
    }
}

#[test]
fn suggestions_prefer_the_nearest() {
    assert_eq!(edit_distance("prcie", "price"), 1);
    assert_eq!(closest("prcie", ["price", "prices", "size"]), ["price"]);
    assert_eq!(closest("gone", ["None", "Mon", "Some"]), ["None"]);
    assert!(closest("x", ["y", "z"]).is_empty());
}

#[test]
fn exit_status_follows_the_worst_error() {
    let of = |codes: &[Code]| {
        let list: Vec<_> = codes.iter().map(|c| Diagnostic::new(*c, "m")).collect();
        Exit::from_diagnostics(&list)
    };
    assert_eq!(of(&[]), Exit::Success);
    assert_eq!(of(&[Code::WStaleFact]), Exit::Success);
    assert_eq!(of(&[Code::EName]), Exit::Mismatch);
    assert_eq!(of(&[Code::EName, Code::EData]), Exit::Request);
    assert_eq!(of(&[Code::EInternal, Code::EData]), Exit::Internal);
}
