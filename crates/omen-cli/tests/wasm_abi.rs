//! Builds the real `.wasm`, drives its raw exports from Node and compares each
//! response, byte for byte, with the native command line's JSON.

use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// Reads a JSON array of request strings on stdin and prints the responses. It
/// first checks that misuse of the exports is refused without a trap.
const DRIVER: &str = r#"
const fs = require('fs');
const assert = require('assert');
(async () => {
  const { instance } = await WebAssembly.instantiate(fs.readFileSync(process.argv[process.argv.length - 1]), {});
  const { alloc, invoke, free, memory } = instance.exports;
  const call = (ptr, len) => {
    const packed = BigInt.asUintN(64, invoke(ptr, len));
    const at = Number(packed >> 32n), n = Number(packed & 0xffffffffn);
    assert(at !== 0);
    // Views are taken after the call, which may have grown memory.
    const text = Buffer.from(memory.buffer, at, n).toString('utf8');
    free(at, n);
    free(at, n);
    return text;
  };
  assert.strictEqual(alloc(0), 0);
  assert.strictEqual(alloc((16 << 20) + 1), 0);
  free(0, 0);
  free(4096, 12);
  for (const [ptr, len] of [[0, 0], [4096, 12], [0xfffffff0, 0xffffffff]]) {
    assert.strictEqual(JSON.parse(call(ptr, len)).diagnostics[0].code, 'E-REQUEST');
  }
  const responses = JSON.parse(fs.readFileSync(0, 'utf8')).map((request) => {
    const bytes = Buffer.from(request, 'utf8');
    const ptr = alloc(bytes.length) >>> 0;
    assert(ptr !== 0);
    new Uint8Array(memory.buffer, ptr, bytes.length).set(bytes);
    const response = call(ptr, bytes.length);
    free(ptr, bytes.length);
    return response;
  });
  process.stdout.write(JSON.stringify(responses));
})();
"#;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Whether the comparison can run. In CI a missing `node` is a failure, because
/// a skipped test reads as a pass.
fn has_node() -> bool {
    let found = Command::new("node").arg("--version").output().is_ok_and(|o| o.status.success());
    let required = std::env::var_os("CI").is_some_and(|v| !v.is_empty());
    let run = node_or_skip(found, required);
    if !run {
        // Written past the test harness's capture, so that a skip is visible.
        let _ = writeln!(std::io::stderr(), "SKIPPED wasm parity: `node` is not installed");
    }
    run
}

fn node_or_skip(found: bool, required: bool) -> bool {
    assert!(found || !required, "`node` is required when `CI` is set, to check WASM parity");
    found
}

/// Builds once per test run, into a directory kept between runs.
fn wasm() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("wasm");
        let status = Command::new(env!("CARGO"))
            .args(["build", "--release", "-p", "omen-wasm"])
            .args(["--target", "wasm32-unknown-unknown", "--target-dir"])
            .arg(&target)
            .current_dir(root())
            .status()
            .unwrap();
        assert!(status.success(), "building omen-wasm for wasm32-unknown-unknown failed");
        target.join("wasm32-unknown-unknown/release/omen_wasm.wasm")
    })
}

