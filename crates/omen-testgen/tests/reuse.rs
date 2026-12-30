//! Reuse of repeatable calls, in memory and from a store, changes no byte.

use omen_infer::{Host, Kind, Options, Schedule, Store, with_schedule};
use omen_testgen::ast::Roots;
use omen_testgen::corpus;
use omen_testgen::oracle::{ENTRY, files, options};
use omen_testgen::{cases, r#gen, par_map};
use std::collections::BTreeMap;
use std::sync::Mutex;

type Files = BTreeMap<String, String>;

type Kept = BTreeMap<(Kind, Vec<u8>), Vec<u8>>;

/// A store without a file. It counts what it served.
#[derive(Default)]
struct Memory {
    kept: Mutex<Kept>,
    hits: Mutex<BTreeMap<Kind, usize>>,
}

impl Memory {
    fn hits(&self, kind: Kind) -> usize {
        self.hits.lock().unwrap().get(&kind).copied().unwrap_or(0)
    }
}

impl Store for Memory {
    fn build(&self) -> [u8; 32] {
        [7; 32]
    }
    fn load(&self, kind: Kind, manifest: &[u8]) -> Option<Vec<u8>> {
        let found = self.kept.lock().unwrap().get(&(kind, manifest.to_vec())).cloned()?;
        *self.hits.lock().unwrap().entry(kind).or_default() += 1;
        Some(found)
    }
    fn save(&self, kind: Kind, manifest: Vec<u8>, payload: Vec<u8>) {
        self.kept.lock().unwrap().insert((kind, manifest), payload);
    }
}

#[derive(Clone, Copy, Debug)]
enum Op {
    Run,
    Test,
}

fn ask(op: Op, entry: &str, files: &Files, options: &Options, host: &Host<'_>) -> String {
    let respond = match op {
        Op::Run => omen_infer::respond_run_on,
        Op::Test => omen_infer::respond_test_on,
    };
    respond(entry, files, options, &[], host).to_json()
}

/// Compares every way to reuse with none, and gives the rows found when warm.
fn agree(op: Op, entry: &str, files: &Files, worlds: u64) -> Result<usize, String> {
    let options = options(worlds);
    let run = |host: Host<'_>| ask(op, entry, files, &options, &host);
    let expected = run(Host { reuse: false, ..Host::default() });
    let same = |what: &str, got: String| match got == expected {
        true => Ok(()),
        false => Err(format!("{entry}, {op:?}, {worlds} worlds, {what}\n{expected}\n{got}")),
    };
    same("in memory", run(Host::default()))?;
    let store = Memory::default();
    let host = Host { store: Some(&store), ..Host::default() };
    same("filling a store", run(host))?;
    same("from a store", run(host))?;
    let split = with_schedule(Schedule { workers: 3, reversed: true }, || run(host));
    same("from a store, split", split)?;
    Ok(store.hits(Kind::Rows))
}

#[test]
fn programs_agree_with_and_without_reuse() {
    let mut all = corpus::seeds();
    let entry = "used_van.omn".to_string();
    let text = std::fs::read_to_string(corpus::root().join("examples").join(&entry)).unwrap();
    all.push(corpus::Seed { files: Files::from([(entry.clone(), text)]), entry });
    let found = std::thread::scope(|scope| {
        let mut work = Vec::new();
        for seed in &all {
            // More than a chunk, and not a multiple of one.
            work.push(scope.spawn(|| agree(Op::Run, &seed.entry, &seed.files, 1_300)));
            work.push(scope.spawn(|| agree(Op::Test, &seed.entry, &seed.files, 257)));
        }
        work.into_iter().map(|w| w.join().expect("a worker finished")).collect::<Vec<_>>()
    });
    let hits: Vec<usize> = found.into_iter().map(|r| r.unwrap_or_else(|e| panic!("{e}"))).collect();
    assert!(hits.iter().filter(|n| **n > 0).count() >= 6, "{hits:?}");
}

#[test]
fn generated_programs_agree_with_and_without_reuse() {
    let found = par_map(cases(60), |seed| {
        let program = r#gen::program(seed);
        let checks: Vec<String> = program.queries.iter().map(|_| "0".into()).collect();
        let mut hits = 0;
        for (op, roots) in [(Op::Run, Roots::Reports), (Op::Test, Roots::Checks(&checks))] {
            let source = program.print(roots);
            hits += agree(op, ENTRY, &files(&source), 300)
                .unwrap_or_else(|e| panic!("seed {seed}\n{source}\n{e}"));
        }
        hits
    });
    assert!(found.iter().sum::<usize>() > 0, "no generated program had a call to reuse");
}

const TOTAL: &str = r#"
let half = guess(1 / 2, "a coin");
let low = guess(1 / 4, "a bent coin");
fn total(p: Prob) -> Int {
    fold([0, 1, 2], 0, |n, i| n + (if sample(("k", i), Bernoulli(p), now) { 1 } else { 0 }))
}
fn once(p: Prob) -> Int { if sample(("k", 2), Bernoulli(p), now) { 1 } else { 0 } }
fn rare() -> Bool { sample("a", Bernoulli(half), now) && sample("b", Bernoulli(half), now) }
// Shares addresses with `total` only in rare worlds.
fn sometimes(p: Prob) -> Int {
    let near = rare();
    fold([0, 1, 2], 0, |n, i| {
        let hit = if near {
            sample(("k", i), Bernoulli(p), now)
        } else {
            sample(("j", i), Bernoulli(p), now)
        };
        n + (if hit { 1 } else { 0 })
    })
}
report one = total(half);
report other = total(low);
report third = sometimes(low);
"#;

/// Calls that share an address. A stored result must not hide the conflict,
/// which appears only after worlds in which results are already reused.
#[test]
fn conflicts_are_found_behind_reused_calls() {
    let conflicts = [
        // Both kept, both certified in earlier worlds, in either order.
        "total(half) + sometimes(low)",
        "sometimes(low) + total(half)",
        "if rare() { total(half) + total(low) } else { total(half) }",
        "if rare() { total(low) + total(half) } else { total(half) }",
        // One kept and one always live, on either side.
        "total(half) + (if rare() { once(low) } else { 0 })",
        "(if rare() { once(low) } else { 0 }) + total(half)",
    ];
    let sound = [
        "total(half) + once(half)",
        "once(half) + total(half)",
        "total(half) + sometimes(half)",
        "if rare() { total(half) } else { total(low) }",
        "total(half) + total(half)",
    ];
    for (faulty, value) in
        conflicts.iter().map(|v| (true, v)).chain(sound.iter().map(|v| (false, v)))
    {
        let source = format!("{TOTAL}\nreport both = {value};\nxray both;\n");
        let files = files(&source);
        let hits = agree(Op::Run, ENTRY, &files, 1_100).unwrap_or_else(|e| panic!("{value}\n{e}"));
        assert!(hits > 0, "{value}");
        let response = ask(Op::Run, ENTRY, &files, &options(1_100), &Host::default());
        let response: serde_json::Value = serde_json::from_str(&response).unwrap();
        let clash =
            response["diagnostics"].as_array().unwrap().iter().find(|d| d["code"] == "E-KEY");
        assert_eq!(clash.is_some(), faulty, "{value}\n{response}");
        match clash {
            Some(clash) => assert_ne!(clash["context"]["world"], "0", "{value}"),
            None => assert_eq!(response["exit"], 0, "{value}\n{response}"),
        }
    }
}

/// A small population is the start of a large one.
#[test]
fn a_small_population_reads_a_large_one() {
    let source = format!("{TOTAL}\nreport both = total(half) * 2;\n");
    let files = files(&source);
    let store = Memory::default();
    let host = Host { store: Some(&store), ..Host::default() };
    ask(Op::Run, ENTRY, &files, &options(2_100), &host);
    let (kept, before) = (store.kept.lock().unwrap().len(), store.hits(Kind::Rows));
    let small = ask(Op::Run, ENTRY, &files, &options(700), &host);
    assert!(store.hits(Kind::Rows) > before);
    assert_eq!(store.kept.lock().unwrap().len(), kept, "nothing was simulated again");
    let plain = Host { reuse: false, ..Host::default() };
    assert_eq!(small, ask(Op::Run, ENTRY, &files, &options(700), &plain));
}
