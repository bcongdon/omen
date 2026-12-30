//! Runs the engine on a program and compares it with [`crate::interp`].

use crate::ast::*;
use crate::interp::{Answer, Interp, label};
use crate::rat::Rat;
use omen_diag::Response;
use omen_infer::Options;
use std::collections::BTreeMap;

pub const ENTRY: &str = "m.omn";

pub fn files(source: &str) -> BTreeMap<String, String> {
    BTreeMap::from([(ENTRY.to_string(), source.to_string())])
}

pub fn options(worlds: u64) -> Options {
    Options { as_of: Some("2030-01-01".into()), worlds: Some(worlds), ..Options::default() }
}

/// Worlds behind the sampled check modes.
const CHECK_WORLDS: u64 = 2_000;

pub enum Outcome {
    /// The checker refused, with the first error's code.
    Rejected(String),
    /// Numbers of queries compared and left without a verdict.
    Agreed { compared: usize, skipped: usize },
    /// The engine and the interpreter disagree.
    Differs(String),
}

/// What the interpreter expects, as the text a check can assert.
fn expectation(program: &Program, query: &Query, answer: &Answer) -> String {
    match (query, answer) {
        (Query::Best(study), Answer::Best(best)) => {
            let interp = Interp::new(program);
            let policy = program.policy.as_ref().expect("a policy");
            let names: Vec<String> = match interp.compare(study) {
                Ok(c) => best.iter().map(|i| label(policy, &c.tables[*i])).collect(),
                Err(_) => Vec::new(),
            };
            format!("[{}]", names.join(", "))
        }
        (Query::Best(_), _) => format!("[{}]", ACTS[0]),
        _ => "0".into(),
    }
}

/// What each check asserts.
fn asserted(program: &Program) -> Vec<String> {
    let interp = Interp::new(program);
    let each = program.queries.iter();
    each.map(|q| expectation(program, q, &interp.answer(q))).collect()
}

fn code(d: &omen_diag::Diagnostic) -> String {
    d.code.as_str().to_string()
}

/// Compares every query of a program.
pub fn differential(program: &Program) -> Outcome {
    // A shrunk candidate may not even be closed, so the checker goes first.
    let lists = vec![format!("[{}]", ACTS[0]); program.queries.len()];
    let blank: Vec<String> = program
        .queries
        .iter()
        .zip(lists)
        .map(|(q, list)| if matches!(q, Query::Best(_)) { list } else { "0".into() })
        .collect();
    let checked = omen_mir::check(ENTRY, &files(&program.print(Roots::Checks(&blank))));
    if checked.compiled.is_none() {
        let errors = || checked.diagnostics.iter().filter(|d| d.is_error());
        if let Some(d) = errors().find(|d| d.code.as_str() == "E-INTERNAL") {
            return Outcome::Differs(format!("E-INTERNAL: {}", d.message));
        }
        return Outcome::Rejected(errors().next().map_or_else(|| "none".into(), code));
    }
    let interp = Interp::new(program);
    let answers: Vec<Answer> = program.queries.iter().map(|q| interp.answer(q)).collect();
    let asked = asserted(program);
    let source = program.print(Roots::Checks(&asked));
    let response = omen_infer::respond_test(ENTRY, &files(&source), &options(CHECK_WORLDS), &[]);
    if let Some(d) = response.diagnostics.iter().find(|d| d.code.as_str() == "E-INTERNAL") {
        return Outcome::Differs(format!("E-INTERNAL: {}", d.message));
    }
    let Some(report) = &response.report else {
        let first = response.diagnostics.iter().find(|d| d.is_error());
        return Outcome::Rejected(first.map_or_else(|| "none".into(), code));
    };
    let (mut compared, mut skipped) = (0, 0);
    for (i, (query, expected)) in program.queries.iter().zip(&answers).enumerate() {
        if matches!(expected, Answer::Skip(_)) {
            skipped += 1;
            continue;
        }
        match agree(&response, report, i, query, expected) {
            Ok(true) => compared += 1,
            Ok(false) => skipped += 1,
            Err(found) => {
                return Outcome::Differs(format!(
                    "query c{i}: the interpreter says {}, the engine {found}",
                    show(expected)
                ));
            }
        }
    }
    Outcome::Agreed { compared, skipped }
}

