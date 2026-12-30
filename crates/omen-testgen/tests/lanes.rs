//! Worlds that run together give every byte that worlds run one by one give.

use omen_infer::{Host, Options, Scalar, Schedule, Soa64, Stop, WorldExecutor, with_schedule};
use omen_testgen::ast::Roots;
use omen_testgen::corpus;
use omen_testgen::oracle::{ENTRY, files, options};
use omen_testgen::{cases, r#gen, par_map};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

type Files = BTreeMap<String, String>;

/// Counts worlds by how their groups went.
#[derive(Default)]
struct Watched {
    together: AtomicU64,
    faults: AtomicU64,
    unfit: AtomicU64,
}

impl WorldExecutor for Watched {
    fn name(&self) -> &'static str {
        Soa64.name()
    }
    fn width(&self) -> usize {
        Soa64.width()
    }
    fn ran(&self, worlds: usize, outcome: Result<(), Stop>) {
        let count = match outcome {
            Ok(()) => &self.together,
            Err(Stop::Fault) => &self.faults,
            Err(Stop::Unfit(_)) => &self.unfit,
        };
        count.fetch_add(worlds as u64, Relaxed);
    }
}

#[derive(Clone, Copy, Debug)]
enum Op {
    Run,
    Test,
    Xray,
}

/// Compares the lanes with the reference, with and without reuse, and gives the
/// worlds that ran together, after a fault, and without lanes.
fn agree(op: Op, entry: &str, files: &Files, worlds: u64) -> Result<[u64; 3], String> {
    let options = match op {
        Op::Xray => Options { as_of: options(worlds).as_of, ..options(worlds) },
        _ => options(worlds),
    };
    let respond = match op {
        Op::Run => omen_infer::respond_run_on,
        Op::Test => omen_infer::respond_test_on,
        Op::Xray => omen_infer::respond_xray_on,
    };
    let run = |host: Host<'_>| respond(entry, files, &options, &[], &host).to_json();
    let watched = Watched::default();
    for reuse in [true, false] {
        let expected = run(Host { reuse, executor: &Scalar, ..Host::default() });
        let host = Host { reuse, executor: &watched, ..Host::default() };
        let split = Schedule { workers: 3, reversed: true };
        for (what, got) in [("in lanes", run(host)), ("split", with_schedule(split, || run(host)))]
        {
            if got != expected {
                return Err(format!(
                    "{entry}, {op:?}, {worlds} worlds, reuse {reuse}, {what}\n{expected}\n{got}"
                ));
            }
        }
    }
    let Watched { together, faults, unfit } = watched;
    Ok([together, faults, unfit].map(AtomicU64::into_inner))
}

#[test]
fn programs_agree_in_lanes() {
    let mut all = corpus::seeds();
    let entry = "used_van.omn".to_string();
    let text = std::fs::read_to_string(corpus::root().join("examples").join(&entry)).unwrap();
    all.push(corpus::Seed { files: Files::from([(entry.clone(), text)]), entry });
    let found = std::thread::scope(|scope| {
        let mut work = Vec::new();
        for seed in &all {
            // More than a chunk of rows, and not a multiple of one or of 64.
            work.push(scope.spawn(|| agree(Op::Run, &seed.entry, &seed.files, 1_100)));
            work.push(scope.spawn(|| agree(Op::Test, &seed.entry, &seed.files, 257)));
            work.push(scope.spawn(|| agree(Op::Xray, &seed.entry, &seed.files, 129)));
        }
        work.into_iter().map(|w| w.join().expect("a worker finished")).collect::<Vec<_>>()
    });
    let mut total = [0; 3];
    for found in found {
        let found = found.unwrap_or_else(|why| panic!("{why}"));
        total.iter_mut().zip(found).for_each(|(total, n)| *total += n);
    }
    let [together, faults, unfit] = total;
    assert!(together > 100_000 && faults * 50 < together, "{total:?}");
    assert_eq!(unfit, 0, "a program of the corpus has no wide form");
}

#[test]
fn generated_programs_agree_in_lanes() {
    let found = par_map(cases(120), |seed| {
        let program = r#gen::program(seed);
        let checks: Vec<String> = program.queries.iter().map(|_| "0".into()).collect();
        let mut total = [0; 3];
        for (op, roots) in [(Op::Run, Roots::Reports), (Op::Test, Roots::Checks(&checks))] {
            let source = program.print(roots);
            let found = agree(op, ENTRY, &files(&source), 130)
                .unwrap_or_else(|why| panic!("seed {seed}\n{source}\n{why}"));
            total.iter_mut().zip(found).for_each(|(total, n)| *total += n);
        }
        total
    });
    let sum = |at: usize| found.iter().map(|f| f[at]).sum::<u64>();
    let (together, unfit) = (sum(0), sum(2));
    assert!(together > 20 * unfit, "{together} together, {unfit} without a wide form");
}

const DRAWS: &str = r#"
let half = guess(1 / 2, "a coin");
fn flip(k: Int) -> Bool { sample(("flip", k), Bernoulli(half), now) }
fn die(k: Int) -> Int { sample(("die", k), UniformInt(0, 5), now) }
fn noise(k: Int) -> Real { sample(("noise", k), Normal(0, 1), now) }
fn rare(n: Int) -> Bool { fold([0, 1, 2, 3], true, |all, k| all && die(n + k) == 0) }
"#;

