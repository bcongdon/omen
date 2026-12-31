# Invariants and review bar

Status: normative

## Where each rule lives

Each rule has one owner. Link to it. Do not copy it.

| Topic | Owner |
|---|---|
| Syntax and prelude | [Grammar](spec/GRAMMAR.md) |
| Types, effects, units, time, resources | [Core calculus](spec/CORE_CALCULUS.md) |
| Draws, decision theories, inference | [Stochastic semantics](spec/STOCHASTIC_SEMANTICS.md) |
| Codes, check modes, replay | [Diagnostics](spec/DIAGNOSTICS.md) |
| Data, wire format, report schemas | [Host ABI](spec/HOST_ABI.md) |
| Why a semantic rule changed | [Decision records](README.md#decision-records) |
| What is deliberately left open | [Open questions](../OPEN_QUESTIONS.md) |
| Defaults and limits | [Defaults](defaults.md) |
| Model style and common mistakes | [Style](guide/style.md), [traps](guide/traps.md) |
| Commands, gates, checklists | [Compiler workflow](compiler-workflow.md) |
| Crate boundaries, change process | [AGENTS.md](../AGENTS.md) |
| Invariants, canonical owners, review | This page |

## Core invariants

- **Stop instead of weakening.** If a spec is ambiguous or seems wrong, say so. Do not quietly relax a
  type, linearity, filtration or scenario rule.
- **One pipeline.** Crates depend downward only, as in the [crate map](../AGENTS.md).
  Fix a problem in the phase that owns it. Do not re-derive its answer elsewhere.
- **No ambient authority.** `omen-diag` through `omen-infer` compile for native and
  `wasm32-unknown-unknown` with no file, network, clock or OS randomness. `omen-cli` loads files.
- **Determinism.** A result depends on the model, data, date, seed, world count and engine. Thread
  count, scheduling and evaluation order never show. Reductions run in world order.
- **Backend parity.** `scalar`, `soa`, `jit` and WASM give the same bytes. Use portable math from
  `omen-vm`. No FMA contraction, relaxed SIMD or reordering.
- **Stable identity.** A draw address never holds a source offset, visit order, policy or theory.
  Phase-local IDs stay out of `omen/0` JSON.
- **Unsafe code is contained.** It lives in `omen-jit`, the WASM memory adapter and exports in
  `omen-wasm`, and one user-ID call in `omen-cache`. Adding more needs a stated reason.
- **The second interpreter stays independent.** Never settle a disagreement by copying engine code
  into `omen-testgen/src/interp.rs`.
- **Cache keys are sound.** Full 32-byte BLAKE3 digests over length-framed parts, tied to a digest of
  the engine's sources, lockfile and compiler. A crate that can change a stored result belongs in
  `SEMANTIC` in `omen-cache`'s build script. Doubt is a miss. A cache never changes a response.
- **Codes are closed.** Every code is in the registry, the specification and an exhaustive card match.
- **Synthetic data only.** Examples, tests and fixtures use fictional, generic domains.

## Canonical owners

Look here before adding a helper.

| Concern | Crate | Entry module under `src/` |
|---|---|---|
| Lexing, parsing, formatting | `omen-syntax` | `lexer`, `parser`, `format` |
| Module graph, names, stable IDs, sugar | `omen-hir` | `loader`, `scope`, `lower`, `check` |
| Prelude names | `omen-hir` | `prelude` |
| Types, units, refinements | `omen-types` | `infer`, `env` |
| Provenance, effect rows, epochs, policy links | `omen-types` | `sources`, `rows`, `flow`, `time` |
| Use-once values | `omen-types` | `linear` |
| Holes and suggestions | `omen-types` | `repair` |
| Portable program, verifier | `omen-mir` | `lower`, `module`, `verify` |
| Static X-Ray graph | `omen-mir` | `xray` |
| Interpreter and arena | `omen-vm` | `machine` |
| Keyed RNG, laws, math | `omen-vm` | `rng`, `laws`, `math` |
| Batched worlds | `omen-vm` | `executor`, `plan`, `wide` |
| Machine code | `omen-jit` | `lib`, `lower` |
| World scheduling, fitting | `omen-infer` | `engine` |
| Decision theories and ranking rules | `omen-infer` | `compare` |
| Information value and sweeps | `omen-infer` | `analysis`, `worth` |
| Checks and replay | `omen-infer` | `campaign`, `replay` |
| Reports, trajectories, terminal text | `omen-infer` | `run`, `trajectory`, `human`, `report` |
| Snapshots, CSV and TSV, run options | `omen-infer` | `snapshot` |
| Cache content keys | `omen-mir`, `omen-vm` | `slice`; `reuse`, `codec` |
| Cache store | `omen-cache` | `lib`, `place` |
| Codes, spans, renderers, envelope | `omen-diag` | `code`, `diagnostic`, `render`, `wire` |
| Offline guide cards | `omen-diag` | `guide` |
| CLI flags, file loading | `omen-cli` | `args`, `files` |
| WASM request handling | `omen-wasm` | `lib`, `memory`, `exports` |
| Differential and fuzz oracles | `omen-testgen` | `oracle`, `interp`, `fuzz` |

## Review checklist

1. **Right owner?** The change extends the owning module and adds no second parser, table or analysis.
2. **Spec first?** A change to syntax, typing, semantics, codes or wire format updates the spec, and a
   semantic change has a decision record.
3. **Proof?** The smallest failing test came first. Analytical results have a hand calculation.
4. **Still deterministic?** No new clock, randomness, iteration-order or floating-point dependence.
   Native, batched, JIT and WASM paths agree.
5. **Contracts intact?** Draw keys, IDs, cache keys and `omen/0` stay stable or are versioned.
6. **Honest?** Estimates, sampled checks and missing values say what they are. Docs and guide cards
   match the behavior.
