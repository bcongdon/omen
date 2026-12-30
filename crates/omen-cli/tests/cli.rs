//! End-to-end tests of the binary, and parity with the WASM adapter.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn omen(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_omen")).args(args).current_dir(root()).output().unwrap()
}

/// Runs with `--format json` and validates the envelope and every diagnostic.
fn json(args: &[&str]) -> Value {
    let output = omen(&[args, &["--format", "json"]].concat());
    assert!(output.stderr.is_empty(), "{}", String::from_utf8_lossy(&output.stderr));
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["exit"], json!(output.status.code().unwrap()));
    validate(&response);
    response
}

fn validate(response: &Value) {
    let mut keys: Vec<&str> = response.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(keys, ["abi", "diagnostics", "exit", "graph", "op", "report", "text"]);
    assert_eq!(response["abi"], "omen/0");
    let schema: Value = serde_json::from_str(omen_diag::DIAGNOSTIC_SCHEMA).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    for diagnostic in response["diagnostics"].as_array().unwrap() {
        if let Err(error) = validator.validate(diagnostic) {
            panic!("{error}\n{diagnostic:#}");
        }
        // Stricter than the structural schema: only registered codes and phases.
        let code = omen_diag::Code::parse(diagnostic["code"].as_str().unwrap()).unwrap();
        assert_eq!(diagnostic["severity"], code.severity().as_str());
        assert!(code.phases().iter().any(|p| diagnostic["phase"] == p.as_str()));
        assert!(omen_diag::guide::card(diagnostic["guide"].as_str().unwrap()).is_some());
    }
}

struct Project(PathBuf);

impl Project {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        for (path, text) in files {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        Project(dir)
    }

    fn path(&self, file: &str) -> String {
        self.0.join(file).to_str().unwrap().to_string()
    }
}

