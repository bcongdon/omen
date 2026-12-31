# ADR 0001 — Decision theories and extensibility

**Status** Accepted (Edition 0 built-ins implemented; Edition 1/2 custom hooks deferred) · 2026-12-29

## Decision

Keep Edition 0’s intervention theories **and** ranking rules built in. Defer `Custom(score_fn)` to Edition 1. Authors can already write utility functions in Omen and run separate comparisons against the same model. They cannot install a new theory at runtime. A host can choose which predeclared comparison to run or display. A theory name in a data snapshot grants no execution authority.

The distinction matters for a question like “What if I care twice as much about losses?” A marked loss multiplier in the payoff function works with EU today. “What if the predictor changes when I change my policy?” changes which worlds count and needs a comparison handler. Probability weighting over ranked outcomes needs a third capability, access to the outcome law.

## Two operations behind one call

[Core calculus](../spec/CORE_CALCULUS.md#kernel) lowers `under(T, R, P, e)` to `handle Rank(R) in handle Compare(T,P) in e`. Preserve that split in MIR. Compare binds before the suspended model runs. Rank consumes its results. For each candidate table π and unweighted scenario s, the comparison defines a normalized outcome law Q(π,s) where support exists.

| Compare handler | What the runtime must control |
|---|---|
| CDT | Override one Act site while retaining natural shadows and shared exogenous noise. |
| EDT | Run the natural graph, condition within each view on the candidate action and reconstruct the original view mixture. Reject missing support before scoring. |
| FDT | Replace the nominal PolicyId’s entire table before any linked Act or Shadow reads it, including earlier predictor reads. |

These choices require verified site identity, access to the pre-intervention graph and control over replay. A payoff callback cannot recover the unchosen predictor state from a realized payoff. Running an arbitrary callback with that authority would also give it access to hidden values, continuation state and resource-bearing frames. The [intervention rules](../spec/STOCHASTIC_SEMANTICS.md#interventions-and-optimization) deliberately restrict Edition 0 to one unconditional target Act and finite policy tables.

**Milestone 2 boundary.** Have `omen-types` validate the two descriptors separately, including effect discharge, legal views, score units and remaining scenario axes. Have `omen-mir` retain them as distinct typed descriptors with policy and site IDs, source dependencies and replay requirements. Have `omen-infer` construct the candidate laws and apply the ranker. This is a semantic interface. EU can stream sums without allocating a table of every world. Keep the VM independent of host callbacks.

## Why defer even a pure hook?

A scalar function of the mean cannot express CVaR. For example, a fixed 5 and a fair lottery paying 0 or 10 have equal means and different lower-half averages. A function of one candidate’s distribution still cannot compute regret against other candidates or return the E-admissible set. Exposing an untyped list of samples now would freeze decisions about weights, censoring, precision and missing support before the exact and sampled engines agree. Edition 0 pays for this choice with a closed menu of risk and ambiguity rules. Its small analytical suite can test both engines against the same semantics.

## Edition 1 — Pure scoring over an explicit domain

Proposed signatures below are design notation. They reuse ordinary functions and the existing Rank handler. They add no continuation operation to the core.

~~~text
Custom(score_fn)       score_fn : WeightedLaw<Y> →[∅] Score<U>
CustomScenario(f)      f : ScenarioTable<S, Score<U>> →[∅] Score<U>
~~~

1. Expose a read-only finite normalized law per candidate and stratum. Combine equal outcomes and provide canonical value order, masses and folds. Preserve rational weights in exact mode. Hide world IDs, raw addresses, iteration order and random seeds. Require an explicit treatment of Pending. Reject unsupported exact arithmetic and unidentified laws before invoking user code.
2. Apply `Custom` **after** EDT’s view mixture. For example, cumulative prospect scoring can partition gains and losses around a marked reference point, order outcomes and difference transformed cumulative masses. An ordinary pointwise utility suffices only when probabilities retain their original weights.
3. Keep scenario keys visible and unweighted. `Custom` leaves the scenario axis outstanding. Require stratification, a declared prior or an explicit ambiguity rule. For Hurwicz, `CustomScenario` can compute α·max(u) + (1−α)·min(u) from per-scenario scores, with α a marked optimism preference in [0,1]. This rule expresses a preference over extremes. It supplies no probability law. Keep cross-candidate and set-valued rules built in until there is a whole-table interface.
4. Require a total, bounded, unrestricted function with a closed empty effect row, no oracle authority, no nested queries and no linear or affine captures. Allow declared immutable configuration available at the evaluation cut. Preserve its sources and the input, selection and control grades on the result. An empty row alone cannot certify a capture’s availability. Scores are terminal analysis values and cannot enter a policy view. Preserve units, deterministic ordering, all ties and the rule identity in X-ray and replay.
5. Permit runtime selection among prechecked functions with the same signature through a finite selector fixed before simulation. Include its provenance and selection in the run identity. Loading fresh source requires normal compilation and verification. This keeps native and WASM execution identical.

## Edition 2 — Restricted comparison handlers

Start with a declarative `handler` that composes verified operations such as site substitution, policy-table substitution and conditioning on a designated natural action. Lower it to an inspectable Compare plan. Check that it handles only its declared Decide label, preserves other rows and dependency grades, respects ACT and authorized information cuts, maintains acyclicity and reports unsupported conditioning. A handler may transform the graph without giving a policy access to hidden nodes.

Use the existing `safe(H,e)` rule for every branch. Replay a closed root with immutable inputs and stable noise addresses. Never clone a live linear continuation. Defer general user resumptions until there is a preservation argument for multiplicity, information flow and replay. Reject opaque native plug-ins because they bypass those checks and cannot be replayed portably.

## Acceptance tests

- Edition 0 keeps the Newcomb, lesion and twin rankings and the Ellsberg rejection. Changing EU to another ranker must leave the compared laws unchanged.
- Edition 1 must reproduce built-in EU and CVaR from the same laws, including an atom split at the quantile. Hurwicz at α=0 must match Maximin. A missing scenario handler, future capture, draw or captured lot must fail statically.
- Edition 2 must express the three built-ins as plans with identical support, linked reads, grades and replay traces before exposing custom comparison semantics.
