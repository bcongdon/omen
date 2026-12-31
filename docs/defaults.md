# Defaults

What Omen picks when you don't say, what it costs, and how to change it.

| Area | Default | What it costs | Change it |
|---|---|---|---|
| [Worlds](#worlds) | 10,000 | Sampling error remains | `--worlds N` |
| [Seed](#seed) | 0 | One fixed sample | `--seed N` |
| [As-of date](#as-of-date) | `test`: 2030-01-01. `run`: none | `run` refuses to start | `--as-of DATE` |
| [Backend](#backend) | `soa`, 64 worlds at a time, on all cores | Nothing in the answer | `--backend`, `--jit` |
| [Cache](#cache) | Off | Every run starts over | `--cache`, `--cache-dir DIR` |
| [Sweeps](#sweeps) | On | Extra reruns | `--no-sweeps` |
| [Data](#data-strictness) | Strict | An unused entry is an error | `--allow-unused-data` |
| [Warnings](#warnings-and-errors) | Do not fail a command | You have to read them | No flag |

## Worlds

`run`, `test` and a weighted `xray` use 10,000 worlds (`omen-infer`, `DEFAULT_WORLDS`). The accepted
range is 1 to 10,000,000. Time grows with the count. Sampling error shrinks roughly with its square
root. `check` samples nothing.

`xray` without `--as-of` prints the static graph. With `--as-of` it simulates, even without `--worlds`.

## Seed

The default is 0. A seed is an unsigned 64-bit integer. Draws are addressed by stage, world, module
and key, so the same model, data, date, seed, world count and engine give the same report.

## As-of date

`run` needs `--as-of`, and so does `xray` when given a seed, world count, data or `--no-sweeps`.
`test` falls back to 2030-01-01 (`omen-infer`, `DEFAULT_AS_OF`). That is a fixed fictional date, not
today: Omen reads no clock. A model's `require` on `now` can fail at either date.

## Backend

`--backend scalar` runs one world at a time, `soa` (default) 64 at a time, and `jit` compiles numeric
work to machine code. `--jit` means `--backend jit`. All three answer with the same bytes. Without
the `jit` build feature, or on a host with no code generator, a JIT request says so on stderr and
runs without it. Build it with `cargo build --release -p omen-cli --features jit` (needs Rust 1.98).

The native engine uses the available cores. WASM runs on one thread. Neither changes a result.
`OMEN_BACKEND_LOG=1` prints what ran the worlds.

## Cache

Off by default. `--cache` keeps results in `~/.cache/omen`, `--cache-dir DIR` elsewhere, and
`--no-cache` states the default. It is a private SQLite file (directory 0700, file 0600) capped at
512 MiB (`omen-cache`, `CAP`). A cache never changes the response. If it cannot be trusted or opened,
the run says so on stderr and goes on without it. Non-Unix systems always run without it. A different
build of the engine does not reuse entries. `OMEN_CACHE_LOG=1` prints hits and misses.

## Sweeps

`run` and weighted `xray` move constants by factors from 0.5 to 2 to find where the best action flips.
A sweep uses at most 1,000 worlds and covers at most 32 constants per report (`omen-infer`,
`analysis`). "No flip" speaks only for the range that ran. `--no-sweeps` skips them. Rankings and
information value still run.

## Limits

| Limit | Value | Owner |
|---|---|---|
| Branches of an `exact` check | 65,536 per root | `omen-vm`, `machine` |
| Values of one integer draw in an `exact` check | 65,536 | `omen-vm`, `laws` |
| Candidate tables of one policy | 4,096 | `omen-types`, `omen-infer` |
| Joint cells of a `credal` set | 4,096 | `omen-types`, `credal` |
| Candidates that get information value | 256 | `omen-infer`, `analysis` |
| Syntax nesting depth | 200 | `omen-syntax`, `MAX_DEPTH` |
| Worlds times steps in one trajectory report | 50,000,000 | `omen-infer`, `trajectory` |
| Exact rationals | 128-bit parts | `omen-types`, `omen-vm` |
| Particles for a fit with no closed form | 8,192 | `omen-infer`, `engine` |
| WASM request | 16 MiB | `omen-wasm`, `MAX_REQUEST` |

Passing a budget is an error, normally E-BUDGET. An `exact` check never falls back to sampling.

## Data strictness

- An entry given with `--data` for a hook that nothing selected reads is E-DATA. `--allow-unused-data` ignores it.
- A host entry replaces the `provide` fixture for the same hook.
- Nothing is coerced, and unknown fields are refused. A snapshot dated after the as-of date is refused.
- A snapshot older than its `max_age_days` warns W-STALE-FACT. CSV and TSV tables never go stale.

Field-by-field rules are in the [host ABI](spec/HOST_ABI.md).

## Warnings and errors

A warning (`W-`) does not by itself change the exit status. An error (`E-`) does: 1 for a model,
test or format failure, 2 for a request, data or replay failure, 3 for an internal error. A check that
ends inconclusive or vacuous fails the test with E-CHECK.

W-LOW-ESS fires when the effective sample size is below the larger of 20 and a tenth of the sample.
W-SURPRISE fires when the observed evidence was less likely than 0.001 under the model.

## Honest boundaries

- **Sampled checks are not proofs.** `check always` passing means no counterexample in the worlds
  tried. `check possible` needs a witness. Not finding one does not show it is impossible.
  `check estimate` passes only when its whole 95% interval is inside the band. Only `check exact`
  covers every branch.
- **`oracle` is a benchmark.** It prices a choice made with information nobody would have. It is not a
  strategy you can follow, and W-ORACLE labels rankings that depend on it.
- **Common random numbers are a modeling claim.** Sharing a key pairs alternatives in the same world.
  Equal marginals do not identify a joint law, so win rates and per-world differences depend on
  the coupling you chose. See [open question 4](../OPEN_QUESTIONS.md#4-coupling-and-statistical-identification).
