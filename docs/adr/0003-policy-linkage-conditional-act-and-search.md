# ADR 0003 — Policy linkage, conditional action and search

**Decision for M2 · 2026-12-29.** Refines [ADR 0001](0001-decision-theories-and-extensibility.md) and supersedes the unconditional Act, cycle and EDT rules in [stochastic semantics L27–39](../spec/STOCHASTIC_SEMANTICS.md#interventions-and-optimization-v0-core). The descriptors stay built in. M2 has typed capability and effect rows, scoped graph interpreters and population reducers. Closed-root replay needs no user-visible continuation or general resumption API.

## What a linked policy means

A policy symbol has a nominal PolicyId, a natural structural cell N(P,v,U) and a candidate interface π(v). A shadow queries the same procedure at an explicit hypothetical input. Equal source text, historical correlation and identical outputs do not create links. Imports preserve nominal identity. No operation inspects code, proves program equivalence or solves a game between independent strategic agents.

| Example | Representable assumption | Limit |
|---|---|---|
| Negotiation | A buyer queries the seller’s response at specified offers and uses those answers in its own fixed algorithm. | Arbitrary inspection of the seller’s implementation is outside the language. |
| Two traders | A copy runs the linked strategy on its own inputs. Model execution noise separately. | A sibling read introduces no second optimizing Act. Mutual instantaneous dependence needs a fixed point. |
| Credit | A lender predicts repayment at the hypothetical funded view. Its decision determines whether repayment is reached. | Use a linked read only if the predictor actually tracks that procedure. A credit score from historical data is ordinarily a separate causal model. |

For credit, distinguish changing the procedure **before** underwriting from deciding whether to repay **after** approval. Only the first experiment regenerates the lender’s prediction under a replacement procedure. In the second, approval is fixed evidence. A linkage declaration is an assumption visible in X-ray, never an empirical discovery.

The following is a target fragment with a declared binary sensor and a Unit view meaning “funded”. Assume `payoff` returns utility and `approval` emits a public Bool based on the hypothetical repayment answer.

~~~omn
let predicted = shadow(Repay, ());
let funded = measure(approval, "underwriting", predicted, application_day);
if funded {
    payoff(decide @ due_day Repay(()))
} else { no_loan_value }
~~~

Require application_day ≤ due_day. The shadow reads the hypothesized procedure on a known input. It has no access to a future realized repayment event. Reading the latter at application time would violate the physical cut. The sensor may model an independent prediction error. Under FDT a procedure change can change funding. Under CDT a change to the later Act cannot.

## Rows and graph construction

1. HIR assigns stable policy and site identities before inlining. Natural bodies may use explicit exogenous draws and immutable inputs. Prohibit recursive cells and nested Act or Shadow in natural bodies in M2. Memoize natural reads by world, policy and canonical view. A shared exogenous cause across views must have the same compatible key.
2. Type `shadow(P,v)` with row `E(v) ∪ {Link<P>} ∪ E(N_P)`. Preserve natural sources conservatively, include the view’s dependencies and tag the read with P. It is hidden until explicitly released by an authorized [measurement](0004-bitemporal-epochs-and-measurements.md). A helper inherits the row. No moving or caching linked reads across comparison environments.
3. Act adds `Decide<P>`, its view and guard effects and the natural summary conservatively. Track invocation multiplicity separately from the set-valued row. Compare binds Decide and any matching Link over the entire suspended root. An explicit `natural(P,e)` may bind Link alone to N, with no target Act under that binder. Reject other escaping links with E-EFFECT. Keep residual rows and provenance.
4. Build the table or selected candidate function **before** evaluating the world. Give each Act and Shadow an edge from its procedure node. Never draw an edge from the realized Act back to a predictor. Verify the instantiated value graph including argument, control, observation and linkage edges after expanding summaries. The following two cases must differ.

~~~text
π → shadow(P, Full) → sensor → V → Act(P,V)     legal
V → shadow(P, V) → sensor → V                   E-CYCLE
~~~

The first reads a fixed hypothetical cell. The second needs the very value it is computing. Reject unresolved self-dependence. Preserve these distinctions through specialization, common-subexpression elimination and X-ray extraction. Bounded sequential state threads forward by step.

## Conditional Act

For single-decision Compare require one distinguished target occurrence, reached **at most once per world**. In M2 accept a guarded site with a statically identifiable guard. Analyze inlined call occurrences. Sequential composition adds upper counts, alternatives take their maximum and a bounded loop multiplies by its bound. Reject an unknown or greater-than-one bound with E-POLICY. Normalize mutually exclusive occurrences only if their identity, epoch and view type admit one equivalent guarded site. Check guard availability and the view at the decision epoch.

Record a tagged union `Skipped | Reached(view,action)`. A skipped world still has an outcome and weight. Never invent a dummy action. Track reach mass and coverage separately from the outcome denominator. A zero-reach candidate can be meaningful under FDT. Report it, retain its outcomes and fail any check that explicitly requires action coverage.

| Theory | Interpretation |
|---|---|
| CDT | Shadows read N. Replace the reached Act alone by π(V). A skipped world keeps its natural trajectory. |
| EDT | All reads use N. Condition only in reached view strata using the natural masses below. |
| FDT | Replace P by π before any read. Recompute shadows, signals, reach, views and outcomes for each candidate. Off-path cells can matter through predictors. |

FDT here means a stipulated functional dependency. It can compare whole procedures ex ante. It does not infer which other computations logically follow from an agent’s reasoning.

## Updateful EDT

Fix one scenario and the same factual evidence for all candidates. Let R denote natural reach, V the reached view, A the natural action and Y the outcome. Use the following mixture, omitting zero-mass terms.

~~~text
Qπ = Pr(¬R) Law(Y | ¬R)
   + Σv Pr(R,V=v) Law(Y | R,V=v,A=π(v)).
~~~

With normalized natural weights, keep skipped weights unchanged. Within each reached view retain matching action rows and multiply their weights by the ratio of total view mass to matching mass. Apply EU or CVaR after reassembly. This is updateful, ex-post EDT. An ex-ante conditioning event on a whole policy could change the probability of seeing a view or reaching the decision. That is a different theory.

Require positive conditional support for the requested action at every positive-mass reached view. For an exhaustive menu this entails full natural action support **conditional on reaching each view**. A noisy predictor cannot repair a deterministic natural policy. Exact zero makes that candidate unidentified (E-SUPPORT). Missing sampled matches give unresolved support, with W-INCONCLUSIVE, and no certified best over the full menu. Never assign a score of zero or silently drop candidates. Do not condition on downstream evidence as though it preceded the action.

**Canaries.** A perfect transparent predictor makes Full equivalent to N(P,Full,U)=One. When Full has positive mass, prescribing Two there lacks EDT support even though the graph is acyclic. Repeat with independent predictor error and a full-support natural cell, then with deterministic N. Only the middle case yields every conditional action. In Hitchhiker query the City cell before deciding on a ride. In Mugging query the asked cell even in unasked worlds. Give half the worlds an unasked payoff of 10 and the other half a reached conditional payoff of 4. EDT must return 7 regardless of a candidate’s unused cell. Check that correlation with an unasked latent variable survives intact. FDT can change those payoffs through genuine shadow links.

## Candidate search and plans

Keep intervention, scoring and search as independent MIR descriptors. Candidate identity includes the declaration, canonical parameter tuple and stable enumeration order. Preserve ties. Store the menu and parameters in replay metadata and keep candidate identity out of exogenous draw addresses.

- `Tables(V,A)` enumerates deterministic functions in declared order. The 4096 limit belongs to this search strategy. An oversized table search fails explicitly and can be replaced by a declared grid.
- `Grid(θ, πθ)` lists a finite ordered set of distinct, typed parameter records. A pure total candidate maps a public view to an action. For example, evaluate thresholds in USD/Share paired with sale fractions in Prob, or a grid of exposure multipliers. Views and actions may be continuous. Parameters are fixed before world execution, subject to source, unit and information checks. A candidate cannot access the hidden generator, scenario tag or other worlds. Report “best among supplied candidates.” Sampled selection should use independent held-out evaluation for performance claims.
- `Plan(θ, step, horizon)` compares precommitted contingent rules by forward replay. A bounded fold passes public history and plan state to the selected rule at each date. Apply the resulting action to the structural world transition, keeping hidden state outside the rule. Check the guard, state and inputs at **each** cut. These are ordinary rule applications within one selected plan, with no repeated target Act. M2 supports causal evaluation of such plans. It does not supply backward induction, sequential EDT or unrestricted multi-agent FDT. Reject unsupported combinations with E-POLICY. EDT in M2 needs finite reachable views and discrete supported actions.

## Symbolic oracle obligations

A helper exports a list of obligations containing reveal site, operand graph over formal inputs and captures, control dependencies, referenced policies and a target placeholder. Instantiate through aliases, arguments, branches, folds and imported summaries. At Compare, inspect the graph **before** adding the reveal edge. Require the signal to be intervention-invariant upstream information. Compute a conservative dependency summary over both arms, including call reach, observation weights and the selection of which signal to reveal. Reject direct or transitive dependence on the target action, including through guards and measurements. For FDT also reject descendants of the rewritten procedure, including shadow-derived signals. An independent future draw can be revealed in a labeled benchmark. Incomparable or opaque dependencies do not constitute proof. Reject unresolved obligations with E-CLAIRVOYANCE. Retain W-ORACLE on every dependent result. Test a helper revealing demand and the same helper applied to post-sale proceeds.

## Unweighted axes

Use one `Scenario<S>` row family with nominal axis IDs. Mark competing mechanisms as such in metadata. `scenario(S)`, `by_scenario` and `Scenario<S>` are the only spellings. The earlier `model(M)`, `by_model` and `Model<M>` are removed, and using one is E-NAME with a pointer to its replacement. Distinct declarations remain distinct even when their enum shapes coincide. Cartesian enumeration creates unweighted cells. It implies no probability distribution or independence. Require stratification, an explicit marked prior or a robust rule. An open axis is E-SCENARIO. [ADR 0005](0005-linear-inventories-evpi-and-prior-art.md) stages credal constraints.

## Numeric domains

Use `Rat` for finite exact rational computations and `Real` for finite binary64 simulation. Retain literal lexemes through HIR. Parse decimals as integer over a power of ten for Rat, reduce by gcd and keep the denominator positive. Carry the scalar domain through quantities, probabilities, simplexes and distribution parameters. Use exact comparison and normalization for Rat. Keep documented numerical tolerances confined to Real. Resource exhaustion is E-BUDGET, never a floating fallback.

Unannotated rational-capable arithmetic specializes to the enclosing exact or simulation domain. An explicit Real annotation fixes binary64 even inside a helper. No implicit Real-to-Rat conversion. Require an explicit approximation boundary when mixing a fixed Rat value into Real arithmetic. Reject unsupported exact paths with E-TYPE and show the first incompatible operation. Use domain-polymorphic signatures or Rat for the existing exact payoffs currently annotated Real in games 02–05. Exact Ellsberg must preserve the boundary tie at 1/3. A sampled near-tie warrants uncertainty reporting, never an exact equality claim.