#[test]
fn every_program_checks_cleanly() {
    for dir in ["tests/decision-theory", "tests/corpus", "examples"] {
        for entry in std::fs::read_dir(root().join(dir)).unwrap() {
            let name = format!("{dir}/{}", entry.unwrap().file_name().to_str().unwrap());
            let response = json(&["check", &name]);
            assert_eq!(response["exit"], 0, "{name}");
            assert!(omen(&["fmt", &name, "--check"]).status.success(), "{name}");
            let warned: Vec<&str> = response["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .map(|d| d["code"].as_str().unwrap())
                .collect();
            // Programs that publish hidden state or price an oracle say so.
            let expected: &[&str] = match name.rsplit('/').next().unwrap() {
                "power_contract_composed.omn"
                | "offshore_commissioning.omn"
                | "port_buffer.omn"
                | "used_van.omn" => &["W-DECLASSIFY"],
                n if n.starts_with("05_") => {
                    &["W-ORACLE", "W-DECLASSIFY", "W-ORACLE", "W-ORACLE", "W-ORACLE"]
                }
                n if n.starts_with("08_") => &["W-DECLASSIFY", "W-DECLASSIFY"],
                _ => &[],
            };
            assert_eq!(warned, expected, "{name}");
        }
    }
}

/// The README shows the example as it is and what the command really prints.
#[test]
fn the_readme_is_true() {
    let readme = std::fs::read_to_string(root().join("README.md")).unwrap();
    let entry = "examples/used_van.omn";
    let source = std::fs::read_to_string(root().join(entry)).unwrap();
    assert!(readme.contains(&format!("```omn\n{source}```")), "the example differs");
    assert!(omen(&["fmt", entry, "--check"]).status.success());

    // The other program declares units, and its comments say what it prints.
    let units = readme.split("```omn\n").nth(2).unwrap().split("```").next().unwrap();
    let project = Project::new("readme-units", &[("units.omn", units)]);
    assert!(omen(&["fmt", &project.path("units.omn"), "--check"]).status.success());
    let real = omen(&["run", &project.path("units.omn"), "--as-of", "2030-01-01"]).stdout;
    let real = String::from_utf8(real).unwrap();
    for line in ["bill: mean 21 USD", "total: mean 1.5 MWh", "metered: mean 1,000 kWh"] {
        assert!(real.contains(line), "{real}");
    }
    let mixed = format!("{units}report bad = plan + used;\n");
    let project = Project::new("readme-mixed", &[("units.omn", &mixed)]);
    assert_eq!(json(&["check", &project.path("units.omn")])["diagnostics"][0]["code"], "E-UNIT");

    let blocks = readme.split("```text\n").skip(1);
    let shown: Vec<&str> = blocks.map(|b| b.split("\n```").next().unwrap()).collect();
    let [ran, late, hole] = shown.as_slice() else { panic!("three outputs: {shown:#?}") };
    let (command, output) = ran.split_once('\n').unwrap();
    assert_eq!(command, format!("$ omen run {entry} --as-of 2030-06-01"));
    let real = omen(&["run", entry, "--as-of", "2030-06-01"]).stdout;
    let real = String::from_utf8(real).unwrap();
    assert!(real.starts_with(output), "{real}");
    for (name, view, output) in [("late", "faulty()", late), ("hole", "?", hole)] {
        let changed = source.replace("Choose(warned())", &format!("Choose({view})"));
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("readme-{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("used_van.omn");
        std::fs::write(&path, changed).unwrap();
        let real = omen(&["check", path.to_str().unwrap()]).stderr;
        let real = String::from_utf8(real).unwrap();
        assert!(real.trim_end().ends_with(output), "{real}");
    }
}

fn programs(dir: &str) -> Vec<String> {
    let entries = std::fs::read_dir(root().join(dir)).unwrap();
    let name =
        |e: std::io::Result<std::fs::DirEntry>| e.unwrap().file_name().into_string().unwrap();
    let mut names: Vec<String> = entries.map(|e| format!("{dir}/{}", name(e))).collect();
    names.sort();
    names
}

fn report_schema() -> Value {
    serde_json::from_str(omen_diag::RUN_REPORT_SCHEMA).unwrap()
}

#[test]
fn every_program_passes_its_own_tests() {
    let schema = jsonschema::validator_for(&report_schema()).unwrap();
    let dirs = ["tests/decision-theory", "tests/corpus", "examples"];
    let names: Vec<String> = dirs.iter().flat_map(|dir| programs(dir)).collect();
    assert_eq!(names.len(), 17);
    for name in names {
        let response = json(&["test", &name]);
        assert_eq!(response["exit"], 0, "{name}");
        schema.validate(&response["report"]).unwrap();
        let checks = response["report"]["checks"].as_array().unwrap();
        // Rows per root: one, or one per stratum. No root goes missing.
        let source = std::fs::read_to_string(root().join(&name)).unwrap();
        let declared =
            source.lines().filter(|l| l.starts_with("check ") || l.starts_with("reject "));
        let roots: std::collections::BTreeSet<_> =
            checks.iter().map(|c| c["root"].as_str().unwrap()).collect();
        assert_eq!(roots.len(), declared.count(), "{name}");
        assert!(checks.iter().all(|c| c["status"] == "pass"), "{name}: {checks:#?}");
        let human = omen(&["test", &name]);
        let text = String::from_utf8(human.stdout).unwrap();
        assert!(text.contains(&format!("{} passed, 0 failed", checks.len())), "{text}");
    }
}

#[test]
fn corpus_models_run_and_draw() {
    let report = jsonschema::validator_for(&report_schema()).unwrap();
    let graph = jsonschema::validator_for(&xray_schema()).unwrap();
    for name in [programs("tests/corpus"), programs("examples")].concat() {
        let flags = ["--as-of", "2030-01-01", "--worlds", "1000"];
        let ran = json(&[&["run", &name][..], &flags].concat());
        assert_eq!(ran["exit"], 0, "{name}");
        report.validate(&ran["report"]).unwrap();
        assert!(!ran["report"]["outcomes"].as_array().unwrap().is_empty());
        if !ran["graph"].is_null() {
            graph.validate(&ran["graph"]).unwrap();
        }
        let first = ran["report"]["outcomes"][0]["root"].as_str().unwrap();
        let drawn = json(&[&["xray", &name, "--root", first][..], &flags].concat());
        assert_eq!(drawn["exit"], 0, "{name}");
        graph.validate(&drawn["graph"]).unwrap();
        assert_eq!(
            (&drawn["graph"]["worlds"], &drawn["graph"]["seed"]),
            (&json!(1000), &json!("0"))
        );
        let nodes = drawn["graph"]["nodes"].as_array().unwrap();
        assert!(nodes.iter().any(|n| !n["summary"].is_null()), "{name}");
        let edges = drawn["graph"]["edges"].as_array().unwrap();
        // Every path of the others runs through arithmetic or a table, which
        // has no site to record.
        let weighted = edges.iter().any(|e| !e["variance"].is_null());
        let expected = ["power_contract", "offshore", "used_van"].iter().any(|n| name.contains(n));
        assert_eq!(weighted, expected, "{name}");
        // Human `run` names roots without their kind.
        for (op, wanted) in [("run", first.trim_start_matches("report:")), ("xray", first)] {
            let output = omen(&[&[op, &name][..], &flags].concat());
            assert!(output.status.success());
            assert!(String::from_utf8(output.stdout).unwrap().contains(wanted));
        }
    }
}

/// What each example is there to show.
#[test]
fn examples_reach_their_conclusions() {
    let shown = |name: &str| {
        let output = omen(&["run", &format!("examples/{name}.omn"), "--as-of", "2030-01-01"]);
        String::from_utf8(output.stdout).unwrap()
    };
    for (name, lines) in [
        ("saas_runway", &["Best: HireEarly, its largest regret is", "Best: Bootstrap, beats"][..]),
        ("portfolio_glidepath", &["Best: Growth, beats", "Best: Cautious, beats"]),
        ("forecast_sizing", &["Best: 0.25, beats 0.5", "Worth learning first:"]),
        ("port_buffer", &["Best: Clear: Wait, Busy: Buffer, Jammed: Air", "Worth learning first:"]),
    ] {
        let text = shown(name);
        assert!(lines.iter().all(|line| text.contains(line)), "{name}: {text}");
    }
}

fn xray_schema() -> Value {
    serde_json::from_str(omen_diag::XRAY_SCHEMA).unwrap()
}

#[test]
fn xray_draws_the_composed_model() {
    let path = "tests/corpus/power_contract_composed.omn";
    let response = json(&["xray", path]);
    assert_eq!((&response["exit"], &response["text"]), (&json!(0), &Value::Null));
    let graph = &response["graph"];
    jsonschema::validator_for(&xray_schema()).unwrap().validate(graph).unwrap();
    assert_eq!(graph["roots"], json!(["report:power_contract_composed.choice"]));
    assert_eq!(
        (&graph["worlds"], &graph["seed"], &graph["asOf"]),
        (&json!(0), &Value::Null, &Value::Null)
    );
    let nodes = graph["nodes"].as_array().unwrap();
    let edges = graph["edges"].as_array().unwrap();
    let id = |kind: &str, symbol: &str| {
        let found: Vec<&Value> =
            nodes.iter().filter(|n| n["kind"] == kind && n["symbol"] == symbol).collect();
        assert_eq!(found.len(), 1, "{kind} {symbol}");
        found[0]["id"].as_str().unwrap()
    };
    let edge = |from: &str, to: &str, kind: &str| {
        let found = edges.iter().any(|e| e["from"] == from && e["to"] == to && e["kind"] == kind);
        assert!(found, "no {kind} edge {from} -> {to}");
    };
    // Hidden outage -> bulletin -> state -> view -> act -> comparison.
    let bulletin = id("measure", "offshore_commissioning.harbor_bulletin");
    edge(id("sample", "ops"), bulletin, "value");
    edge(id("sample", "harbor_bulletin noise"), bulletin, "noise");
    edge(bulletin, id("operation", "blocked"), "value");
    let act = id("decision", "power_contract_composed.Hedge");
    let policy = id("policy", "power_contract_composed.Hedge");
    edge(policy, act, "intervention");
    let compare = id("reducer", "under(CDT, MinimaxRegret, Hedge)");
    edge(policy, compare, "intervention");
    let folds: Vec<&Value> = nodes.iter().filter(|n| n["kind"] == "fold").collect();
    assert_eq!(folds.len(), 2, "one per horizon");
    assert!(folds.iter().any(|f| {
        edges.iter().any(|e| e["from"] == f["id"] && e["to"] == act && e["kind"] == "information")
    }));
    // The regret table still knows what it rests on.
    let reducer = nodes.iter().find(|n| n["id"] == compare).unwrap();
    let cited = reducer["provenance"].as_array().unwrap();
    for source in [
        "power_contract_composed.online_rate",
        "power_contract_composed.grid_fee#value",
        "offshore_commissioning.Outages",
    ] {
        assert!(cited.contains(&json!(source)), "{source}");
    }
    // Names select reports, and human output is a listing.
    assert_eq!(json(&["xray", path, "--root", "choice"]), response);
    assert_eq!(json(&["xray", path, "--root=report:power_contract_composed.choice"]), response);
    assert_eq!(json(&["xray", path, "--root", "nothing"])["exit"], 2);
    let listing = String::from_utf8(omen(&["xray", path]).stdout).unwrap();
    assert!(listing.contains("decision power_contract_composed.Hedge @ 2030-03-01"), "{listing}");
}

#[test]
fn linkage_never_runs_backward() {
    let project = Project::new(
        "linkage",
        &[(
            "m.omn",
            "enum Box { One, Two }
policy Pick(view: Unit) -> Box { One }
fn play() -> Rat {
    let full = shadow(Pick, ()) == One;
    let taken = decide @ now Pick(());
    (if full { 2 } else { 0 }) + (if taken == Two { 1 } else { 0 })
}
report r = under(FDT, EU, Pick, play());
",
        )],
    );
    let graph = json(&["xray", &project.path("m.omn")])["graph"].clone();
    let kind = |id: &Value| {
        let node = graph["nodes"].as_array().unwrap().iter().find(|n| n["id"] == *id).unwrap();
        node["kind"].as_str().unwrap().to_string()
    };
    let mut seen = Vec::new();
    for edge in graph["edges"].as_array().unwrap() {
        if ["linkage", "intervention"].contains(&edge["kind"].as_str().unwrap()) {
            seen.push(format!(
                "{} {} {}",
                kind(&edge["from"]),
                edge["kind"].as_str().unwrap(),
                kind(&edge["to"])
            ));
        }
        assert_ne!((kind(&edge["from"]), kind(&edge["to"])), ("decision".into(), "shadow".into()));
    }
    seen.sort();
    assert_eq!(
        seen,
        ["policy intervention decision", "policy intervention reducer", "policy linkage shadow",]
    );
}

#[test]
fn a_marker_sets_the_project_root() {
    let sea = "data Log: List<Bool>;
provide Log = [true];
pub stochastic fn swell(day: Date) -> Bool { sample(day, Bernoulli(1), day) }
pub fn logged() -> List<Bool> { Log }
";
    let entry = "import \"../lib/sea.omn\" as sea;
report r = sea.swell(now) && fold(sea.logged(), true, |all, x| all && x);
";
    let files = [("runs/a.omn", entry), ("other/b.omn", entry), ("lib/sea.omn", sea)];
    // Without a marker each entry's directory is the root, so the import escapes.
    let bare = Project::new("bare", &files);
    for file in ["runs/a.omn", "other/b.omn"] {
        let response = json(&["check", &bare.path(file)]);
        assert_eq!(response["exit"], 1);
        assert_eq!(response["diagnostics"][0]["code"], "E-NAME");
    }
    let marked = Project::new("marked", &[&files[..], &[("omen.toml", "")]].concat());
    let mut hooks = Vec::new();
    for file in ["runs/a.omn", "other/b.omn"] {
        let response = json(&["xray", &marked.path(file)]);
        assert_eq!(response["exit"], 0, "{response:#}");
        let nodes = response["graph"]["nodes"].as_array().unwrap().clone();
        // Shared draws and data keep one identity from either entry.
        let shared: Vec<Value> = nodes
            .into_iter()
            .filter(|n| n["kind"] == "data" || n["kind"] == "sample")
            .map(|n| json!([n["id"], n["symbol"], n["site"]]))
            .collect();
        assert_eq!(shared.len(), 2);
        hooks.push(shared);
        // The virtual map gives the same answer as the files.
        let map = json!({"runs/a.omn": entry, "other/b.omn": entry, "lib/sea.omn": sea});
        let virtual_ = wasm(
            json!({"abi": "omen/0", "op": "xray", "entry": file, "files": map, "options": {}, "data": []}),
        );
        assert_eq!(virtual_, response);
    }
    assert_eq!(hooks[0], hooks[1]);
    assert!(hooks[0].iter().any(|n| n[1] == "lib.sea.Log"));
    // The working directory never matters.
    let inside = Command::new(env!("CARGO_BIN_EXE_omen"))
        .args(["check", "a.omn"])
        .current_dir(marked.0.join("runs"))
        .output()
        .unwrap();
    assert_eq!(inside.status.code(), Some(0));
}

#[cfg(unix)]
#[test]
fn one_file_has_one_name() {
    let project = Project::new(
        "links",
        &[
            ("in/m.omn", "import \"alias.omn\" as a;\nreport r = a.x;\n"),
            ("in/n.omn", "import \"escape.omn\" as a;\nreport r = a.x;\n"),
            ("in/real.omn", "pub let x = 1;\n"),
            ("out.omn", "pub let x = 1;\n"),
        ],
    );
    let link = |to: &str, at: &str| {
        let at = project.0.join(at);
        let _ = std::fs::remove_file(&at);
        std::os::unix::fs::symlink(project.0.join(to), at).unwrap();
    };
    link("in/real.omn", "in/alias.omn");
    link("out.omn", "in/escape.omn");
    link("in/real.omn", "entry.omn");
    let alias = json(&["check", &project.path("in/m.omn")]);
    assert_eq!(
        (&alias["exit"], &alias["diagnostics"][0]["context"]["name"]),
        (&json!(2), &json!("real.omn"))
    );
    let escape = json(&["check", &project.path("in/n.omn")]);
    assert_eq!(escape["exit"], 2);
    assert!(escape["diagnostics"][0]["message"].as_str().unwrap().contains("outside the project"));
    // An entry reached through a link is the file it points to.
    let text = json(&["check", &project.path("entry.omn")])["text"].clone();
    assert!(text.as_str().unwrap().starts_with("real.omn:"));
}

#[test]
fn syntax_error_json_is_exact() {
    let project = Project::new("syntax", &[("trade.omn", "// é\nlet x = 1 < 2 < 3;\n")]);
    let response = json(&["check", &project.path("trade.omn")]);
    assert_eq!(
        response,
        json!({
            "abi": "omen/0", "op": "check", "exit": 1, "report": null, "graph": null, "text": null,
            "diagnostics": [{
                "code": "E-SYNTAX", "severity": "error", "phase": "syntax",
                "message": "Comparisons do not chain.",
                "primary": {"file": "trade.omn", "start": 20, "end": 21, "line": 2, "column": 15, "label": "second comparison"},
                "related": [
                    {"file": "trade.omn", "start": 16, "end": 17, "line": 2, "column": 11, "label": "first comparison"},
                    {"file": "trade.omn", "start": 6, "end": 11, "line": 2, "column": 1, "label": "while reading `let x`"}
                ],
                "context": {"found": "<", "item": "let x"},
                "fixes": [{"title": "Join two comparisons with `&&`, or group one side with parentheses.", "safe": false, "edits": []}],
                "guide": "E-SYNTAX", "replay": null
            }]
        })
    );
}

#[test]
fn name_error_json_is_exact() {
    let project = Project::new(
        "name",
        &[
            ("main.omn", "import \"lib/a.omn\" as a;\nlet x = a.secret;\n"),
            ("lib/a.omn", "let secret = 1;\n"),
        ],
    );
    let response = json(&["check", &project.path("main.omn")]);
    assert_eq!(response["exit"], 1);
    assert_eq!(
        response["diagnostics"],
        json!([{
            "code": "E-NAME", "severity": "error", "phase": "hir",
            "message": "`a.secret` is private to `lib/a.omn`.",
            "primary": {"file": "main.omn", "start": 35, "end": 41, "line": 2, "column": 11, "label": "not public"},
            "related": [{"file": "lib/a.omn", "start": 4, "end": 10, "line": 1, "column": 5, "label": "declared without `pub`"}],
            "context": {"name": "a.secret", "declaration": "lib.a.secret"},
            "fixes": [{
                "title": "If other modules should depend on it, add `pub` in `lib/a.omn`.", "safe": false,
                "edits": [{"file": "lib/a.omn", "start": 0, "end": 0, "text": "pub "}]
            }],
            "guide": "E-NAME", "replay": null
        }])
    );
}

#[test]
fn human_output_matches_the_specified_layout() {
    let project = Project::new("human", &[("m.omn", "report r = probabilty(true);\n")]);
    let output = omen(&["check", &project.path("m.omn")]);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "error[E-NAME] m.omn:1:12\n\
         1 | report r = probabilty(true);\n  \
           |            ^^^^^^^^^^ not found\n\
         Nothing named `probabilty` is in scope.\n\
         Help: Did you mean `probability`?\n\
         Guide: omen guide E-NAME\n"
    );
}

/// Every golden failure in both front-end crates also satisfies the schema.
#[test]
fn all_golden_failures_satisfy_the_schema() {
    let mut count = 0;
    for path in [
        "crates/omen-syntax/tests/fixtures/errors.txt",
        "crates/omen-hir/tests/fixtures/errors.txt",
    ] {
        let text = std::fs::read_to_string(root().join(path)).unwrap();
        for case in text.split("=== ").skip(1) {
            let input = case.split_once('\n').unwrap().1.split("---\n").next().unwrap();
            let mut files = serde_json::Map::new();
            let mut name = "m.omn".to_string();
            let mut body = String::new();
            for line in input.split_inclusive('\n') {
                if let Some(next) = line.strip_prefix("// file: ") {
                    files.insert(
                        std::mem::replace(&mut name, next.trim().into()),
                        std::mem::take(&mut body).into(),
                    );
                } else {
                    body.push_str(line);
                }
            }
            files.insert(name, body.into());
            let response = wasm(
                json!({"abi": "omen/0", "op": "check", "entry": "m.omn", "files": files, "options": {}, "data": []}),
            );
            count += response["diagnostics"].as_array().unwrap().len();
        }
    }
    assert!(count > 80, "{count}");
}

#[test]
fn fmt_prints_and_checks() {
    let project = Project::new(
        "fmt",
        &[("a.omn", "let  x=1;// one\n"), ("b.omn", "let x = 1; // one\n"), ("c.omn", "let x = ;")],
    );
    let (a, b, c) = (project.path("a.omn"), project.path("b.omn"), project.path("c.omn"));
    let output = omen(&["fmt", &a]);
    assert_eq!(output.stdout, b"let x = 1; // one\n");
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "let  x=1;// one\n", "fmt never writes");
    assert_eq!(json(&["fmt", &a])["text"], "let x = 1; // one\n");
    let failed = json(&["fmt", &a, "--check"]);
    assert_eq!((&failed["exit"], &failed["diagnostics"]), (&json!(1), &json!([])));
    assert_eq!(json(&["fmt", "--check", &b])["exit"], 0);
    let broken = json(&["fmt", &c]);
    assert_eq!((&broken["exit"], &broken["text"]), (&json!(1), &Value::Null));
}

