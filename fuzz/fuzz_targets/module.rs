//! A postcard module: decode, verify and run.
#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| omen_testgen::fuzz::module(data));
