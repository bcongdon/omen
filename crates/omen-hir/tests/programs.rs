//! Conformance programs, guide examples and lowering.

#[path = "../../omen-syntax/tests/common/mod.rs"]
mod common;

use common::{check_format, omn_blocks, programs, root};
use omen_diag::{guide, render_human_all};
use omen_hir::hir::*;
use omen_hir::{Builtin, Checked, EffectLabel, Standing, check};
use std::collections::{BTreeMap, BTreeSet};

fn run(entry: &str, files: &[(&str, &str)]) -> Checked {
    let files = files.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect();
    check(entry, &files)
}

fn program(text: &str) -> Program {
    let checked = run("m.omn", &[("m.omn", text)]);
    let shown = render_human_all(&checked.diagnostics, &checked.sources);
    checked.program.unwrap_or_else(|| panic!("{shown}"))
}

#[test]
fn programs_resolve_without_diagnostics() {
    let files: BTreeMap<String, String> = programs().into_iter().collect();
    for name in files.keys() {
        let checked = check(name, &files);
        assert!(
            checked.diagnostics.is_empty(),
            "{name}:\n{}",
            render_human_all(&checked.diagnostics, &checked.sources)
        );
        let program = checked.program.unwrap();
        assert!(!program.roots.is_empty(), "{name}");
        // Formatting must not move a single stable ID.
        let formatted: BTreeMap<String, String> =
            files.iter().map(|(n, t)| (n.clone(), check_format(n, t))).collect();
        assert_eq!(ids(&program), ids(&check(name, &formatted).program.unwrap()), "{name}");
    }
}

fn scopes(program: &Program) -> impl Iterator<Item = &Scope> {
    let symbols = program.symbols.iter().map(|s| &s.scope);
    symbols
        .chain(program.provides.iter().map(|p| &p.scope))
        .chain(program.roots.iter().map(|r| &r.scope))
}

/// All stable IDs, which must be unique.
fn ids(program: &Program) -> BTreeSet<String> {
    let sites = scopes(program).flat_map(|s| s.sites.iter().map(|s| s.id.clone()));
    let all: Vec<String> = program.symbols.iter().map(|s| s.id.clone()).chain(sites).collect();
    let unique: BTreeSet<String> = all.iter().cloned().collect();
    assert_eq!(all.len(), unique.len(), "stable IDs collide");
    unique
}

#[test]
fn guide_examples_parse_and_resolve() {
    let mut problems = String::new();
    let mut checked_blocks = 0;
    let overview = [("overview", guide::OVERVIEW)];
    let cards = guide::names().map(|n| (n, guide::card(n).unwrap()));
    for (name, text) in overview.into_iter().chain(cards) {
        for (i, block) in omn_blocks(text).iter().enumerate() {
            checked_blocks += 1;
            let checked = run("m.omn", &[("m.omn", block)]);
            if !checked.diagnostics.is_empty() {
                problems += &format!("--- {name} block {i}\n{block}");
                problems += &render_human_all(&checked.diagnostics, &checked.sources);
            } else {
                check_format(name, block);
            }
        }
    }
    assert!(problems.is_empty(), "{problems}");
    assert!(checked_blocks >= guide::names().count(), "only {checked_blocks} runnable examples");
}

#[test]
fn std_card_lists_the_whole_prelude() {
    let card = guide::card("std").unwrap();
    let words: BTreeSet<&str> =
        card.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).collect();
    let names = Builtin::all().map(Builtin::name).chain(Standing::ALL.map(Standing::as_str));
    let missing: Vec<&str> = names.filter(|n| !words.contains(n)).collect();
    assert!(missing.is_empty(), "missing from `omen guide std`: {missing:?}");
    let effects = guide::card("effects").unwrap();
    for label in EffectLabel::ALL {
        assert!(effects.contains(label.as_str()), "{label:?} missing from `omen guide effects`");
    }
}

#[test]
fn stable_ids_ignore_layout_and_unrelated_edits() {
    let before = program(
        "fn f(a: Int) -> Int { let x = a + 1; let y = g(x); y }\nfn g(a: Int) -> Int { a }\n",
    );
    let after = program(
        "// comment\nfn g(a: Int) -> Int { ((a)) }\n\nfn f(a: Int) -> Int {\n  let unrelated = 2;\n  let x = (a + { 1 });\n  let y = g((x));\n  y\n}\n",
    );
    let (before, after) = (ids(&before), ids(&after));
    let missing: Vec<_> = before.difference(&after).collect();
    assert!(missing.is_empty(), "{missing:?}");
    assert!(before.contains("m.f#body/let:y/arg0"), "{before:?}");
}

#[test]
fn draws_are_namespaced() {
    let p = program(
        "fn a() -> Int { 1 }\nstochastic fn b() -> Int { 1 }\npolicy P(v: Unit) -> Bool { true }\n",
    );
    let namespace = |id: &str| match &p.find(id).unwrap().def {
        Definition::Fn(f) => f.draw_namespace.clone(),
        Definition::Policy(f) => f.draw_namespace.clone(),
        _ => unreachable!(),
    };
    assert_eq!(
        (namespace("m.a"), namespace("m.b"), namespace("m.P")),
        ("m.omn".into(), "m.omn::b".into(), "m.omn".into())
    );
}

fn report(program: &Program) -> &Expr {
    &program.roots[0].value
}