#[test]
fn guide_works_offline() {
    assert!(json(&["guide"])["text"].as_str().unwrap().contains("omen check"));
    for name in omen_diag::guide::names() {
        let response = json(&["guide", name]);
        assert_eq!(response["exit"], 0);
        assert_eq!(omen(&["guide", name]).stdout, response["text"].as_str().unwrap().as_bytes());
    }
    assert_eq!(json(&["guide", "e-key"])["exit"], 0);
    let missing = json(&["guide", "polices"]);
    assert_eq!(missing["exit"], 2);
    assert_eq!(missing["diagnostics"][0]["context"]["candidates"], "policies");
}

#[test]
fn bad_requests_exit_two() {
    let project = Project::new("bad", &[("ok.omn", "let x = 1;\n")]);
    std::fs::write(project.0.join("latin.omn"), b"let x = \"\xe9\";\n").unwrap();
    let ok = project.path("ok.omn");
    for args in [
        &["frobnicate"][..],
        &["check"],
        &["check", "no/such/file.omn"],
        &["check", "README.md"],
        &["check", &project.path("latin.omn")],
        &["check", &ok, "--worlds", "3"],
        &["run", &ok],
        &["run", &ok, "--as-of", "tomorrow"],
        &["run", &ok, "--as-of", "2030-01-01", "--data", "no/such/data.json"],
        &["test", &ok, "--worlds", "0"],
        &["xray", &ok],
        &["xray", &ok, "--worlds", "3"],
    ] {
        let response = json(args);
        assert_eq!(response["exit"], 2, "{args:?}");
        assert_eq!(response["diagnostics"][0]["code"], "E-REQUEST");
        assert_eq!(response["diagnostics"][0]["primary"], Value::Null);
    }
}