fn show(answer: &Answer) -> String {
    match answer {
        Answer::Value(x) => format!("value {x}"),
        other => format!("{other:?}"),
    }
}

/// `Ok(false)` when the engine ran out of budget.
fn agree(
    response: &Response,
    report: &serde_json::Value,
    i: usize,
    query: &Query,
    expected: &Answer,
) -> Result<bool, String> {
    let root = format!("check:m.c{i}");
    let own: Vec<_> =
        response.diagnostics.iter().filter(|d| d.context.get("root") == Some(&root)).collect();
    if own.iter().any(|d| d.code.as_str() == "E-BUDGET") {
        return Ok(false);
    }
    let errors: Vec<_> = own.iter().filter(|d| d.is_error()).collect();
    if *expected == Answer::Unsupported {
        return match errors.iter().any(|d| d.code.as_str() == "E-SUPPORT") {
            true => Ok(true),
            false => Err(format!("evaluated it: {}", rows(report, &root))),
        };
    }
    if let Some(d) = errors.iter().find(|d| d.code.as_str() != "E-CHECK") {
        return Err(format!("failed with {}: {}", code(d), d.message));
    }
    let statuses: Vec<String> = report["checks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["root"] == root.as_str())
        .map(|r| r["status"].as_str().unwrap_or_default().to_string())
        .collect();
    if statuses.is_empty() {
        return Err("reported no row".into());
    }
    let passed = statuses.iter().all(|s| s == "pass");
    match expected {
        Answer::Holds(holds) if *holds == passed => Ok(true),
        Answer::Holds(_) => Err(format!("says {statuses:?}")),
        Answer::Best(_) if passed => Ok(true),
        Answer::Best(_) => Err("has another best set".into()),
        Answer::Value(x) => {
            let actual = errors.iter().find_map(|d| d.context.get("actual"));
            let found = match (passed, actual) {
                (true, _) => Rat::zero(),
                (false, Some(text)) => {
                    Rat::parse(text).ok_or_else(|| format!("reports `{text}`"))?
                }
                (false, None) => return Err(format!("says {statuses:?} for {query:?}")),
            };
            if found == *x { Ok(true) } else { Err(format!("value {found}")) }
        }
        Answer::Unsupported | Answer::Skip(_) => Ok(true),
    }
}

fn rows(report: &serde_json::Value, root: &str) -> String {
    let rows = report["checks"].as_array().into_iter().flatten().filter(|r| r["root"] == root);
    rows.map(|r| r.to_string()).collect::<Vec<_>>().join(" ")
}

/// The kind of a disagreement, which shrinking must preserve.
pub fn kind(why: &str) -> String {
    let why = why.split_once(": ").map_or(
        why,
        |(head, rest)| {
            if head.starts_with("query ") { rest } else { why }
        },
    );
    let mut words = why.split_once("the engine ").map_or(why, |x| x.1).split_whitespace();
    let first = words.next().unwrap_or_default();
    let second = if first == "failed" { words.nth(1).unwrap_or_default() } else { "" };
    format!("{first} {second}")
}

/// Shrinks a disagreement and describes it with its seed and source.
pub fn report(seed: u64, program: &Program, why: &str) -> String {
    let wanted = kind(why);
    let same = |p: &Program| matches!(differential(p), Outcome::Differs(w) if kind(&w) == wanted);
    let small = crate::shrink::shrink(program.clone(), same);
    let now = match differential(&small) {
        Outcome::Differs(w) => w,
        _ => why.to_string(),
    };
    format!(
        "seed {seed}: {now}\n{}",
        crate::shrink::minimal_source(&small, Roots::Checks(&asserted(&small)))
    )
}
