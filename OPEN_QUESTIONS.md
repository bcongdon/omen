# Open language design questions

These boundaries are intentional in edition 0. Each one has a conservative working rule today and a concrete bar that any future change should clear (along with an ADR).

## 1. Sequential and multi-stage decisions

Edition 0 restricts each comparison (`compare_actions` / `under`) to a single target `decide` site reached at most once per world, with finite policy tables or an explicit `Grid`. Real decisions often unfold in stages: you run a pilot in June, observe its outcome in July, and decide whether to scale in August.

Supporting multi-stage contingent plans raises two distinct problems: the surface representation of a plan tree (ADR 0003 sketches precommitted contingent plans evaluated by forward replay, which do not have a prelude name yet) and the solver strategy (dynamic programming / backward induction breaks down cleanly only when the decision rule is time-consistent, which fails for `CVaR` and `MinimaxRegret` unless the risk functional is explicitly nested or evaluated over the whole strategy). Before adding multi-stage optimization, define how nested `decide` sites interact with `CDT`/`EDT`/`FDT`, how reach mass is reported per stage, and require agreement with full strategy-table enumeration on finite two-stage games.

## 2. Posterior queries with `belief(x | @t)`

The core calculus reserves `belief(x | @t)` for projecting a hidden variable onto the decision maker's public information at cut `t`, returning `Dist<B> @ (t, t)` without leaking future realizations. In practice, full general-purpose posterior projection inside a simulation is hard: once a model mixes continuous priors, non-conjugate likelihoods, or path-dependent sensors, computing the exact conditional law at an arbitrary cut requires either nested inference or a compiled sufficient-statistic interface.

Today, explicit `update` blocks handle conjugate and particle-filtered learning from data hooks, while `belief(x | @t)` remains bounded to finite enumeration or recognized conjugate kernels (otherwise `E-EFFECT`). Extending it should require a clear specification of which public observations enter the conditioning set (including absence of an event and decision reachability), plus differential checks against exhaustive enumeration on discrete models before supporting nested continuous approximations.

## 3. Linear resources across multi-shot checkpoints and inventory operations

Replaying a closed root creates a fresh hypothetical ledger in each world, so a linear resource can never duplicate a real external claim. Today, `safe(H, e)` forbids capturing live linear values across enumerating, resampling, or comparing handlers, and linear records remain module-private with use-once checking per realized path.

Two questions remain open here. First, carrying a linear queue or inventory across an SMC checkpoint would avoid expensive root replays on long simulations, but persistent snapshots would need branch-indexed ownership, non-escaping results, and a preservation proof across split, prune, resample, and join (tested on a queue with partial fills and a dropped sibling). Second, use-once typing does not by itself prevent two constructor calls from minting the same asset; the protected inventory tokens, single-issuance snapshot rules, and checked `split`, `merge`, and `sort_by` operations specified in [ADR 0005](docs/adr/0005-linear-inventories-evpi-and-prior-art.md) have not been exposed in surface syntax yet.

## 4. Coupling and statistical identification

A stable key chooses a specific joint law across counterfactual worlds (common random numbers). Equal marginals never uniquely identify that joint law: two couplings with identical marginals produce the same expected utility, yet can disagree sharply on win rates, tie rates, and per-world treatment effects. Should reports offer or require a sensitivity envelope over plausible couplings for paired comparisons?

Separately, correlated guesses often share an underlying fitted parameter, and conditional predictive value, causal effect, and the value of a feasible real-world experiment can rank inputs in different orders. Turning an information-value row into a concrete research plan requires a declared baseline, an explicit intervention cost, and a clear estimand.

## 5. Non-nominal policy linkage

Nominal `PolicyId` plus explicit `shadow` links make Newcomb's problem and twin games auditable without accidental coupling. Extensional equality would wrongly link unrelated agents that happen to share code, while nominal equality loses intended linkage across wrappers, approximate simulations, or copies operating at different information states. In addition, a whole-table intervention alters off-path cells, whereas a single-input intervention can leave an upstream predictor unchanged.

Edition 0 intentionally captures stipulated links only and keeps cyclic linkage and multiple target `Act` sites out of scope. Any move toward richer linkage should include separate tests for renamed imports, independently declared clones, differing views, and mutually predicting agents, and should decide whether the language needs an explicit equivalence relation, a view morphism, or a fuller account of logical uncertainty.

## 6. Random stopping-time filtrations

The event "the first successful inspection has happened by `t`" is observable at `t` if results arrive immediately, whereas "the last success before the horizon" generally requires future knowledge. An epoch typed only as a random `Date` cannot tell the two apart.

Today, Omen avoids the gap by representing deadlines with bounded folds over deterministic clocks and returning `By<H, T>` (`Reached` or `Pending`). Allowing first-class stopping times means deciding whether they should be generated solely from adapted first-hit folds or accepted via explicit measurability certificates -- the latter is more expressive, but much harder to verify under censoring, missing records, and path-dependent clocks. Any design needs to represent the no-hit case as infinity, prove that shifting a decision to the stop does not condition away that mass, and agree with bounded unrolling on every finite trace.

## 7. Exact inference across continuous boundaries

When a finite subgraph shares a continuous parent with downstream decisions, integrating out the subgraph's unconditional marginal can silently destroy both evidence and coupling. Supporting hybrid exact-plus-sampled inference ("exact islands" compiled to circuits or BDDs) requires an interface that carries sufficient conditional state across the boundary without duplicating or dropping parent dependencies.

Before permitting elimination across continuous boundaries, require agreement with full enumeration on discretized parents, and require a genuine support argument over every parent value -- including unseen regions -- before certifying any global impossibility or zero-probability claim.
