//! O3: the same request gives the same bytes, run again and through WebAssembly.

use omen_infer::{Schedule, with_schedule};
use omen_testgen::ast::Roots;
use omen_testgen::corpus::root;
use omen_testgen::oracle::{ENTRY, files, options};
use omen_testgen::{cases, r#gen};
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

/// Enough for the engine to split the work across threads.
const WORLDS: u64 = 1_000;

#[derive(Clone, Copy)]
enum Op {
    Run,
    Test,
}

impl Op {
    fn name(self) -> &'static str {
        match self {
            Op::Run => "run",
            Op::Test => "test",
        }
    }
}

fn native(op: Op, source: &str) -> String {
    let respond = match op {
        Op::Run => omen_infer::respond_run,
        Op::Test => omen_infer::respond_test,
    };
    respond(ENTRY, &files(source), &options(WORLDS), &[]).to_json()
}

/// The answer with the worlds split a chosen way.
fn scheduled(op: Op, source: &str, workers: usize, reversed: bool) -> String {
    with_schedule(Schedule { workers, reversed }, || native(op, source))
}

/// Generated programs in both forms: reports to run and checks to test.
fn requests(n: u64) -> Vec<(u64, Op, String)> {
    (0..n)
        .flat_map(|seed| {
            let program = r#gen::program(seed);
            let checks: Vec<String> = program.queries.iter().map(|_| "0".into()).collect();
            [
                (seed, Op::Run, program.print(Roots::Reports)),
                (seed, Op::Test, program.print(Roots::Checks(&checks))),
            ]
        })
        .collect()
}

#[test]
fn every_schedule_gives_equal_bytes() {
    for (seed, op, source) in requests(cases(30)) {
        let expected = scheduled(op, &source, 1, false);
        for (workers, reversed) in [(1, true), (2, false), (7, false), (7, true)] {
            assert_eq!(
                scheduled(op, &source, workers, reversed),
                expected,
                "seed {seed}, {workers} workers, reversed {reversed}\n{source}"
            );
        }
        assert_eq!(native(op, &source), expected, "seed {seed}, default schedule\n{source}");
    }
}

const DRIVER: &str = r#"
const fs = require('fs');
(async () => {
  const { instance } = await WebAssembly.instantiate(fs.readFileSync(process.argv[process.argv.length - 1]), {});
  const { alloc, invoke, free, memory } = instance.exports;
  const responses = JSON.parse(fs.readFileSync(0, 'utf8')).map((request) => {
    const bytes = Buffer.from(request, 'utf8');
    const ptr = alloc(bytes.length) >>> 0;
    new Uint8Array(memory.buffer, ptr, bytes.length).set(bytes);
    const packed = BigInt.asUintN(64, invoke(ptr, bytes.length));
    const at = Number(packed >> 32n), n = Number(packed & 0xffffffffn);
    const text = Buffer.from(memory.buffer, at, n).toString('utf8');
    free(at, n);
    free(ptr, bytes.length);
    return text;
  });
  process.stdout.write(JSON.stringify(responses));
})();
"#;

#[test]
fn webassembly_matches_native() {
    if !Command::new("node").arg("--version").output().is_ok_and(|o| o.status.success()) {
        assert!(std::env::var_os("CI").is_none(), "CI needs `node` for the wasm parity test");
        eprintln!("skipped: `node` is not installed");
        return;
    }
    // Shared with the command line's test, so it is built once.
    let target = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("wasm");
    let built = Command::new(env!("CARGO"))
        .args(["build", "--release", "-p", "omen-wasm"])
        .args(["--target", "wasm32-unknown-unknown", "--target-dir"])
        .arg(&target)
        .current_dir(root())
        .status()
        .expect("cargo runs");
    assert!(built.success(), "building omen-wasm failed");

    let cases = requests(cases(12));
    let bodies: Vec<String> = cases
        .iter()
        .map(|(_, op, source)| {
            json!({"abi": "omen/0", "op": op.name(), "entry": ENTRY, "files": files(source),
                "options": {"asOf": "2030-01-01", "worlds": WORLDS}, "data": []})
            .to_string()
        })
        .collect();
    let mut node = Command::new("node")
        .args(["-e", DRIVER, "--"])
        .arg(target.join("wasm32-unknown-unknown/release/omen_wasm.wasm"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("node runs");
    let input = serde_json::to_vec(&bodies).expect("strings");
    node.stdin.take().expect("piped").write_all(&input).expect("node reads");
    let output = node.wait_with_output().expect("node finishes");
    assert!(output.status.success(), "node failed");
    let responses: Vec<Value> = serde_json::from_slice::<Vec<String>>(&output.stdout)
        .expect("responses")
        .iter()
        .map(|r| Value::String(r.clone()))
        .collect();
    for ((seed, op, source), wasm) in cases.iter().zip(responses) {
        assert_eq!(wasm, native(*op, source), "seed {seed}, {}\n{source}", op.name());
    }
}

/// Include real nested sweeps, sensors, posterior fits and weighted graphs.
/// An odd population leaves a short final chunk under both schedules.
#[test]
fn corpus_reports_match_one_worker() {
    let seeds = omen_testgen::corpus::seeds();
    assert_eq!(seeds.len(), 18);
    for seed in seeds {
        let report = |workers, reversed| {
            with_schedule(Schedule { workers, reversed }, || {
                omen_infer::respond_run(&seed.entry, &seed.files, &options(257), &[]).to_json()
            })
        };
        let reference = report(1, false);
        assert_eq!(report(4, false), reference, "{}", seed.entry);
        assert_eq!(report(7, true), reference, "{}", seed.entry);
    }
}
