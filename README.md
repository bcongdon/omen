# Omen

**An agent-native programming language for possible worlds.**

`omen` (`.omn`) is a standalone, Rust-implemented (native CLI + WebAssembly) probabilistic and epistemic decision-modeling language.

> Generating Monte Carlo simulation code is cheap; the scarce resource in human- and agent-authored models is **semantic trust, causal/epistemic hygiene, and knowing what to investigate next**.

## Core Pillars (Edition 0)

- **2D Graded Type System (Ontological Mode × Epistemic Standing):**
  - Algebraic effects for `Sample` (strictly keyed, no anonymous `rand()`), `Believe`, `Scenario<S>` (unweighted Knightian uncertainty — compile error if silently averaged), `Model<M>`, `Decide<D>`, `Observe`, and `Data<H>` (`needs`/`provide`).
  - Mandatory epistemic provenance (`Fact`, `Calibrated`, `Guess`, `Preference`, `Decision`) tracked as static dependency sets and dynamic variance attribution.
  - Units of measure (`USD`, `Share`, `USD/Share`, `Days`, `1/Year`), refinement types (`Prob`, `Simplex<N>`), and linear/affine resources (`linear struct Lot`).
  - Temporal filtrations (`@ epoch`) forbidding clairvoyance (`E-CLAIRVOYANCE`) and unifying Real Options + EVPI (`oracle`).
- **Decision Theories as Effect Handlers:** `CDT`, `EDT`, `FDT` paired with `EU`, `CVaR`, `Maximin`, `MinimaxRegret`, and `EAdmissible`.
- **Two-Stage Inference & Exact Litmus Checking:** Exact conjugate parameter updates (`Beta-Bernoulli`, `Normal-Normal`, `Gamma-Poisson`), exact rational finite enumeration for `check exact`, keyed BLAKE3 CRN simulation, and a compiler-emitted Causal & Epistemic X-Ray DAG.

## Specifications

- [CORE_CALCULUS.md](docs/spec/CORE_CALCULUS.md)
- [STOCHASTIC_SEMANTICS.md](docs/spec/STOCHASTIC_SEMANTICS.md)
- [DIAGNOSTICS.md](docs/spec/DIAGNOSTICS.md)
- [HOST_ABI.md](docs/spec/HOST_ABI.md)
- [GRAMMAR.md](docs/spec/GRAMMAR.md)
- [OPEN_QUESTIONS.md](OPEN_QUESTIONS.md)
- [skills/omen/SKILL.md](skills/omen/SKILL.md)

## Status

The compiler works: parsing, formatting, module loading, the graded type checker, typed bytecode
with its verifier, static dependency graphs and the offline guide. `omen check` also confirms every
`reject` block. `omen run` simulates reports, `omen test` runs every `check` and `reject`, and
`omen xray` with a date and a world count puts simulated weights on the graph. The same engine
runs natively and in WebAssembly with identical output.
[ADR 0007](docs/adr/0007-m3-runtime-contracts.md) lists what is still missing.

```sh
cargo run -p omen-cli -- check tests/corpus/power_contract_composed.omn
cargo run -p omen-cli -- xray tests/corpus/power_contract_composed.omn
cargo run --release -p omen-cli -- test tests/decision-theory/01_newcomb.omn
cargo run --release -p omen-cli -- run tests/corpus/offshore_commissioning.omn --as-of 2030-01-01
cargo run -p omen-cli -- fmt tests/corpus/offshore_commissioning.omn
cargo run -p omen-cli -- guide E-SCENARIO
```

## Quick Start

```sh
cargo test --workspace
cargo check --target wasm32-unknown-unknown -p omen-wasm
```
