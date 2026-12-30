//! UTF-8 text: parse, format, check and briefly run.
#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| omen_testgen::fuzz::source(data));
