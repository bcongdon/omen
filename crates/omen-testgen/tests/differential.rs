//! O1: the engine's exact mode equals the reference interpreter.

use omen_testgen::oracle::{Outcome, differential, kind, report};
use omen_testgen::{cases, first_seed, r#gen, par_map};
use std::collections::BTreeMap;

/// What the generator must keep writing.
const FORMS: [&str; 10] = [
    "record update",
    "xs[i]",
    "get",
    "scan",
    "map",
    "UniformIndex",
    "WeightedIndex",
    "window",
    "bootstrap_window",
    "bootstrap_blocks",
];

#[test]
fn exact_mode_matches_the_interpreter() {
    let n = cases(600);
    let outcomes = par_map(n, |seed| {
        let program = r#gen::program(seed);
        (differential(&program), program.forms())
    });
    let mut forms: BTreeMap<&str, u64> = FORMS.iter().map(|f| (*f, 0)).collect();
    let (mut compared, mut skipped) = (0, 0);
    let mut rejected: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    let mut failures: BTreeMap<String, (u64, u64, String)> = BTreeMap::new();
    for (seed, (outcome, used)) in outcomes.into_iter().enumerate() {
        let seed = first_seed() + seed as u64;
        match outcome {
            Outcome::Rejected(code) => rejected.entry(code).or_insert((0, seed)).0 += 1,
            Outcome::Agreed { compared: c, skipped: s } => {
                if c > 0 {
                    used.iter().for_each(|f| *forms.entry(f).or_default() += 1);
                }
                compared += c;
                skipped += s;
            }
            Outcome::Differs(why) => failures.entry(kind(&why)).or_insert((0, seed, why)).0 += 1,
        }
    }
    let refused: u64 = rejected.values().map(|r| r.0).sum();
    let stats = format!(
        "{n} programs: {refused} rejected by the checker, by code (count, first seed) \
         {rejected:?}; {compared} queries agreed, {skipped} left without a verdict; \
         programs compared by form {forms:?}"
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
    assert!(forms.values().all(|c| *c > n / 40), "a form is hardly ever compared. {stats}");
}
