//! O1: the engine's exact mode equals the reference interpreter.

use omen_testgen::oracle::{Outcome, differential, kind, report};
use omen_testgen::{cases, first_seed, r#gen, par_map};
use std::collections::BTreeMap;

#[test]
fn exact_mode_matches_the_interpreter() {
    let n = cases(600);
    let outcomes = par_map(n, |seed| differential(&r#gen::program(seed)));
    let (mut compared, mut skipped) = (0, 0);
    let mut rejected: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    let mut failures: BTreeMap<String, (u64, u64, String)> = BTreeMap::new();
    for (seed, outcome) in outcomes.into_iter().enumerate() {
        let seed = first_seed() + seed as u64;
        match outcome {
            Outcome::Rejected(code) => rejected.entry(code).or_insert((0, seed)).0 += 1,
            Outcome::Agreed { compared: c, skipped: s } => {
                compared += c;
                skipped += s;
            }
            Outcome::Differs(why) => failures.entry(kind(&why)).or_insert((0, seed, why)).0 += 1,
        }
    }
    let refused: u64 = rejected.values().map(|r| r.0).sum();
    let stats = format!(
        "{n} programs: {refused} rejected by the checker, by code (count, first seed) \
         {rejected:?}; {compared} queries agreed, {skipped} left without a verdict"
    );
    println!("{stats}");
    if !failures.is_empty() {
        let shown: Vec<String> = failures
            .values()
            .take(3)
            .map(|(count, seed, why)| {
                format!("{count} like this.\n{}", report(*seed, &r#gen::program(*seed), why))
            })
            .collect();
        panic!("{stats}\n\n{}", shown.join("\n\n"));
    }
    assert!(refused * 10 < n, "the generator lost its acceptance rate. {stats}");
    assert!(compared as u64 > n, "too few queries were compared. {stats}");
}
