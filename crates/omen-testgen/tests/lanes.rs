//! Worlds that run together give every byte that worlds run one by one give,
//! whether an interpreter or a compiler does the numeric part.

use omen_infer::plan::{Kernel, Loops, Plan};
use omen_infer::{Host, Options, Scalar, Schedule, Soa64, Stop, WorldExecutor, with_schedule};
use omen_jit::Jit;
use omen_testgen::ast::Roots;
use omen_testgen::corpus;
use omen_testgen::oracle::{ENTRY, files, options};
use omen_testgen::{cases, r#gen, par_map};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

type Files = BTreeMap<String, String>;

/// Who runs plans, and how soon.
#[derive(Clone, Copy, Debug)]
enum Code {
    /// Nobody: every instruction goes through the interpreter.
    None,
    /// As in a host.
    Loops,
    /// Every plan at its first chance.
    Eager,
    Jit,
}

/// Counts worlds by how their groups went, and plans.
struct Watched<'j> {
    code: Code,
    jit: &'j Jit,
    plans: AtomicU64,
    together: AtomicU64,
    faults: AtomicU64,
    unfit: AtomicU64,
}

impl WorldExecutor for Watched<'_> {
    fn name(&self) -> &'static str {
        Soa64.name()
    }
    fn width(&self) -> usize {
        Soa64.width()
    }
    fn compile(&self, plan: &Plan) -> Option<Box<dyn Kernel>> {
        self.plans.fetch_add(1, Relaxed);
        match self.code {
            Code::None => None,
            Code::Loops => Soa64.compile(plan),
            Code::Eager => Some(Box::new(Loops(plan.clone()))),
            Code::Jit => self.jit.compile(plan),
        }
    }
    fn patience(&self) -> u32 {
        match self.code {
            Code::Loops => Soa64.patience(),
            _ => 1,
        }
    }
    fn ran(&self, worlds: usize, outcome: Result<(), Stop>) {
        let count = match outcome {
            Ok(()) => &self.together,
            Err(Stop::Fault) => &self.faults,
            // `assume_prior` runs one world at a time by design.
            Err(Stop::Unfit("a prior over scenarios")) => return,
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
/// worlds that ran together, after a fault, and without lanes, and the plans that
/// were compiled.
fn agree(op: Op, entry: &str, files: &Files, worlds: u64) -> Result<[u64; 4], String> {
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
    let jit = Jit::eager();
    let mut total = [0; 4];
    for reuse in [true, false] {
        let expected = run(Host { reuse, executor: &Scalar, ..Host::default() });
        let alone = Schedule { workers: 1, reversed: false };
        let split = Schedule { workers: 3, reversed: true };
        let ways =
            [(Code::None, alone), (Code::Loops, split), (Code::Eager, split), (Code::Jit, alone)];
        for (code, schedule) in ways {
            let [plans, together, faults, unfit] = [const { AtomicU64::new(0) }; 4];
            let watched = Watched { code, jit: &jit, plans, together, faults, unfit };
            let host = Host { reuse, executor: &watched, ..Host::default() };
            let got = with_schedule(schedule, || run(host));
            if got != expected {
                return Err(format!(
                    "{entry}, {op:?}, {worlds} worlds, reuse {reuse}, {code:?}\n{expected}\n{got}"
                ));
            }
            let Watched { plans, together, faults, unfit, .. } = watched;
            let plans = if matches!(code, Code::Jit) { plans } else { AtomicU64::new(0) };
            for (total, own) in total.iter_mut().zip([together, faults, unfit, plans]) {
                *total += own.into_inner();
            }
        }
    }
    if jit.works() && jit.spent().refused > 0 {
        return Err(format!("{entry}: {:?}", jit.spent()));
    }
    Ok(total)
}

#[test]
fn programs_agree_in_lanes() {
    let all = corpus::seeds();
    let found = std::thread::scope(|scope| {
        let mut work = Vec::new();
        for seed in &all {
            // More than a chunk of rows, and not a multiple of one or of 64. The
            // examples sweep many inputs, so they get fewer.
            let worlds = if seed.files.contains_key("used_van.omn") { 200 } else { 1_100 };
            work.push(scope.spawn(move || agree(Op::Run, &seed.entry, &seed.files, worlds)));
            work.push(scope.spawn(|| agree(Op::Test, &seed.entry, &seed.files, 257)));
            work.push(scope.spawn(|| agree(Op::Xray, &seed.entry, &seed.files, 129)));
        }
        work.into_iter().map(|w| w.join().expect("a worker finished")).collect::<Vec<_>>()
    });
    let mut total = [0; 4];
    for found in found {
        let found = found.unwrap_or_else(|why| panic!("{why}"));
        total.iter_mut().zip(found).for_each(|(total, n)| *total += n);
    }
    let [together, faults, unfit, plans] = total;
    assert!(plans > 50, "{total:?}");
    assert!(together > 100_000 && faults * 50 < together, "{total:?}");
    assert_eq!(unfit, 0, "a program of the corpus has no wide form");
}

#[test]
fn generated_programs_agree_in_lanes() {
    let found = par_map(cases(120), |seed| {
        let program = r#gen::program(seed);
        let checks: Vec<String> = program.queries.iter().map(|_| "0".into()).collect();
        let mut total = [0; 4];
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
        // Numeric code that is worth compiling, with branches, records and functions.
        "fold([1, 2, 1, 2, 1, 2, 1, 2], noise(1), |a, x| if a > 1 { a * noise(2) - x } else { if a < 0 - 1 { a / 2 + noise(3) } else { x - a * a } })",
        "match fold([1, 2, 3, 4, 5, 6, 7, 8], (noise(1), die(1), 0), |s, x| match s { (a, n, k) => (max(a * 2 - n, noise(2)), n * x - die(2), if a > n { k + 1 } else { k }) }) { (a, n, k) => a + n + k }",
        "fold([1, 2, 3, 4, 5, 6, 7, 8], die(1), |n, x| if n > 3 { n - 2 } else { n * x * (0 - 1) })",
        "fold([1, 2, 3, 4, 5, 6, 7, 8], noise(1), |a, x| exp(0 - a * a / x) + ln(1 + abs(a)) * sqrt(x) - floor(a) * round(a / 2))",
        "fold(scan([1, 2, 3, 4, 5, 6, 7, 8], noise(1), |a, x| min(a * a, 2) - x / 2), 0, |n, a| if a > 0 { n + a * a } else { n - 1 })",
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

/// Joint draws, resampled blocks and a table by candidate, whose worlds part.
const JOINT: &str = r#"
unit USD;
enum Plan { Hold, Half, Full }
enum Mood { Calm, Wild }
let link = guess(0.6, "they move together");
let rate = fact(0.3, "made up");
let one = fact(1, "a unit");
let moods = guess(simplex([rate, 1 - rate]), "either");
let past = fact([(3, -1), (-2, 4), (5, 0), (1, 2), (-4, -3), (2, 6), (0, -5)], "made up");
policy Bet(view: Bool) -> Plan { Hold }
fn pair(k: Int) -> Real {
    let (a, b, up) = sample(("pair", k),
        GaussianCopula((Normal(0, one), Gamma(one, one), Bernoulli(rate)),
            [[1, link, 0], [link, 1, -link], [0, -link, 1]]), latent);
    if up { a * b } else { a - b }
}
fn level() -> Real {
    let (a, b) = believe("level", GaussianCopula((Normal(0, one), Uniform01()), [[1, link], [link, 1]]));
    a + b
}
fn blocks(size: Int) -> Real {
    let rows = bootstrap_blocks("rows", past, size, fact(8, "steps"), latent);
    fold(rows, 0, |all, row| match row { (x, y) => all / 2 + x * y })
}
fn gain() -> Real {
    let seen = sample("seen", Bernoulli(rate), now);
    let size = if scenario(Mood) == Wild { 1 } else { fact(3, "steps") };
    match decide @ now Bet(seen) {
        Hold => 0,
        Half => (pair(1) + level()) / 2,
        Full => pair(2) + blocks(size) + level(),
    }
}
report joint = pair(0) + level();
report resampled = blocks(fact(3, "steps"));
report short = blocks(2);
report table = by_scenario(Mood, by_policy(Bet, gain()));
report tail = compare_actions(CVaR(rate), Bet, assume_prior(Mood, moods, gain()));
report regret = compare_actions(MinimaxRegret, Bet, gain());
"#;

#[test]
fn joint_draws_blocks_and_candidates_agree_in_lanes() {
    let source = JOINT;
    response(source, 1);
    let found = std::thread::scope(|scope| {
        let widths = [1, 63, 64, 65, 129, 1_100];
        let work = widths.map(|worlds| {
            scope.spawn(move || {
                agree(Op::Run, ENTRY, &files(source), worlds).unwrap_or_else(|why| panic!("{why}"))
            })
        });
        work.map(|w| w.join().expect("a worker finished"))
    });
    let [together, faults, unfit, _] = found[found.len() - 1];
    // A sweep of `link` leaves the matrices that a copula can have.
    assert!(faults > 0 && faults * 50 < together, "{found:?}");
    assert_eq!(unfit, 0, "joint draws have a wide form");
}