fn drive(requests: &[String]) -> Vec<String> {
    let mut node = Command::new("node")
        .args(["-e", DRIVER, "--"])
        .arg(wasm())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let input = serde_json::to_vec(requests).unwrap();
    node.stdin.take().unwrap().write_all(&input).unwrap();
    let output = node.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

/// One request and the command line that must answer it alike.
struct Case {
    request: String,
    args: Vec<String>,
}

const ENTRY: &str = "tests/corpus/power_contract_composed.omn";

fn programs(dir: &str) -> Vec<String> {
    let entries = std::fs::read_dir(root().join(dir)).unwrap();
    let mut names: Vec<String> =
        entries.map(|e| format!("{dir}/{}", e.unwrap().file_name().to_str().unwrap())).collect();
    names.retain(|n| n.ends_with(".omn"));
    names.sort();
    names
}

fn case(op: &str, options: Value, data: Value, flags: &[&str]) -> Case {
    case_of(ENTRY, op, options, data, flags)
}

fn case_of(path: &str, op: &str, options: Value, data: Value, flags: &[&str]) -> Case {
    let (dir, entry) = path.rsplit_once('/').unwrap();
    let read = |name: &str| std::fs::read_to_string(root().join(dir).join(name)).unwrap();
    let mut files = serde_json::Map::from_iter([(entry.to_string(), json!(read(entry)))]);
    if read(entry).contains("import ") {
        files
            .insert("offshore_commissioning.omn".into(), json!(read("offshore_commissioning.omn")));
    }
    let request = json!({"abi": "omen/0", "op": op, "entry": entry, "files": files,
        "options": options, "data": data});
    let args = [&[op, path], flags].concat().into_iter().map(String::from).collect();
    Case { request: request.to_string(), args }
}

fn guide(topic: Option<&str>) -> Case {
    let options = topic.map_or_else(|| json!({}), |t| json!({"topic": t}));
    let request = json!({"abi": "omen/0", "op": "guide", "entry": null, "files": {},
        "options": options, "data": []});
    let args = ["guide"].into_iter().chain(topic).map(String::from).collect();
    Case { request: request.to_string(), args }
}

fn compare(cases: &[Case]) {
    if !has_node() {
        return;
    }
    let requests: Vec<String> = cases.iter().map(|c| c.request.clone()).collect();
    for (case, response) in cases.iter().zip(drive(&requests)) {
        let output = Command::new(env!("CARGO_BIN_EXE_omen"))
            .args(&case.args)
            .args(["--format", "json"])
            .current_dir(root())
            .output()
            .unwrap();
        let native = String::from_utf8(output.stdout).unwrap();
        assert_eq!(response, native.trim_end_matches('\n'), "{:?}", case.args);
    }
}

#[test]
fn static_operations_match_the_command_line() {
    compare(&[
        case("check", json!({}), json!([]), &[]),
        case("fmt", json!({}), json!([]), &[]),
        case("fmt", json!({"check": true}), json!([]), &["--check"]),
        case("xray", json!({}), json!([]), &[]),
        case("xray", json!({"root": "choice"}), json!([]), &["--root", "choice"]),
        case("run", json!({}), json!([]), &[]),
        guide(None),
        guide(Some("host")),
        guide(Some("E-KEY")),
    ]);
}

#[test]
fn simulations_match_the_command_line() {
    let day = "2030-01-01";
    let flags = ["--as-of", day, "--seed", "7", "--worlds", "500"];
    let options = json!({"asOf": day, "seed": "7", "worlds": 500});
    let entry = json!({"hook": "offshore_commissioning.Outages", "schema": "List<Bool>",
        "standing": "Fact", "source_uri": "urn:fixture:harbor",
        "synced_at": "2029-12-31T00:00:00Z", "max_age_days": 7, "n": null,
        "value": [false, true, false, false, true, false]});
    let data = Path::new(env!("CARGO_TARGET_TMPDIR")).join("wasm-abi-data.json");
    std::fs::write(&data, json!([entry]).to_string()).unwrap();
    let with_data = [&flags[..], &["--data", data.to_str().unwrap()]].concat();
    let mut cases = vec![case("run", options.clone(), json!([entry]), &with_data)];
    for op in ["run", "xray"] {
        let mut quick = options.clone();
        quick["noSweeps"] = json!(true);
        cases.push(case(op, quick, json!([]), &[&flags[..], &["--no-sweeps"]].concat()));
    }
    let mut spare = entry.clone();
    spare["hook"] = json!("elsewhere.Log");
    let both = Path::new(env!("CARGO_TARGET_TMPDIR")).join("wasm-abi-spare.json");
    std::fs::write(&both, json!([entry, spare]).to_string()).unwrap();
    let extra = ["--data", both.to_str().unwrap(), "--allow-unused-data"];
    let mut allowing = options.clone();
    allowing["allowUnusedData"] = json!(true);
    cases.push(case("run", allowing, json!([entry, spare]), &[&flags[..], &extra].concat()));
    // The same table text reaches both, so both type it and name it alike.
    let tables = [
        ("csv", "down\r\nfalse\r\nTRUE\r\nfalse\r\n"),
        ("tsv", "down\nfalse\ntrue\n"),
        ("csv", "down\nfalse\nn/a\n"),
    ];
    for (index, (format, text)) in tables.into_iter().enumerate() {
        let file = format!("Outages.{format}");
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("wasm-abi-table-{index}"));
        std::fs::create_dir_all(&path).unwrap();
        let path = path.join(&file);
        std::fs::write(&path, text).unwrap();
        let item = json!({"hook": null, "format": format, "file": file, "text": text});
        let flags = [&flags[..], &["--data", path.to_str().unwrap()]].concat();
        cases.push(case("run", options.clone(), json!([item]), &flags));
    }
    for name in programs("tests/corpus") {
        for op in ["run", "test", "xray"] {
            // The forecasting model has two reports, so a graph must name one.
            let (mut options, mut flags) = (options.clone(), flags.to_vec());
            if op == "xray" && name.contains("kelly") {
                options["root"] = json!("sizing");
                flags.extend(["--root", "sizing"]);
            }
            cases.push(case_of(&name, op, options, json!([]), &flags));
        }
    }
    let joint = "crates/omen-testgen/tests/models/joint.omn";
    cases.push(case_of(joint, "run", options.clone(), json!([]), &flags));
    for name in programs("tests/decision-theory") {
        for op in ["check", "test"] {
            cases.push(case_of(&name, op, json!({}), json!([]), &[]));
        }
        cases.push(case_of(&name, "run", options.clone(), json!([]), &flags));
    }
    compare(&cases);
}

#[test]
fn a_missing_node_skips_only_outside_ci() {
    assert!(node_or_skip(true, true));
    assert!(!node_or_skip(false, false));
    assert!(std::panic::catch_unwind(|| node_or_skip(false, true)).is_err());
}