#[test]
fn short_circuits_and_branches_become_cases() {
    let p = program("let a = true;\nreport r = a && !a || (if a { a } else { a });\n");
    let ExprKind::Case { scrutinee, arms, origin: CaseOrigin::Or } = &report(&p).kind else {
        panic!()
    };
    // a || b: true yields true without evaluating b.
    assert!(matches!(arms[0].pattern.kind, PatternKind::Bool(true)));
    assert!(matches!(arms[0].body.kind, ExprKind::Bool(true)));
    assert!(matches!(arms[1].body.kind, ExprKind::Case { origin: CaseOrigin::If, .. }));
    let ExprKind::Case { arms, origin: CaseOrigin::And, .. } = &scrutinee.kind else { panic!() };
    assert!(matches!(arms[0].body.kind, ExprKind::Prim { op: Prim::Not, .. }));
    assert!(matches!(arms[1].body.kind, ExprKind::Bool(false)));
}

#[test]
fn effects_and_handlers_are_explicit() {
    let p = program(
        "data H: List<Bool>;\nprovide H = [true];\nenum S { A, B }\npolicy P(v: Unit) -> S { A }\n\
         fn f(p: Prob) -> Real needs { Data<H>, Sample, Scenario<S>, Decide<P> } {\n\
           let prior = Beta(1, 1);\n let q = update prior from H using Bernoulli;\n\
           let d = decide @ now P(());\n let s = shadow(P, ());\n let n = Prob.check(0.5);\n 1 }\n\
         report r = under(CDT, EU, P, f(1));\nxray r;\n",
    );
    assert_eq!(p.roots[0].kind, RootKind::Report { xray: true });
    let ExprKind::Handle { handler, args } = &report(&p).kind else { panic!() };
    assert_eq!(handler.name(), "under");
    assert_eq!(
        (0..4).map(|i| handler.suspends(i)).collect::<Vec<_>>(),
        [false, false, false, true]
    );
    assert_eq!(args.len(), 4);
    let Definition::Fn(f) = &p.find("m.f").unwrap().def else { panic!() };
    let hook = p.symbols.iter().position(|s| s.id == "m.H").map(|i| SymbolId(i as u32));
    let needs = f.needs.as_ref().unwrap();
    assert_eq!(needs.len(), 4);
    assert_eq!((needs[0].label, needs[0].index), (EffectLabel::Data, hook));
    let ExprKind::Block { lets, .. } = &f.body.kind else { panic!() };
    let ExprKind::Update { log, .. } = &lets[1].value.kind else { panic!() };
    assert!(matches!(log.kind, ExprKind::ReadData(id) if Some(id) == hook));
    assert!(matches!(lets[2].value.kind, ExprKind::Decide { .. }));
    assert!(matches!(&lets[3].value.kind, ExprKind::Perform { op, .. } if op.name() == "shadow"));
    let ExprKind::Call { callee, .. } = &lets[4].value.kind else { panic!() };
    assert!(matches!(callee.kind, ExprKind::CheckedNarrow(_)));
}

#[test]
fn locals_shadow_modules_and_the_prelude() {
    let p =
        program("let x = 1;\nfn f(now: Int) -> Int { let x = now; let x = x; let max = x; max }\n");
    let symbol = p.find("m.f").unwrap();
    let Definition::Fn(f) = &symbol.def else { panic!() };
    let ExprKind::Block { lets, result } = &f.body.kind else { panic!() };
    let ExprKind::Local(id) = lets[1].value.kind else { panic!() };
    assert_eq!(id, LocalId(1), "an initializer sees the earlier binding");
    assert!(matches!(result.kind, ExprKind::Local(LocalId(3))));
}

#[test]
fn imports_resolve_in_dependency_order() {
    let files = [
        (
            "a/main.omn",
            "import \"../lib/x.omn\" as x;\nimport \"y.omn\" as y;\nreport r = x.f(y.D);\n",
        ),
        (
            "lib/x.omn",
            "import \"../a/y.omn\" as y;\npub fn f(a: List<Bool>) -> Int { y.k }\nreport hidden = 1;\n",
        ),
        ("a/y.omn", "pub data D: List<Bool>;\nprovide D = [];\npub let k = 1;\n"),
        ("unused.omn", "this is not Omen"),
    ];
    let checked = run("a/main.omn", &files);
    assert!(checked.diagnostics.is_empty(), "{:#?}", checked.diagnostics);
    let p = checked.program.unwrap();
    let names: Vec<&str> = p.modules.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["a.y", "lib.x", "a.main"]);
    assert_eq!(p.module(p.entry).name, "a.main");
    // Hook IDs are project-relative. Only the entry's roots exist, but fixtures load once each.
    assert!(p.find("a.y.D").is_some());
    assert_eq!(p.roots.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["report:a.main.r"]);
    assert_eq!(p.provides.len(), 1);
}

#[test]
fn deep_programs_lower_without_overflow() {
    let depth = omen_syntax::MAX_DEPTH as usize - 10;
    for text in [
        format!("let x = {}1{};", "(".repeat(depth), ")".repeat(depth)),
        format!("let x = {}1{};", "[".repeat(depth), "]".repeat(depth)),
        format!("let x = true{};", " && true".repeat(depth)),
        format!("let x = {}1{};", "{ let a = 1; ".repeat(depth / 2), " }".repeat(depth / 2)),
    ] {
        program(&text);
        check_format("m.omn", &text);
    }
}

#[test]
fn specification_blocks_that_are_whole_files_resolve() {
    // Fragments in the specs refer to bindings outside them, so only syntax is checked there.
    let skill = std::fs::read_to_string(root().join("skills/omen/SKILL.md")).unwrap();
    for block in omn_blocks(&skill) {
        program(&block);
    }
}
