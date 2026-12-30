//! Fuzz target bodies. `fuzz/` hands them to libFuzzer and `tests/` runs them
//! over a seed corpus on stable.

use crate::oracle::{ENTRY, files, options};
use omen_mir::Module;
use serde_json::{Value, json};

/// Parse, format, check and briefly run arbitrary text.
pub fn source(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else { return };
    program(ENTRY, &files(text));
}

/// Every phase over a file map. No phase may panic or report a compiler defect.
/// True if the program checked, so it also ran.
pub fn program(entry: &str, files: &std::collections::BTreeMap<String, String>) -> bool {
    if let Some(text) = files.get(entry) {
        let file = omen_diag::SourceFile::new(entry, text);
        if let Ok(formatted) = omen_syntax::format_source(&file) {
            let again = omen_diag::SourceFile::new(entry, &formatted);
            let twice = omen_syntax::format_source(&again).expect("formatted text parses");
            assert_eq!(formatted, twice, "formatting is not idempotent");
        }
    }
    let checked = omen_mir::check(entry, files);
    internal(&checked.diagnostics);
    let ran = checked.compiled.is_some();
    if let Some(compiled) = checked.compiled {
        let bytes = compiled.module.encode();
        let decoded = Module::decode(&bytes).expect("a compiled module decodes");
        assert_eq!(decoded, compiled.module);
        let options = options(50);
        internal(&omen_infer::respond_test(entry, files, &options, &[]).diagnostics);
        internal(&omen_infer::respond_run(entry, files, &options, &[]).diagnostics);
    }
    ran
}

fn internal(diagnostics: &[omen_diag::Diagnostic]) {
    let found = diagnostics.iter().find(|d| d.code.as_str() == "E-INTERNAL");
    assert!(found.is_none(), "E-INTERNAL: {}", found.map_or("", |d| &d.message));
}

/// One `omen/0` request through the WebAssembly crate's entry point.
pub fn request(data: &[u8]) {
    let mut data = data.to_vec();
    // Keep a valid request cheap. Damaged ones reach the decoder as they are.
    if let Ok(mut value) = serde_json::from_slice::<Value>(&data) {
        let runs = matches!(value["op"].as_str(), Some("run" | "test" | "xray"));
        let cheap = value["options"]["worlds"].as_u64().is_some_and(|n| n <= 50);
        if runs && !cheap && value["options"].is_object() {
            value["options"]["worlds"] = json!(50);
            data = value.to_string().into_bytes();
        }
    }
    let response: Value =
        serde_json::from_slice(&omen_wasm::handle(&data)).expect("a response is JSON");
    for d in response["diagnostics"].as_array().expect("diagnostics") {
        assert!(d["code"] != "E-INTERNAL", "E-INTERNAL: {}", d["message"]);
    }
}

/// Decode, verify and run a module. What verifies must not panic.
pub fn module(data: &[u8]) {
    if let Ok(module) = Module::decode(data) {
        omen_infer::execute(module, 8);
    }
}
