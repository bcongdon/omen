# Omen Compiler & Language Development Guide

This repository is a standalone Rust workspace implementing the **Omen** (`.omn`) programming language. It has no dependency on any other repository. All examples, tests and fixtures must use fictional, generic domains.

## Route

| Question | Read |
|---|---|
| What must stay true, who owns what, how to review | [`docs/invariants.md`](docs/invariants.md) |
| Commands, gates, adding a code, builtin, flag, example, keyword or doc | [`docs/compiler-workflow.md`](docs/compiler-workflow.md) |
| What Omen does when you don't say, and limits | [`docs/defaults.md`](docs/defaults.md) |
| Writing `.omn` models | [`skills/omen/SKILL.md`](skills/omen/SKILL.md), [`docs/guide/style.md`](docs/guide/style.md) |
| All documentation | [`docs/README.md`](docs/README.md) |

## Source of Truth

Before changing syntax, typing, semantics, diagnostics, or wire formats, read the relevant specification:

- `docs/spec/GRAMMAR.md`: Surface syntax, precedence, prelude, bidirectional inference rules
- `docs/spec/CORE_CALCULUS.md`: 14-form kernel, graded types (`Provenance`, `Epoch`, `Effect` rows, `Units`, `Refinements`, `Linearity`), handler safety
- `docs/spec/STOCHASTIC_SEMANTICS.md`: Keyed BLAKE3 RNG addresses, CRN, processes, `CDT`/`EDT`/`FDT`, `EU`/`CVaR`/`Maximin`/`MinimaxRegret`/`EAdmissible`, conjugate updating, exact rational enumeration
- `docs/spec/DIAGNOSTICS.md`: Closed `E-*`/`W-*` registry, human + JSON formatting, `Diagnostic.schema.json`, check modes & replay
- `docs/spec/HOST_ABI.md`: `needs`/`provide` hooks, CLI/WASM `omen/0` ABI, `RunReport.schema.json`, `XRay.schema.json`
- `OPEN_QUESTIONS.md`: Deliberate Edition 0 boundaries (do not silently relax without an ADR)
- `docs/adr/`: Numbered Architecture Decision Records for any semantic change

## Crate Pipeline Map (Strict Boundaries)

| Crate | Owns | Must NOT depend on |
|---|---|---|
| `omen-diag` | Error/warning code registry, spans, JSON & human renderers, schema constants | Any compiler phase or runtime crate |
| `omen-syntax` | Lexer, parser, lossless AST/CST spans, canonical formatter | `omen-hir` or downstream |
| `omen-hir` | Module DAG loader, name resolution, stable IDs, surface sugar desugaring | `omen-types` or downstream |
| `omen-types` | Units, refinements, provenance sets, effect rows, filtration epochs, linearity | `omen-mir` or downstream |
| `omen-mir` | Typed MIR, policy/shadow links, X-ray DAG extraction, MIR verifier, bytecode lowering | `omen-vm`, `omen-infer`, CLI |
| `omen-vm` | Portable bytecode VM, one world or 64 lanes at a time, per-world arena, deterministic math & keyed BLAKE3 RNG | Host I/O, clock, ambient entropy |
| `omen-infer` | Exact rational enumerator, world scheduler, conjugate updates, `CDT`/`EDT`/`FDT` & robust rules, `check` runner | CLI/filesystem I/O |
| `omen-jit` | Cranelift code for the numeric plans of `omen-vm`. Native only, behind the `jit` feature of `omen-cli` | `omen-infer`, `omen-wasm` |
| `omen-cache` | Private SQLite store of verified modules, fits and world rows, keyed by content. Native only | `omen-infer`, `omen-wasm` |
| `omen-cli` | CLI (`check`, `run`, `test`, `xray`, `guide`, `fmt`), file/snapshot loaders | — |
| `omen-wasm` | `wasm32-unknown-unknown` `alloc`/`invoke`/`free` ABI + embedded guide | Native OS I/O |
| `omen-testgen` | Random programs, a second exact interpreter, differential and mutation oracles. Dev only, never published | Nothing may depend on it |

`omen-testgen/src/interp.rs` must stay independent of the engine: never fix a disagreement by copying engine code. `OMEN_TESTGEN_SCALE=20 cargo test -p omen-testgen` searches longer. `fuzz/` is a separate workspace for `cargo fuzz`.

## Canary–Cluster–Verify (CCV) Workflow

1. **Canary:** Add the smallest failing test (or golden compile-fail/run-pass snapshot) for the behavior you are adding or fixing.
2. **Cluster:** Confine edits to the owning crate(s) in the pipeline map above. Never leak phase-local IDs into wire formats (`omen/0` JSON).
3. **Verify:** Run the targeted crate tests first, then the workspace finish gate:

```sh
cargo test -p <crate>
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p omen-cli --features jit
cargo check --target wasm32-unknown-unknown -p omen-wasm
```

The workspace commands need Rust 1.98, because `omen-jit` does.

## Non-Negotiable Invariants

- **Native & WASM determinism:** All core crates (`omen-diag` through `omen-infer`) must compile cleanly on both native and `wasm32-unknown-unknown` with zero ambient I/O, clocks, or OS randomness.
- **Litmus & Corpus always green:** Every test in `tests/decision-theory/` (8 analytical games) and `tests/corpus/` (4 composed models) must pass, and so must `examples/`, which `README.md` quotes with its output.
- **Everything else:** backend parity, `unsafe`, cache keys and canonical owners are in [`docs/invariants.md`](docs/invariants.md).
- **No silent semantic shortcuts:** If a spec detail is ambiguous or seems broken during implementation, stop and surface it rather than silently weakening a type, linearity, filtration, or scenario rule.
