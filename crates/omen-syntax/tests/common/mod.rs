#![allow(dead_code)]
use omen_diag::SourceFile;
use omen_syntax::{ast::File, format_source, parse};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Fenced blocks whose info string is `omn` or `rust`, as in the skill, specs and guide.
pub fn omn_blocks(markdown: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut current: Option<String> = None;
    for line in markdown.lines() {
        let fence = line.strip_prefix("~~~").or_else(|| line.strip_prefix("```"));
        match (&mut current, fence) {
            (Some(_), Some(_)) => blocks.extend(current.take()),
            (Some(block), None) => {
                block.push_str(line);
                block.push('\n');
            }
            (None, Some("omn" | "rust")) => current = Some(String::new()),
            _ => {}
        }
    }
    blocks
}

/// Every conformance program: eight games, four corpus models, and the skill example.
pub fn programs() -> Vec<(String, String)> {
    let mut programs = Vec::new();
    for dir in ["tests/decision-theory", "tests/corpus"] {
        for entry in std::fs::read_dir(root().join(dir)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "omn") {
                let name = path.file_name().unwrap().to_str().unwrap().to_string();
                programs.push((name, std::fs::read_to_string(&path).unwrap()));
            }
        }
    }
    programs.sort();
    assert_eq!(programs.len(), 12, "eight games and four corpus models");
    let skill = std::fs::read_to_string(root().join("skills/omen/SKILL.md")).unwrap();
    let blocks = omn_blocks(&skill);
    assert_eq!(blocks.len(), 1);
    programs.push(("skill.omn".into(), blocks[0].clone()));
    programs
}

/// The tree without byte offsets.
pub fn shape(file: &File) -> Value {
    fn strip(value: &mut Value) {
        match value {
            Value::Object(map) => {
                map.remove("span");
                map.remove("op_span");
                map.values_mut().for_each(strip);
            }
            Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let mut value = serde_json::to_value(file).unwrap();
    strip(&mut value);
    value
}

/// Formats, then checks idempotence, tree identity and comment preservation.
pub fn check_format(name: &str, text: &str) -> String {
    let source = SourceFile::new(name, text);
    let once = format_source(&source).unwrap_or_else(|d| panic!("{name}: {d:#?}\n{text}"));
    let formatted = SourceFile::new(name, once.clone());
    let twice = format_source(&formatted).unwrap_or_else(|d| panic!("{name}: {d:#?}\n{once}"));
    assert_eq!(once, twice, "{name}: not idempotent");
    let (before, after) = (parse(&source), parse(&formatted));
    assert!(after.diagnostics.is_empty());
    assert_eq!(shape(&before.file), shape(&after.file), "{name}: tree changed");
    let comments = |p: &omen_syntax::Parsed, text: &str| -> Vec<String> {
        p.tokens.comments.iter().map(|s| s.text(text).to_string()).collect()
    };
    assert_eq!(comments(&before, text), comments(&after, &once), "{name}: comments changed");
    assert!(once.lines().all(|l| l == l.trim_end()), "{name}: trailing space\n{once}");
    once
}