/// Gives every number above two a name with a source, as the checker wants.
fn sourced(value: &str) -> String {
    let mut names = BTreeMap::new();
    let mut body = String::new();
    let mut word = String::new();
    let text = format!("{DRAWS}\nreport it = {value};\n");
    for c in text.chars() {
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
            continue;
        }
        match word.parse::<u64>() {
            Ok(number) if number > 2 => {
                names.insert(number, format!("let n{number} = fact({number}, \"made up\");\n"));
                body.push_str(&format!("n{number}"));
            }
            _ => body.push_str(&word),
        }
        word.clear();
        body.push(c);
    }
    let names: String = names.into_values().collect();
    names + &body
}

/// Runs a program that has to pass the checker.
fn response(source: &str, worlds: u64) -> serde_json::Value {
    let text = omen_infer::respond_run(ENTRY, &files(source), &options(worlds), &[]).to_json();
    let response: serde_json::Value = serde_json::from_str(&text).unwrap();
    let refused = |d: &serde_json::Value| d["severity"] == "error" && d["phase"] == "types";
    let refused = response["diagnostics"].as_array().unwrap().iter().find(|d| refused(d));
    assert!(refused.is_none() && !response["report"].is_null(), "{source}\n{response}");
    response
}

/// Lanes that part, meet again and read lists of their own.
#[test]
fn lanes_that_part_agree() {
    let programs = [
        // Nested matches, and operands that wait below a branch.
        "1 + (if flip(1) { if flip(2) { die(1) } else { die(2) * 2 } } else { 3 }) * die(3)",
        "match (if flip(1) { Some(die(1)) } else { None }) { Some(n) => n * 2, None => die(2) }",
        // The second operand runs in some lanes only.
        "if flip(1) && die(1) > 2 || flip(3) && !flip(4) { 1 } else { 0 }",
        // Lists as long as each lane likes.
        "fold(if flip(1) { [die(1), die(2), die(3)] } else { [die(4)] }, 0, |a, x| a * 3 + x)",
        "len(scan(if flip(1) { [1, 2, 3] } else { [] }, 0, |a, x| a + x * die(x)))",
        "sum(map(if flip(1) { [1, 2, 3] } else { [4] }, |x| x * die(x)))",
        "(match get([10, 20, 30, 40], die(1)) { Some(n) => n, None => 0 }) + (if flip(1) { [1, 2][if flip(2) { 0 } else { 1 }] } else { 0 })",
        // Exact numbers that leave binary64, and zeros without a sign.
        "fold([1, 2, 3, 4, 5, 6, 7], 1 + die(1), |a, x| a * (90 + die(x)))",
        "(0 - die(1)) * 0 + max(die(2), 0 - 1) + min(die(3), 2)",
        "die(1) / 3 + die(2) / 7",
        "if noise(1) > 0 { 0 } else { noise(2) }",
        "max(noise(1), 0) * min(0 - 1, noise(2)) + abs(noise(3)) + floor(noise(4)) + round(noise(5))",
        "exp(noise(1)) / (1 + exp(noise(1))) + sqrt(abs(noise(2)))",
    ];
    let results = std::thread::scope(|scope| {
        let work: Vec<_> = programs
            .iter()
            .map(|value| {
                scope.spawn(move || {
                    let source = format!("{}xray it;\n", sourced(value));
                    response(&source, 1);
                    let widths = [1, 2, 63, 64, 65, 127, 128, 129];
                    let mut sum = 0;
                    for worlds in widths {
                        let found = agree(Op::Run, ENTRY, &files(&source), worlds)
                            .unwrap_or_else(|why| panic!("{value}\n{why}"));
                        sum += found[0];
                    }
                    (value, sum)
                })
            })
            .collect();
        work.into_iter().map(|w| w.join().expect("a worker finished")).collect::<Vec<_>>()
    });
    for (value, together) in results {
        assert!(together > 0, "`{value}` never ran together, or does not check");
    }
}

/// The first world that fails is reported, though later ones share its group.
#[test]
fn faults_are_found_in_order() {
    let faults = [
        ("1 / (if rare(1) { 0 } else { 1 + noise(9) * 0 })", "E-NUMERIC"),
        ("if rare(1) { ln(noise(1) - 100) } else { 0 }", "E-NUMERIC"),
        (
            "fold([1, 2, 3, 4], if rare(1) { 4000000000000000000 } else { 1 }, |a, x| a * 3)",
            "E-NUMERIC",
        ),
    ];
    for (value, code) in faults {
        let source = sourced(value);
        let response = response(&source, 6_000);
        let found = agree(Op::Run, ENTRY, &files(&source), 6_000);
        let found = found.unwrap_or_else(|why| panic!("{why}"));
        let first = &response["diagnostics"][0];
        assert_eq!(first["code"], code, "{value}\n{response}");
        assert!(first["context"]["world"].is_string(), "{value}\n{response}");
        assert!(found[1] > 0, "{value}: {found:?}");
    }
}
