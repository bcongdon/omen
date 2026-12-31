# Omen documentation

## Writing models

If you're writing `.omn` models, start with the [guide index](guide/README.md). You can also pull
up short offline reference cards anytime with `omen guide`.

- [Tour](guide/tour.md)
- [Modeling patterns](guide/modeling-patterns.md)
- [Deep uncertainty](guide/deep-uncertainty.md)
- [Data and snapshots](guide/data-and-snapshots.md)
- [Reading reports](guide/reading-reports.md)
- [Style](guide/style.md)
- [Traps](guide/traps.md)

For complete worked models (in increasing order of complexity), see
[examples](../examples/README.md).

## Specifications

The five spec files are the normative source of truth for syntax, typing, semantics, diagnostics,
and wire formats:

- [Grammar](spec/GRAMMAR.md): surface syntax, operators, and prelude
- [Core calculus](spec/CORE_CALCULUS.md): graded types, effect rows, units, time, and linear resources
- [Stochastic semantics](spec/STOCHASTIC_SEMANTICS.md): keyed RNG, decision theories, inference, and EVPI
- [Diagnostics](spec/DIAGNOSTICS.md): error/warning registry, check modes, and replay tokens
- [Host ABI](spec/HOST_ABI.md): data hooks, CLI/WASM envelopes, and report/X-ray JSON schemas

## Decision records

Numbered ADRs record semantic and architectural choices (a later record can refine or supersede an
earlier spec section or ADR):

- [0001 Decision theories](adr/0001-decision-theories-and-extensibility.md)
- [0002 Assertion provenance](adr/0002-check-assertion-provenance.md)
- [0003 Policy linkage and search](adr/0003-policy-linkage-conditional-act-and-search.md)
- [0004 Time and measurements](adr/0004-bitemporal-epochs-and-measurements.md)
- [0005 Inventories and information value](adr/0005-linear-inventories-evpi-and-prior-art.md)
- [0006 Surface contracts](adr/0006-m1-ambiguities-and-surface-contracts.md)
- [0007 Runtime contracts](adr/0007-m3-runtime-contracts.md)
- [0008 Performance, cache, JIT](adr/0008-performance-sqlite-cache-soa-jit.md)
- [0009 Holes and suggestions](adr/0009-holes-and-checked-suggestions.md)
- [0010 Lists and trajectories](adr/0010-lists-as-data-and-trajectories.md)
- [0011 Units](adr/0011-user-and-scaled-units.md)
- [0012 Correlated inputs](adr/0012-correlated-inputs.md)
- [0013 Information value under risk rules](adr/0013-information-value-under-risk-rules.md)

## Working on Omen

- [Agent and contributor rules](../AGENTS.md)
- [Invariants and review](invariants.md)
- [Compiler workflow](compiler-workflow.md)
- [Defaults](defaults.md)
- [Open questions](../OPEN_QUESTIONS.md)