fn wasm(request: Value) -> Value {
    let response =
        serde_json::from_slice(&omen_wasm::handle(request.to_string().as_bytes())).unwrap();
    validate(&response);
    response
}

#[test]
fn both_adapters_answer_alike() {
    let read =
        |name: &str| std::fs::read_to_string(root().join("tests/corpus").join(name)).unwrap();
    let files = json!({
        "power_contract_composed.omn": read("power_contract_composed.omn"),
        "offshore_commissioning.omn": read("offshore_commissioning.omn"),
    });
    let entry = "power_contract_composed.omn";
    let path = format!("tests/corpus/{entry}");
    let ask = |op: &str, options: Value| {
        wasm(
            json!({"abi": "omen/0", "op": op, "entry": entry, "files": files, "options": options, "data": []}),
        )
    };
    assert_eq!(ask("check", json!({})), json(&["check", &path]));
    assert_eq!(ask("xray", json!({})), json(&["xray", &path]));
    assert_eq!(ask("xray", json!({"root": "choice"})), json(&["xray", &path, "--root", "choice"]));
    assert_eq!(ask("fmt", json!({})), json(&["fmt", &path]));
    assert_eq!(ask("fmt", json!({"check": true})), json(&["fmt", &path, "--check"]));
    let day = json!({"asOf": "2030-01-01"});
    assert_eq!(ask("run", day), json(&["run", &path, "--as-of", "2030-01-01"]));
    assert_eq!(ask("run", json!({})), json(&["run", &path]));
    assert_eq!(ask("xray", json!({"worlds": 3})), json(&["xray", &path, "--worlds", "3"]));
    let guide = json!({"abi": "omen/0", "op": "guide", "entry": null, "files": {}, "options": {"topic": "E-KEY"}, "data": []});
    assert_eq!(wasm(guide), json(&["guide", "E-KEY"]));
}

