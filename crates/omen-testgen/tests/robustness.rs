//! O4 and O6: damaged programs and modules are refused or run, never a panic.

use omen_mir::Module;
use omen_testgen::ast::Roots;
use omen_testgen::corpus::{Seed, seeds};
use omen_testgen::oracle::{ENTRY, files};
use omen_testgen::rng::Rng;
use omen_testgen::{cases, fuzz, r#gen, mutate, par_map};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// The repository's programs and some generated ones.
fn all_seeds() -> Vec<Seed> {
    let generated = (0..40).map(|seed| {
        let program = r#gen::program(seed);
        let checks: Vec<String> = program.queries.iter().map(|_| "0".into()).collect();
        let roots = if seed % 2 == 0 { Roots::Reports } else { Roots::Checks(&checks) };
        Seed { entry: ENTRY.into(), files: files(&program.print(roots)) }
    });
    seeds().into_iter().chain(generated).collect()
}

fn caught(work: impl FnOnce()) -> Option<String> {
    catch_unwind(AssertUnwindSafe(work)).err().map(|panic| {
        let text = panic.downcast_ref::<String>().cloned();
        text.or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_string())).unwrap_or_default()
    })
}

#[test]
fn token_mutations_never_break_the_pipeline() {
    let seeds = all_seeds();
    let failures = par_map(cases(1_200), |case| {
        let mut rng = Rng::new(case);
        let seed = &seeds[rng.below(seeds.len())];
        let mut files = seed.files.clone();
        let mut text = files[&seed.entry].clone();
        // Two edits reach programs one edit cannot keep well formed.
        for _ in 0..1 + rng.below(2) {
            text = mutate::tokens(&mut rng, &text);
        }
        files.insert(seed.entry.clone(), text);
        let mut ran = false;
        let failure = caught(|| ran = fuzz::program(&seed.entry, &files))
            .map(|why| format!("case {case}: {why}\n{}", files[&seed.entry]));
        (ran, failure)
    });
    let ran = failures.iter().filter(|r| r.0).count();
    println!("{ran} of {} token mutants checked and ran", failures.len());
    let failures: Vec<String> = failures.into_iter().filter_map(|r| r.1).collect();
    assert!(failures.is_empty(), "{} failures, first:\n{}", failures.len(), failures[0]);
}

fn modules() -> Vec<Module> {
    let checked = all_seeds()
        .into_iter()
        .filter_map(|s| Some(omen_mir::check(&s.entry, &s.files).compiled?.module));
    checked.collect()
}

/// `OMEN_TESTGEN_TRACE=1` prints each case first, to name one that aborts.
fn trace(case: u64) {
    if std::env::var_os("OMEN_TESTGEN_TRACE").is_some() {
        eprintln!("case {case}");
    }
}

fn verified_modules_never_panic(n: u64, damage: impl Fn(&mut Rng, &Module) -> Vec<u8> + Sync) {
    let jit = &omen_jit::Jit::eager();
    let modules = modules();
    assert!(modules.len() > 20);
    let results = par_map(n, |case| {
        trace(case);
        let mut rng = Rng::new(case);
        let which = rng.below(modules.len());
        let bytes = damage(&mut rng, &modules[which]);
        let mut verified = false;
        let failure = caught(|| {
            if let Ok(module) = Module::decode(&bytes) {
                verified = true;
                omen_infer::execute(module.clone(), 8);
                omen_infer::execute_on(module, 8, jit);
            }
        });
        (verified, failure.map(|why| format!("case {case}, module {which}: {why}")))
    });
    let ran = results.iter().filter(|r| r.0).count();
    let failures: Vec<String> = results.into_iter().filter_map(|r| r.1).collect();
    println!("{ran} of {n} damaged modules verified");
    assert!(failures.is_empty(), "{} failures, first: {:#?}", failures.len(), &failures[..1]);
}

fn structural(n: u64) {
    verified_modules_never_panic(n, |rng, module| {
        let mut module = module.clone();
        for _ in 0..1 + rng.below(2) {
            mutate::module(rng, &mut module);
        }
        module.encode()
    });
}

fn byte_level(n: u64) {
    verified_modules_never_panic(n, |rng, module| {
        let mut bytes = module.encode();
        mutate::bytes(rng, &mut bytes);
        bytes
    });
}

#[test]
fn structurally_damaged_modules_never_panic() {
    structural(cases(1_500));
}

#[test]
fn damaged_module_bytes_never_panic() {
    byte_level(cases(1_500));
}

/// The fuzz targets, over the corpus and random bytes, on stable.
#[test]
fn fuzz_targets_survive_a_smoke_run() {
    let seeds = seeds();
    for seed in &seeds {
        let text = &seed.files[&seed.entry];
        let request = serde_json::json!({"abi": "omen/0", "op": "test", "entry": seed.entry,
            "files": seed.files, "options": {"worlds": 20}, "data": []});
        fuzz::source(text.as_bytes());
        fuzz::request(request.to_string().as_bytes());
        if let Some(compiled) = omen_mir::check(&seed.entry, &seed.files).compiled {
            fuzz::module(&compiled.module.encode());
        }
    }
    par_map(cases(600), |case| {
        let mut rng = Rng::new(case);
        let mut noise: Vec<u8> = (0..rng.below(200)).map(|_| rng.below(256) as u8).collect();
        fuzz::source(&noise);
        fuzz::request(&noise);
        fuzz::module(&noise);
        // Damaged requests get past the first byte.
        noise = br#"{"abi":"omen/0","op":"check","entry":"m.omn","files":{"m.omn":""},"options":{},"data":[]}"#.to_vec();
        mutate::bytes(&mut rng, &mut noise);
        fuzz::request(&noise);
    });
}
