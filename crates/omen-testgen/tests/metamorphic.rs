//! O5: formatting, unused draws, the spelling of short circuits and random
//! inventory programs.

use omen_diag::{Response, SourceFile};
use omen_testgen::ast::{Program, Roots};
use omen_testgen::corpus::seeds;
use omen_testgen::meta::{short_circuits_as_ifs, with_unused_draw};
use omen_testgen::oracle::{ENTRY, Outcome, differential, files, options};
use omen_testgen::rng::Rng;
use omen_testgen::{cases, r#gen, mutate, par_map};
use omen_vm::inventory::{Description, Ledger, Token};
use serde_json::Value;
use std::collections::BTreeMap;

type Files = BTreeMap<String, String>;

fn formatted(name: &str, text: &str) -> String {
    omen_syntax::format_source(&SourceFile::new(name, text)).expect("it parses")
}

fn digest(entry: &str, files: &Files) -> String {
    let checked = omen_mir::check(entry, files);
    let errors: Vec<_> = checked.diagnostics.iter().filter(|d| d.is_error()).collect();
    checked.compiled.unwrap_or_else(|| panic!("{entry} does not check: {errors:#?}")).digest
}

/// Both reports of a program, as far as it has them.
fn reports(entry: &str, files: &Files) -> [Option<Value>; 2] {
    let options = options(100);
    let answers: [Response; 2] = [
        omen_infer::respond_run(entry, files, &options, &[]),
        omen_infer::respond_test(entry, files, &options, &[]),
    ];
    answers.map(|r| r.report)
}

/// Reflows `entry`, formats it, and compares everything with the original.
fn same_after_formatting(rng: &mut Rng, entry: &str, original: &Files) {
    let text = &original[entry];
    let moved = mutate::layout(rng, text);
    let once = formatted(entry, &moved);
    assert_eq!(formatted(entry, &once), once, "not idempotent\n{moved}");
    let mut rewritten = original.clone();
    rewritten.insert(entry.to_string(), once.clone());
    assert_eq!(digest(entry, &rewritten), digest(entry, original), "another program\n{once}");
    assert_eq!(reports(entry, &rewritten), reports(entry, original), "another result\n{once}");
}

/// Generated programs in both forms that pass the checker.
fn generated(seed: u64) -> Vec<Files> {
    let program = r#gen::program(seed);
    let zeros: Vec<String> = program.queries.iter().map(|_| "0".into()).collect();
    [Roots::Reports, Roots::Checks(&zeros)]
        .into_iter()
        .map(|roots| files(&program.print(roots)))
        .filter(|f| omen_mir::check(ENTRY, f).compiled.is_some())
        .collect()
}

#[test]
fn formatting_changes_neither_digest_nor_results() {
    let count = par_map(cases(30), |seed| {
        let mut rng = Rng::new(seed);
        let programs = generated(seed);
        programs.iter().for_each(|f| same_after_formatting(&mut rng, ENTRY, f));
        programs.len()
    });
    assert!(count.iter().sum::<usize>() > cases(30) as usize);
    for (i, seed) in seeds().iter().enumerate() {
        same_after_formatting(&mut Rng::new(i as u64), &seed.entry, &seed.files);
    }
}

/// What a report says about outcomes, without the sources behind them.
fn numbers(program: &Program) -> Option<Vec<Value>> {
    let source = program.print(Roots::Reports);
    let response = omen_infer::respond_run(ENTRY, &files(&source), &options(500), &[]);
    let report = response.report?;
    let outcomes = report["outcomes"].as_array()?.iter().map(|row| {
        let mut row = row.clone();
        row.as_object_mut().expect("a row").remove("sources");
        row
    });
    Some(outcomes.chain(report["rankings"].as_array()?.iter().cloned()).collect())
}

/// Both programs match the interpreter and report the same numbers.
fn equivalent(rewrite: fn(&Program) -> Program, what: &str) {
    let compared = par_map(cases(60), |seed| {
        let program = r#gen::program(seed);
        let other = rewrite(&program);
        let before = differential(&program);
        let after = differential(&other);
        match (before, after) {
            (Outcome::Agreed { compared: a, .. }, Outcome::Agreed { compared: b, .. }) => {
                assert!(a == b, "seed {seed}, {what}: {a} and {b} verdicts");
            }
            (Outcome::Rejected(a), Outcome::Rejected(b)) => assert_eq!(a, b, "seed {seed}"),
            (_, Outcome::Differs(why)) | (Outcome::Differs(why), _) => {
                panic!("seed {seed}, {what}: {why}")
            }
            _ => panic!(
                "seed {seed}, {what}: only one form checks\n{}\n{}",
                program.print(Roots::Reports),
                other.print(Roots::Reports)
            ),
        }
        let numbers_before = numbers(&program);
        assert_eq!(numbers(&other), numbers_before, "seed {seed}, {what}");
        u64::from(numbers_before.is_some_and(|n| !n.is_empty()))
    });
    assert!(compared.iter().sum::<u64>() > cases(60) / 2, "too few programs ran");
}

#[test]
fn an_unused_keyed_draw_changes_nothing() {
    equivalent(with_unused_draw, "unused draw");
}

#[test]
fn short_circuits_equal_their_ifs() {
    equivalent(short_circuits_as_ifs, "short circuit as if");
}

/// `by_policy` runs what a comparison under CDT runs, in the same worlds.
#[test]
fn a_table_by_candidate_has_the_scores_of_the_comparison() {
    let compared = par_map(cases(300), |seed| {
        let mut source = r#gen::program(seed).print(Roots::Reports);
        let tables: String = source
            .lines()
            .filter_map(|line| {
                let (name, study) =
                    line.strip_prefix("report ")?.split_once(" = under(CDT, EU, ")?;
                Some(format!("report by_{name} = by_policy({study}\n"))
            })
            .collect();
        source.push_str(&tables);
        let response = omen_infer::respond_run(ENTRY, &files(&source), &options(200), &[]);
        let Some(report) = response.report else { return 0 };
        let mut found = 0;
        for ranking in report["rankings"].as_array().unwrap() {
            let (root, stratum) = (ranking["root"].as_str().unwrap(), &ranking["stratum"]);
            let table = root.replace("report:m.", "report:m.by_");
            let means: Vec<_> = report["outcomes"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|o| o["root"] == table.as_str() && o["stratum"] == *stratum)
                .map(|o| (o["policy"].clone(), o["mean"].clone()))
                .collect();
            if means.is_empty() {
                continue;
            }
            let scores = ranking["scores"].as_array().unwrap();
            assert_eq!(means.len(), scores.len(), "seed {seed}\n{source}");
            for (score, (policy, mean)) in scores.iter().zip(means) {
                assert_eq!(score["policy"], policy, "seed {seed}\n{source}");
                let (a, b) = (score["score"].as_f64().unwrap(), mean.as_f64().unwrap());
                let slack = 1e-9 * a.abs().max(1.0);
                assert!((a - b).abs() <= slack, "seed {seed}: {a} {b}\n{source}");
                found += 1;
            }
        }
        found
    });
    let compared: usize = compared.into_iter().sum();
    assert!(compared > 50, "{compared} scores compared");
}

/// Units and basis of the live lots, tracked beside the ledger.
fn totals(model: &[(Token, i64, i64)]) -> (i64, i64) {
    model.iter().fold((0, 0), |(q, b), t| (q + t.1, b + t.2))
}

#[test]
fn random_inventory_programs_conserve_units() {
    for seed in 0..cases(400) {
        let mut rng = Rng::new(seed);
        let mut ledger = Ledger::new(seed as i64);
        let lots: Vec<Description> = (0..1 + rng.below(4))
            .map(|i| Description {
                ledger: "book".into(),
                asset: ["AAA", "BBB"][rng.below(2)].into(),
                lot: format!("lot{i}").into(),
                quantity: 1 + rng.below(1000) as i64,
                basis: rng.below(100_000) as i64,
                attributes: Vec::new(),
            })
            .collect();
        let tokens = ledger.issue("snapshot", &lots).expect("good lots");
        let mut live: Vec<(Token, i64, i64)> =
            tokens.into_iter().zip(&lots).map(|(t, l)| (t, l.quantity, l.basis)).collect();
        let issued = totals(&live);
        let mut disposed = (0, 0);
        for _ in 0..rng.below(30) {
            if live.is_empty() {
                break;
            }
            let at = rng.below(live.len());
            let (token, quantity, basis) = live.swap_remove(at);
            match rng.below(3) {
                0 if quantity > 1 => {
                    let first = 1 + rng.below(quantity as usize - 1) as i64;
                    let (a, b) = ledger.split(token, first).expect("a proper split");
                    let (ma, mb) = (ledger.peek(&a), ledger.peek(&b));
                    assert_eq!((ma.quantity, mb.quantity), (first, quantity - first));
                    let share = i128::from(basis) * i128::from(first) / i128::from(quantity);
                    assert_eq!(i128::from(ma.basis), share, "seed {seed}");
                    assert_eq!(ma.basis + mb.basis, basis, "seed {seed}");
                    live.push((a, ma.quantity, ma.basis));
                    live.push((b, mb.quantity, mb.basis));
                }
                1 => {
                    let asset = ledger.peek(&token).id.asset;
                    let other = live.iter().position(|t| ledger.peek(&t.0).id.asset == asset);
                    match other {
                        Some(other) => {
                            let (b, q, c) = live.swap_remove(other);
                            let merged = ledger.merge(token, b).expect("one asset");
                            let found = ledger.peek(&merged);
                            assert_eq!(
                                (found.quantity, found.basis),
                                (quantity + q, basis + c),
                                "seed {seed}"
                            );
                            live.push((merged, found.quantity, found.basis));
                        }
                        None => live.push((token, quantity, basis)),
                    }
                }
                _ => {
                    assert_eq!(ledger.dispose(token).expect("own lot"), (quantity, basis));
                    disposed = (disposed.0 + quantity, disposed.1 + basis);
                }
            }
            let held = totals(&live);
            assert_eq!((held.0 + disposed.0, held.1 + disposed.1), issued, "seed {seed}");
        }
        // Returning everything closes. Losing one lot does not.
        let lose = !live.is_empty() && rng.chance(30);
        if lose {
            live.swap_remove(rng.below(live.len()));
        }
        let closed = ledger.close(live.into_iter().map(|t| t.0).collect());
        assert_eq!(closed.is_err(), lose, "seed {seed}: {:?}", closed.err().map(|f| f.message));
    }
}