#[test]
fn adapter_rejects_malformed_requests() {
    let base = json!({"abi": "omen/0", "op": "check", "entry": "a.omn", "files": {"a.omn": ""}, "options": {}, "data": []});
    assert_eq!(wasm(base.clone())["exit"], 0);
    let changes = [
        ("abi", json!("omen/1")),
        ("op", json!("destroy")),
        ("extra", json!(1)),
        ("options", json!({"worldz": 1})),
        ("options", json!({"check": true})),
        ("options", json!({"seed": 3})),
        ("options", json!({"asOf": "2030-01-01"})),
        ("options", json!({"check": false})),
        ("data", json!([{}])),
        ("files", json!({"a.omn": "", "../b.omn": ""})),
        ("entry", json!("/a.omn")),
        ("entry", Value::Null),
    ];
    for (key, value) in changes {
        let mut request = base.clone();
        request[key] = value;
        assert_eq!(wasm(request.clone())["exit"], 2, "{request}");
    }
    let run = json!({"abi": "omen/0", "op": "run", "entry": "a.omn", "files": {"a.omn": ""},
        "options": {"asOf": "2030-01-01"}, "data": []});
    for options in [
        json!({}),
        json!({"asOf": "2030-02-30"}),
        json!({"asOf": "2030-01-01", "seed": "-1"}),
        json!({"asOf": "2030-01-01", "seed": 1}),
        json!({"asOf": "2030-01-01", "worlds": 0}),
        json!({"asOf": "2030-01-01", "worlds": 10_000_001}),
        json!({"asOf": "2030-01-01", "root": "r"}),
        json!({"asOf": "2030-01-01", "replay": "om0_x"}),
    ] {
        let mut request = run.clone();
        request["options"] = options;
        let response = wasm(request.clone());
        assert_eq!(response["diagnostics"][0]["code"], "E-REQUEST", "{request}");
    }
    let twice = base.to_string().replacen('{', "{\"abi\":\"omen/0\",", 1);
    let twice: Value = serde_json::from_slice(&omen_wasm::handle(twice.as_bytes())).unwrap();
    assert_eq!(twice["exit"], 2);
    let empty: Value = serde_json::from_slice(&omen_wasm::handle(b"")).unwrap();
    assert_eq!(empty["exit"], 2);
}

