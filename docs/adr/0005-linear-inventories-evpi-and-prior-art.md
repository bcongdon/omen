# ADR 0005 — Linear inventories, value of information and prior art

**Decision for M2 and M3 · 2026-12-29.** M2 fixes the ownership and analysis interfaces and implements exact finite information value. M3 adds regression estimates and constrained credal sets. This record narrows the conservation claim in [core calculus](../spec/CORE_CALCULUS.md#resources-and-resumption-v0-core) and advances part of the [analysis roadmap](../spec/STOCHASTIC_SEMANTICS.md).

## M2 — Single disposition of assets

An immutable portfolio library can conserve both lots and cash by validating its transitions. A client can nevertheless reuse yesterday’s portfolio after selling from it. Linear ownership rules out that stale-state reuse on a realized path. Keep the type discipline where it helps and give quantitative accounting its own enforcement mechanism.

**Issuance.** Snapshot hooks decode unrestricted *descriptions*. At the closed world root, a trusted inventory operation validates unique (ledger, asset, lot) IDs and materializes the opening inventory once. Index issuance by the particular hypothetical execution and snapshot identity. Two different aliases for a hook must not authorize two issuances. Reject duplicates or inconsistent opening quantities with E-DATA. No ordinary function can mint lots from unrestricted descriptions, reissue after a sale or invoke the root operation. Return all residual inventory to the world boundary or consume tokens through explicit checked dispositions.

**Encapsulation.** Only the defining module may construct or destructure a linear record. A generic linear record guarantees single use only. Protected inventory tokens add a trusted, audited interface with no public mint or unchecked destroy operation, including in model code in the entry module. A private constructor alone cannot prevent a buggy exported factory. Keep first-order products, sums, lists and folds with linear contents. No closure captures of live resources, implicit cloning, arbitrary projection of owned subtrees or linear values in snapshots, policy tables or report payloads. Defer general affine APIs and consuming closures. Preserve equal residual contexts across branches. Replaying a closed root constructs a fresh hypothetical ledger. Never clone a live inventory for resampling.

**Observation without consumption.** Make `peek(lot)` a compiler intrinsic on a live place. Return a fresh unrestricted metadata record containing only declared readable fields such as basis, shares and acquisition date. A direct field read `lot.basis` on such a place elaborates to the corresponding projection. No references, addresses, nested tokens or authority escape.

~~~text
Δ(x) = linear Lot    f ∈ readable(Lot)    field(f) unrestricted
──────────────────────────────────────────────────────────────
Γ;Δ ⊢ x.f : field(f)[field grade ⊔ selection grade ⊔ pc] ! ∅ ▷ Δ
~~~

The grade includes the owning value’s relevant dependencies and collection selection. Reject a read after move with E-LINEAR. Metadata remains usable after consumption but cannot authorize a transfer. `peek(lots)` on a live list returns ordered metadata with length and selection grades. A trusted `sort_by(lots, key)` consumes the list once and returns a permutation of the same tokens. Evaluate a pure key on metadata, use stable lot ID as a deterministic tiebreaker, and propagate key dependencies into order. Selection by ID consumes the inventory and returns the chosen token plus the remainder, or the intact inventory on a miss. No alias remains in either case. This permits FIFO and highest-basis-first selection without exposing borrows.

**Quantities.** Checked split consumes one token and issues distinct child IDs within its lineage. Require positive integral quantities in the declared smallest asset unit and exact sum to the parent. Allocate basis in integer currency subunits with a documented deterministic residual, for example floor the first proportional amount and assign the remainder to the second. Merge consumes disjoint compatible tokens with matching asset, basis unit and tax attributes. Preserve lineage and both totals. Reject invalid domains with E-REFINEMENT, duplicate consumption with E-LINEAR and overflow with E-NUMERIC. Reconcile opening positions plus authorized inflows against closing positions and dispositions per asset. Abort a violating world’s entire estimate.

Selling a linear lot for an unrestricted USD number enforces **one disposition of the lot**. It does not stop `net + net`. Only claim cash conservation when the same checked ledger posts the cash, fees, taxes and counterpart legs and verifies its closing balances. M2 makes no such claim for the power contract example.

**Canaries.** In [07](../../tests/decision-theory/07_linear_conservation_and_coupling.omn) retain a generic double-use failure. Add protected inventory cases separately. Read basis twice and sell once successfully. Reject a second sale, a post-sale peek, a dropped branch, duplicate alias issuance and an unauthorized constructor. Reject split(100) → (100,100) even though multiplicity alone passes. Split 3 shares with basis 10 into 1 and 2, observe basis 3 and 7, then merge. Verify sorting and replay preserve every live ID exactly once per execution.

## M2 — Explicit uncertainty

A scalar `guess(75.USD, "grid interconnection fee")` is a point. Allow a marked uncertainty declaration to name a distribution directly.

~~~omn
let grid_fee = guess(uniform(50.USD, 120.USD), "hard bounds on interconnection cost");
let fee = guess(lognormal90(5.USD, 20.USD), "central 90% interval for fees");
~~~

These module declarations register immutable **descriptors**. Referencing the named scalar inside a world elaborates to a memoized Believe draw keyed by qualified declaration ID. Infer the effect at reads. Do not sample at module load or on each use. Reuse the same latent value across dates and paired alternatives. Distinct declarations have distinct keys. Preserve the Guess ID, units, law and rationale. The draw is hidden under [ADR 0004](0004-bitemporal-epochs-and-measurements.md). It is no free input to a policy.

Require matching units and ordered bounds l < h. Uniform has continuous support on the stated interval. For lognormal90 require 0 < l < h. In the declared unit use log-location (ln l + ln h)/2 and log-scale (ln h − ln l)/(2 Φ⁻¹(0.95)). Thus l and h are the fifth and ninety-fifth percentiles. The distribution has positive, unbounded support. Both constructors require simulation. A bare range supplies no prior. Scalar guesses support stress tests over explicitly supplied alternatives. Their information value is unidentified, never silently zero.

## M2 — Exact finite EVPI

Implement a finite reference calculation before regression. Require common-weight EU, finite rational support, a common legal action menu at each public history H and an upstream pre-action signal X independent of the chosen intervention in the structural sense. X may be statistically correlated with payoffs and other inputs. Compute per declared scenario or under an explicit prior. An analyst’s per-scenario diagnostics do not give the agent access to a hidden scenario.

For each stratum enumerate joint worlds once. Retain normalized weights w, public H, signal X and paired utility Yₐ for each feasible action. Validate [oracle obligations](0003-policy-linkage-conditional-act-and-search.md#symbolic-oracle-obligations). Accumulate rational weighted utility totals as follows.

~~~text
B(h,a)   = Σ worlds with H=h       w Yₐ
I(h,x,a) = Σ worlds with H=h,X=x   w Yₐ
value    = Σh,x maxₐ I(h,x,a) − Σh maxₐ B(h,a)
~~~

The totals already include group probability. Drop empty cells. When actions are coupled across histories by a restricted policy family, compare legal baseline and enriched policy menus directly. Never maximize pointwise over unavailable rules. Require the enriched menu to include the baseline for a nonnegative information-value claim. Learning X alone yields partial EVPI, also called EVPPI. Learning every uncertain input gives full EVPI. Waiting can also change payoffs and available actions, so label that comparison separately.

In [05](../../tests/decision-theory/05_clairvoyance_and_real_options.omn), baseline value is 1, informed value is 4 and perfect information is worth 3. A signal determined by H must add zero. Joint enumeration must retain correlated inputs. Exclude post-action signals, candidate-dependent view laws, incompatible EDT weights, unsupported censoring and robust joint objectives from this shortcut. Report the reason an estimate is unavailable. Do not silently substitute a sampled approximation for an exact request.

## M3 — One simulation bank and credal constraints

**Cross-fitted estimation.** Preserve an analysis interface in M2 with world and independent replicate IDs, ancestry, weights, stratum, public history, input groups, policy IDs, utility units and paired outcomes. M3 can reuse one forward simulation bank for many fits. Keep this internal data outside the public report by default.

Split by independent world or common ancestry. Fit conditional expected utility for each feasible action on H and separately on (H,X) using training folds only. Select actions from those fits. On held-out rows compute the weighted paired difference in realized utility of the two chosen actions. Retain the conditional-maximum plug-in estimate as a separate diagnostic. The held-out difference estimates the gain from the learned policies. It is not an unbiased estimator of optimal EVPI. Report uncertainty with cluster resampling and refitting, effective support and instability. Preserve negative estimates. Never shuffle correlated inputs independently or promote sparse estimates to confident rankings. Label preference sweeps separately from researchable uncertainty. Defer general Shapley allocation.

**Credal sets.** M2 EAdmissible uses the entire closed simplex over joint unweighted cells. Allow ties on faces and report dominance separately. In M3 add a named descriptor `credal C(S) { … }` with finite conjunctions of rational affine bounds on weights indexed by complete joint cells. Pass it explicitly as `EAdmissible(C)`. Validate cell coverage, coefficient domains and nonempty intersection with w ≥ 0, Σw = 1 before ranking. Retain constraint sources. For each candidate π test simultaneous feasibility of those bounds and w·(uπ−uβ) ≥ 0 for every β. Preserve a feasible witness where available. Never give each rival its own witness. In [04](../../tests/decision-theory/04_ellsberg_knightian.omn) the full simplex admits all three actions. Restricting BlackRich mass to [3/5,4/5] admits only Black. Contradictory bounds fail validation. Sampled estimates near a feasibility boundary stay inconclusive.

## Prior art and design consequences

| Work | Consequence for Omen |
|---|---|
| [Imp, Liell-Cock and Staton](https://arxiv.org/abs/2607.20801) | Named epistemic sources have semantics for sharing and inference. Keep axis identity, probability constraints and citation provenance distinct. |
| [Granule and graded information flow](https://arxiv.org/abs/2309.04324) and [Dependency Core Calculus](https://flint.cs.yale.edu/cs428/doc/abadi99core.pdf) | Separate integrity, availability and use counts. Treat control dependencies and explicit disclosure as proof obligations. |
| [λC and counterfactual generative models](https://proceedings.mlr.press/v139/tavares21a.html) | Specify which structural equations change and which exogenous draws stay shared before implementing replay. |
| [ProbFX](https://github.com/min-nguyen/prob-fx-2) | Distinguish programmable inference through handlers from the closed interpreters and population reductions shipped here. |
| [DTProbLog](https://web.cs.ucla.edu/~guyvdb/papers/VdBAAAI10.pdf) and [Dice](https://web.cs.ucla.edu/~guyvdb/papers/HoltzenOOPSLA20.pdf) | Tied choices precede nominal policy linkage. An exact compiler must preserve shared variables and observation weights. Compare future circuit results to finite enumeration. |
| [PyCID](https://github.com/causalincentives/pycid) | Keep causal and informational edges distinct. Changing what an agent knows and changing what it controls are separate experiments. |
| [Analytica on information value](https://analytica.com/blog/efficient-estimation-of-the-expected-value-of-information-evi-using-monte-c/) and [Strong, Oakley and Brennan](https://pubmed.ncbi.nlm.nih.gov/24246566/) | Compare decision gains against the same baseline and expose limitations of regression on one sample bank. |
| [Move resource safety](https://arxiv.org/abs/2004.05106) | Encapsulate creation and destruction. Prove or check quantitative split and settlement invariants separately from single use. |

The design contribution is how these boundaries compose and how the compiler makes them inspectable. The precedents do not establish Omen’s soundness. The obligations and canaries above remain necessary.
