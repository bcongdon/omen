//! Differential, metamorphic and fuzz oracles for the Omen engine. Dev only.
//!
//! [`interp`] is a second, deliberately plain reading of the specification over
//! programs that [`gen`] writes. Later engine work has to keep the two equal.

pub mod ast;
pub mod corpus;
pub mod fuzz;
pub mod r#gen;
pub mod interp;
pub mod meta;
pub mod mutate;
pub mod oracle;
pub mod rat;
pub mod rng;
pub mod shrink;

/// Cases for a test: `base`, times `OMEN_TESTGEN_SCALE`.
pub fn cases(base: u64) -> u64 {
    base * setting("OMEN_TESTGEN_SCALE", 1)
}

fn setting(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|s| s.parse().ok()).unwrap_or(default)
}

/// Where a run starts (`OMEN_TESTGEN_FROM`), so that a long search can go in
/// pieces.
pub fn first_seed() -> u64 {
    setting("OMEN_TESTGEN_FROM", 0)
}

/// Maps `n` seeds from [`first_seed`] on a few threads
/// (`OMEN_TESTGEN_THREADS`), in seed order.
pub fn par_map<T: Send>(n: u64, work: impl Fn(u64) -> T + Sync) -> Vec<T> {
    let threads = setting("OMEN_TESTGEN_THREADS", 2).max(1);
    let next = std::sync::atomic::AtomicU64::new(0);
    let mut all: Vec<(u64, T)> = std::thread::scope(|scope| {
        let (work, next) = (&work, &next);
        let spawn = |_| {
            scope.spawn(move || {
                let mut done = Vec::new();
                loop {
                    let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if seed >= n {
                        return done;
                    }
                    done.push((seed, work(first_seed() + seed)));
                }
            })
        };
        let handles: Vec<_> = (0..threads).map(spawn).collect();
        handles.into_iter().flat_map(|h| h.join().expect("a worker finished")).collect()
    });
    all.sort_by_key(|x| x.0);
    all.into_iter().map(|x| x.1).collect()
}