/// The Rust report types and the published schema agree on every key.
#[test]
fn report_types_match_the_schema() {
    let stratum = json!(["Growth=Down"]);
    let report = json!({
        "abi": "omen/0", "engine": "e", "modelDigest": "m", "dataDigest": null,
        "asOf": "2030-01-01", "seed": "0", "worlds": 1,
        "sources": [{"id": "s", "kind": "Fact", "detail": "d", "sourceUri": null,
            "syncedAt": null, "n": null, "stale": false}],
        "outcomes": [{"root": "r", "stratum": stratum, "policy": null, "unit": "1",
            "horizon": null, "completedMass": null, "pending": null, "mean": 1.0, "se": 0.0,
            "quantiles": [{"p": 0.5, "value": 1.0, "pending": false, "conditional": false}],
            "distribution": {"atoms": [{"value": 1.0, "mass": 0.5}], "cdf": vec![json!(1.0); 101]},
            "sources": []}],
        "rankings": [{"root": "r", "stratum": stratum, "theory": "CDT", "rule": "EU", "best": ["a"],
            "scores": [{"policy": "a", "score": 1.0, "dominated": false}]}],
        "deltas": [{"root": "r", "stratum": stratum, "a": "a", "b": "b", "mean": 0.0,
            "se": 0.0, "win": 0.0, "tie": 1.0, "pairs": 1, "method": "crn"}],
        "trajectories": [{"root": "r", "stratum": stratum, "policy": null, "unit": "USD",
            "steps": [
                {"at": "2030-02-01", "p05": 0.0, "p25": 0.5, "p50": 1.0, "p75": 1.5, "p95": 2.0,
                    "mean": 1.0, "pending": 0.0},
                {"at": 2, "p05": 0.0, "p25": 0.5, "p50": 1.0, "p75": 1.5, "p95": null,
                    "mean": null, "pending": 0.1}],
            "paths": [{"world": 0, "values": [1.0, null]}]}],
        "variance": [{"root": "r", "stratum": stratum, "policy": null, "group": "g",
            "sources": [], "estimate": null, "se": null, "method": "none"}],
        "leverage": [{"root": "r", "stratum": stratum, "source": "s", "rank": null,
            "action": "Unresolved", "evpi": null, "lower": null, "upper": null, "unit": "1",
            "flips": [{"a": "a", "b": "b", "lo": 0.0, "hi": 1.0, "unit": "1", "value": 0.5}],
            "reason": null,
            "sweep": {"status": "flips", "lo": 0.5, "hi": 2.0, "worlds": 1, "reason": null}}],
        "checks": [{"root": "r", "stratum": stratum, "policy": null, "mode": "exact",
            "status": "pass", "visits": 1, "eligible": 1, "hits": 1, "violations": 0,
            "replay": null}],
        "inference": [{"site": "s", "stratum": stratum, "method": "exact", "ess": null,
            "particles": 0, "logEvidence": null, "logNormalizer": -1.0, "survival": null,
            "resampled": false}]
    });
    let typed: omen_infer::report::RunReport = serde_json::from_value(report.clone()).unwrap();
    assert_eq!(serde_json::to_value(typed).unwrap(), report);
    let schema: Value = serde_json::from_str(omen_diag::RUN_REPORT_SCHEMA).unwrap();
    jsonschema::validator_for(&schema).unwrap().validate(&report).unwrap();
}

