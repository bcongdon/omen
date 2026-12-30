//! An `omen/0` request through the WebAssembly crate.
#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| omen_testgen::fuzz::request(data));
