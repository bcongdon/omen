# ADR 0007 — M3 runtime contracts

**Decision for M3 · 2026-12-29.** Refines [ADR 0005](0005-linear-inventories-evpi-and-prior-art.md) on credal sets and supersedes the conjugate-only prior rule in [stochastic semantics](../spec/STOCHASTIC_SEMANTICS.md#learning-and-conditioning-v0-core). The static rules below are checked by `omen check`.

## 1. Comparing actions without naming a theory

`compare_actions(R, P, e)` is `under(CDT, R, P, e)`. `P` may be `Grid(P, [θ…], candidate)`. It lowers to the same MIR, so reports and X-ray labels still say CDT.

It adds one rule: `Link<P> ∉ row(e)`. No `shadow(P, _)` of the compared policy may reach `e`, directly or through a helper, unless `natural(P, …)` has already discharged it. Without a linked read, CDT, EDT and FDT describe the same intervention. With one they differ, and the author must name the theory. The violation is E-POLICY at the call.

The rule is about linkage only. EDT still conditions on the natural policy’s choices, so it can report E-SUPPORT, or differ through confounding, where CDT does not. `compare_actions` means the causal question.

**Canary.** A model whose predictor shadows `P` is accepted by `under(CDT, …)` and refused by `compare_actions`. The same model reading `natural(P, shadow(P, v))` is accepted.

## 2. Named credal sets

~~~omn
credal Tilted(Mix) because "urn draw records, revision 2" {
    BlackRich >= 3 / 5,
    BlackRich <= 4 / 5
}
~~~

A module item, importable when `pub`. Axes are distinct enums with nullary variants. A bound is one `<=`, `>=` or `==` between expressions affine in the weights of joint cells, with rational literals. One axis names a cell by its variant and several by a tuple in axis order. Strict bounds are rejected, so the set is closed.

Checking proves the set meets `{w ≥ 0, Σw = 1}` by exact phase-one simplex with Bland’s rule. An empty set is E-REFINEMENT, and at most 4096 cells are allowed. The declaration is one ledger source of kind Guess carrying the rationale, so its numbers need no other marking.

`EAdmissible(C)` requires C’s axes to equal, as a set, the scenario axes the compared model leaves open. A missing or extra axis is E-SCENARIO. Bare `EAdmissible` keeps the full simplex. C’s source joins the comparison’s provenance and graph. In MIR, `Module::credals` lists each cell with the last axis varying fastest.

**Canary.** In [04](../../tests/decision-theory/04_ellsberg_knightian.omn), BlackRich mass in [3/5, 4/5] admits only Black, where the full simplex admits all three bets. Contradictory bounds, unknown cells, a strict bound and wrong axes each fail to check.

## 3. Non-conjugate priors

`update p from log using L` takes any prior law whose values can be the parameter of `L`.

| Likelihood | Accepted priors |
|---|---|
| Bernoulli | A law over probabilities: Beta, Uniform01, `Dist<Prob>`, or numbers proved to lie in [0, 1] such as a Categorical |
| Poisson | A law over numbers proved nonnegative: Gamma, `uniform` from zero up, Categorical of nonnegative values |
| Normal(v) | A law over numbers |

Proof is static, from the constructor or the declared type. A mismatch is E-TYPE. The result is `Dist<T>` for the prior’s item `T`.

Beta/Bernoulli, Gamma/Poisson, Normal/Normal and finite Categorical priors stay exact. Other pairs need simulation. A `check exact` that forms one from a known constructor is E-TYPE. A prior received as a parameter carries no constructor, so the engine must refuse it at run time.

## 4. Short circuits are control flow

`&&` and `||` are lazy, and the checker grades them exactly like `if`. M2 let a pure right operand ignore the left one, because reading first and then combining gives the same value. That equality fails once evaluation can stop: hoisting could raise E-KEY or E-NUMERIC on a path the program skips. The exemption also gave `a || b` and `if a { true } else { b }` different answers. It is removed.

**Canary.** A sensor read guarded by a later fact is E-CLAIRVOYANCE under `&&`, `||` and `if`. Binding the reading first is accepted, as `monotonic_phase` in [the power contract model](../../tests/corpus/power_contract_composed.omn) now does.

## Runtime

### Draws and coupling

Every draw is a BLAKE3 function of the seed, the world, a namespace and its key. Declared samples and beliefs use the namespace of their function. The engine adds `omen/sensor:`, `omen/ar1:`, `omen/latent:`, `omen/prior:` and `omen/fit:`, which no program can write. Thread count and evaluation order cannot change a draw.

A world remembers its draws while candidates are replayed in it. The same key with a different law is E-KEY within one scenario cell. Across cells the draw is recomputed from the same uniform, because the cells are alternatives and not one world.

### Numbers

`Rat` stays exact in `check exact`. In simulation it is exact while both operands are, and binary64 otherwise. A non-integral day count used as a date is E-NUMERIC.

### Learning

Conjugate updates are exact. Other priors use 8192 weighted particles. They are resampled and moved by one Metropolis step whenever the effective sample size falls below half. Evidence from `observe` weights whole worlds and is never resampled, so W-LOW-ESS is the signal to change the model or add worlds. A numeric `observe` reports a density, so `logEvidence` is null and the value appears as a separate log-normalizer. Densities in different units cannot be compared by mistake.

### Ranking and its evidence

- Candidates share worlds. Scenario cells are simulated and reported one at a time and never pooled. Dominance is reported only when several cells are open.
- Two binary64 outcomes or scores are equal when |a − b| ≤ 2⁻⁴⁰ max(|a|, |b|), about 4,000 units in the last place. Adding the same terms in another order then never counts as a win, a best action or dominance. Rationals compare exactly. A result that is zero up to cancellation in one candidate and exactly zero in another is still a difference, because the terms behind it are not kept.
- EDT reads a `Grid` candidate with the constants of the current sweep, like every other theory.
- EVPI is cross-fitted with five folds and 200 bootstrap replicates that refit. It covers expected utility under CDT or FDT, in one stratum, with at most 256 candidates. [ADR 0013](0013-information-value-under-risk-rules.md) adds `CVaR` and `MinimaxRegret`. EDT conditions on the act, so its worlds are not paired and the row is omitted. An input whose upper bound is below one percent of the outcome’s standard deviation is marked Ignore. An input is valued only when every world draws it exactly once, under any candidate. A keyed draw has the same value whatever the action, so it does not matter which candidates read it, and a key that names the action makes several draws. If some worlds never draw it, whether it was drawn would itself be a signal, so the row is Unresolved and says why.
- Variance shares are first order, one input at a time. They are not the Shapley shares of the stochastic semantics and do not sum to one.
- Leverage sweeps multiply each of at most 32 uncertain constants by 4/5, 1/2, 5/4 and 2 in 1000 worlds, then bisect a change of the best actions four times. A factor that would leave the limits of the constant is passed over: a probability stays in [0, 1], an `ar1` persistence strictly between -1 and 1, and a number given to a refined type within its bounds. Every uncertain constant has a row, whose `sweep` says `flips`, `stable` over the factors tried, `skipped` (over the cap or not a constant with multiples), `disagreed` (the 1000 worlds prefer other actions than the run) or `failed` (a scaled run stopped, with its code).
- An X-ray node has a summary only when all candidates and cells agree on its values. It pools distinct draws, not reads, since worlds that loop longer would otherwise weigh more. An edge has a weight only when both ends do and 200 worlds reach both. The weight is held-out explained variance, which is association and not causal effect. A path through arithmetic has no recorded site and stays unweighted.

### Tests

`exact` enumerates at most 65,536 leaves. `always` and `possible` report coverage. `estimate` passes only when its whole 95% interval is inside the band, using 2000 bootstrap replicates. Replay tokens carry the root, seed, world, cell and data digest, and a changed program or snapshot is E-REPLAY.

### Not implemented

- `belief(x | @t)` stops with E-EFFECT.
- Linear inventory operations exist in the VM as a Rust interface. No surface syntax reaches them.
- Snapshots are JSON. The CBOR form in the [host ABI](../spec/HOST_ABI.md) is not decoded.
- Failing worlds are replayed but not shrunk.
- Edge `leverage` is always null. Leverage is reported by source in the run report.