#[test]
fn bad_data_files_are_data_errors() {
    let project = Project::new(
        "data",
        &[
            ("ok.omn", "let x = 1;\n"),
            ("object.json", "{}"),
            ("broken.json", "["),
            ("twice.json", "[{\"n\": 1, \"n\": 2}]"),
        ],
    );
    for file in ["object.json", "broken.json", "twice.json"] {
        let data = project.path(file);
        let response =
            json(&["run", &project.path("ok.omn"), "--as-of", "2030-01-01", "--data", &data]);
        assert_eq!(response["exit"], 2, "{file}");
        assert_eq!(response["diagnostics"][0]["code"], "E-DATA", "{file}");
    }
}

const TABLES: &str = "struct Month { month: Int, bonds: Real }
data MonthlyReturns: List<Month>;
data Outages: List<Bool>;
report bonds = fold(MonthlyReturns, 0.0, |total, m| total + m.bonds);
report outages = fold(Outages, 0, |n, x| if x { n + 1 } else { n });
";

fn run_tables(project: &Project, flags: &[&str]) -> Value {
    let entry = project.path("m.omn");
    let head = ["run", &entry, "--as-of", "2030-01-01", "--worlds", "20"];
    json(&[&head[..], flags].concat())
}

#[test]
fn tables_give_what_json_gives() {
    let returns = json!({"hook": "m.MonthlyReturns", "schema": "List<m.Month>", "standing": "Fact",
        "source_uri": "urn:test:r", "synced_at": "2029-12-31T00:00:00Z", "max_age_days": null,
        "n": null, "value": [{"month": 1, "bonds": 0.01}, {"month": 2, "bonds": -0.02}]});
    let mut outages = returns.clone();
    outages["hook"] = json!("m.Outages");
    outages["schema"] = json!("List<Bool>");
    outages["value"] = json!([true, false, true]);
    let both = json!([returns, outages]).to_string();
    let project = Project::new(
        "tables",
        &[
            ("m.omn", TABLES),
            ("both.json", &both),
            ("outages.json", &json!([outages]).to_string()),
            ("monthly_returns.CSV", "\u{feff}bonds,month\r\n\"0.01\",1\r\n-0.02,2\r\n"),
            ("flags.tsv", "down\nTRUE\nfalse\ntrue"),
        ],
    );
    let data = |name: &str| project.path(name);
    let wire = run_tables(&project, &["--data", &data("both.json")]);
    assert_eq!(wire["exit"], 0, "{wire:#}");
    let named = format!("Outages={}", data("flags.tsv"));
    let csv = data("monthly_returns.CSV");
    let tables = run_tables(&project, &["--data", &csv, "--data", &named]);
    assert_eq!(tables["exit"], 0, "{tables:#}");
    assert_eq!(tables["report"]["outcomes"], wire["report"]["outcomes"]);
    // A table is an undated fact, cited by its name alone.
    let sources = tables["report"]["sources"].as_array().unwrap();
    let cited = sources.iter().find(|s| s["id"] == "m.Outages").unwrap();
    assert_eq!(cited["sourceUri"], "urn:omen:file:flags.tsv");
    assert_eq!((&cited["kind"], &cited["syncedAt"]), (&json!("Fact"), &Value::Null));
    let again = run_tables(&project, &["--data", &csv, "--data", &named]);
    assert_eq!(again, tables);
    // JSON and tables mix.
    let mixed = run_tables(&project, &["--data", &csv, "--data", &data("outages.json")]);
    assert_eq!(mixed["report"]["outcomes"], wire["report"]["outcomes"]);
}

#[test]
fn tables_find_their_hooks_or_say_why_not() {
    let project = Project::new(
        "binding",
        &[
            ("m.omn", TABLES),
            ("one.omn", "data Outages: List<Bool>;\nreport n = fold(Outages, 0, |n, x| n + 1);\n"),
            ("monthly-returns.csv", "month,bonds\n1,0.01\n"),
            ("Outages.csv", "down\ntrue\n"),
            ("mystery.csv", "down\ntrue\n"),
            ("a=b.csv", "down\ntrue\n"),
            ("Spare.csv", "not,\"a table"),
        ],
    );
    let data = |name: &str| project.path(name);
    let run = |entry: &str, flags: &[&str]| {
        let entry = project.path(entry);
        let head = ["run", &entry, "--as-of", "2030-01-01", "--worlds", "20"];
        json(&[&head[..], flags].concat())
    };
    // The only hook takes any file.
    assert_eq!(run("one.omn", &["--data", &data("mystery.csv")])["exit"], 0);
    assert_eq!(run("one.omn", &["--data", &data("a=b.csv")])["exit"], 0);
    let lost = run("m.omn", &["--data", &data("mystery.csv")]);
    assert_eq!((&lost["exit"], &lost["diagnostics"][0]["code"]), (&json!(2), &json!("E-DATA")));
    let message = lost["diagnostics"][0]["message"].as_str().unwrap();
    for part in ["m.MonthlyReturns, m.Outages", "--data Hook=mystery.csv"] {
        assert!(message.contains(part), "{message}");
    }
    let twice = format!("Outages={}", data("mystery.csv"));
    let both = run("m.omn", &["--data", &data("Outages.csv"), "--data", &twice]);
    assert!(both["diagnostics"].to_string().contains("supplied twice"), "{both:#}");
    let wrong = run("m.omn", &["--data", "Outages=d.json"]);
    assert_eq!(wrong["diagnostics"][0]["code"], "E-REQUEST");

    // A table nothing reads is not even parsed when that is allowed.
    let spare = format!("Spare={}", data("Spare.csv"));
    let unread = "data Spare: Int;\ndata Outages: List<Bool>;\n\
        report n = fold(Outages, 0, |n, x| n + 1);\n";
    std::fs::write(project.path("spare.omn"), unread).unwrap();
    let flags = ["--data", &data("Outages.csv"), "--data", &spare];
    assert_eq!(run("spare.omn", &flags)["exit"], 2);
    assert_eq!(run("spare.omn", &[&flags[..], &["--allow-unused-data"]].concat())["exit"], 0);
    // By file name alone, too.
    let flags = ["--data", &data("Outages.csv"), "--data", &data("Spare.csv")];
    assert_eq!(run("spare.omn", &[&flags[..], &["--allow-unused-data"]].concat())["exit"], 0);
    let typo = format!("Nope={}", data("Outages.csv"));
    let typo = run("spare.omn", &["--data", &typo, "--allow-unused-data"]);
    assert_eq!(typo["exit"], 2);
}

#[test]
fn table_problems_name_file_row_and_column() {
    let project = Project::new(
        "cells",
        &[
            ("m.omn", TABLES),
            ("returns.tsv", "month\tbonds\n1\t0.01\n2\tn/a\n"),
            ("Outages.csv", "down\ntrue\n"),
        ],
    );
    let returns = format!("MonthlyReturns={}", project.path("returns.tsv"));
    let flags = ["--data", &returns, "--data", &project.path("Outages.csv")];
    let response = run_tables(&project, &flags);
    assert_eq!(response["exit"], 2);
    let found = &response["diagnostics"][0];
    assert_eq!(found["code"], "E-DATA");
    assert_eq!(found["message"], "returns.tsv row 3, column `bonds`: `n/a` is not a Real.");
    for (key, value) in [("file", "returns.tsv"), ("row", "3"), ("column", "bonds")] {
        assert_eq!(found["context"][key], value, "{found:#}");
    }
    std::fs::write(project.path("bad.csv"), b"down\n\xff\n").unwrap();
    let bad = run_tables(&project, &["--data", &project.path("bad.csv")]);
    assert_eq!(bad["diagnostics"][0]["code"], "E-DATA");
}

/// What runs the worlds is said on stderr when asked, and never in an answer.
#[test]
fn backends_answer_alike() {
    let model = root().join("tests/corpus/offshore_commissioning.omn");
    let run = |backend: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_omen"));
        command.args(["test", model.to_str().unwrap(), "--worlds", "200", "--format", "json"]);
        command.args(backend).env("OMEN_BACKEND_LOG", "1").output().unwrap()
    };
    let (plain, scalar) = (run(&[]), run(&["--backend", "scalar"]));
    let log = |output: &Output| String::from_utf8(output.stderr.clone()).unwrap();
    assert_eq!(plain.stdout, scalar.stdout);
    assert!(log(&plain).starts_with("omen: backend: soa, 600 worlds together, 0 again"));
    assert!(log(&scalar).starts_with("omen: backend: scalar, 0 worlds together, 0 again"));
    let jit = run(&["--jit"]);
    assert_eq!(plain.stdout, jit.stdout);
    let begins = match cfg!(feature = "jit") {
        true => "omen: backend: jit, 600 worlds together, 0 again",
        false => "omen: running without a JIT",
    };
    assert!(log(&jit).starts_with(begins), "{}", log(&jit));
}
