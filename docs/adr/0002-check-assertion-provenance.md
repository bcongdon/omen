# ADR 0002 — Introduced sources and assertion provenance

**Decision for M2 · 2026-12-29.** Replaces the earlier draft’s special treatment of the right operand of equality. This record specifies changes to the Edition 0 baseline. Examples show target syntax.

## Two different promises

A tariff schedule should accept an uncertain input. Its result must still carry uncertainty about that input. Use `introduces` to constrain the sources supplied by the implementation. Keep `/ {Kind}` for callers requiring a bound on the entire returned value.

~~~omn
facts "tariff schedule A/B, revision 1" {
    let building_rate: Prob = 0.05;
    let online_rate: Prob = 0.20;
}
fn tariff_rate(p: Phase) -> Prob introduces {Fact} {
    if p == Building { building_rate } else { online_rate }
}
~~~

The caller can write `tariff_rate(p)`. For input provenance p and availability t, the result carries p ∪ {building_rate, online_rate} and the join of t and both schedule epochs. Caller control dependencies also flow to the selected result. If p depends on a Guess, the call passes `introduces {Fact}` and the result fails a total Fact contract. Moving a guessed rate to a module constant or helper must still break the introduction contract.

## Checker contract

Append optional `introduces {Kind, …}` after the return type and its optional total contract, before `needs`. An omitted introduction bound is inferred. An empty list forbids new non-Math sources. The two bounds can coexist.

Infer a reusable summary per definition before optimization:

- **Result transfer** maps symbolic parameter grades and control context to field-sensitive result dependencies and epochs. Include control, tag and lookup dependencies. Instantiate at the call with the actual input grades. Apply any total contract to the instantiated result, including caller control. A helper cannot remove a source by selecting between two constant calls.
- **Introductions I** are the syntactic union of source IDs introduced or referenced by the body, including globals, captured bindings, policy choices, data reads, fit evidence, guards and transitive callee introductions. Take the union over both arms before dead-code elimination. A formal input contributes its grade to result transfer when used and contributes no introductions just by being read. At a call inside the body include introductions from argument expressions as well as the callee. For a callback use its introduction summary as a parameter and discharge the bound at specialization. Reject an unresolved bound.
- Check `kinds(I) ⊆ allowed` independently of effects, units and availability. Never compute I by subtracting input IDs from output IDs. If the caller passes the very Guess also read from a global, subtraction would hide a violation. Attach the offending ID, definition, use path and contract span to E-PROVENANCE. A bound on sources alone gives no promise of purity.

## Grouped declarations

Add a module item `facts "citation" { let …; … }`, with analogous `guesses "rationale"` and `preferences "rationale"`. Require nonblank metadata and one or more named unrestricted closed initializers. For M2 allow literal data, unit quantities, arithmetic and structural constructors only. No arbitrary blocks, imports, data reads, effects, hidden captures, nested markings or calls to user functions. A group assigns each named declaration a distinct stable source ID under a common citation or rationale. A structured declaration retains field paths for evidence. Resolve names in ordinary module scope, reject duplicates and preserve the group span for X-ray. Retain inline constructors and evidence validation for fitted and external inputs.

A declaration marks its whole value, including 0, 1 and 2. Group all game payoffs under a rule citation, including mutual defection worth 1. Outside declarations retain existing mathematical conveniences for ordinary arithmetic. Numeric magnitude alone cannot distinguish an identity from an assumption. The compiler can enforce declared boundaries and trace unsupported magnitudes. It cannot certify that the citation or model is true.

## Terminal test constants

Use an explicit built-in assertion. Ordinary equality has identical provenance rules in either order, including inside tests. Explicitly marked existing comparisons remain legal.

~~~omn
check exact waiting { assert_eq(waiting_value(), 3) }
check exact predictive { assert_eq(mean(posterior()), 5 / 9) }
check exact shape { assert_eq(posterior(), Beta(5, 4)) }
check estimate persistence { within(correlation(x, y), 0.25, 0.02) }
~~~

1. Resolve the built-in by identity. Accept `assert_eq` only as the final assertion of exact or always, including the assertion position of terminal `when` in always. Treat the target and nonnegative tolerance of terminal estimate `within` as expected payloads too. Ordinary predicates stay legal. No assertion privilege in possible, reject, guards, let bindings, statistics, model definitions or user functions.
2. Typecheck the actual expression normally. Check its expected payload in a separate closed constant evaluator. Admit literals, arithmetic and recursively closed first-order data or law constructors with a declared canonical representation, pure validation and structural equality. Resolve constructors by type and compiler metadata. No family-name whitelist, general function calls, variables, free data or sampling. Distribution equality compares canonical descriptors, without trying to prove equality of arbitrary measures.
3. Preserve dimensions, refinements and [numeric domains](0003-policy-linkage-conditional-act-and-search.md#numeric-domains). Reject invalid constructors and division by zero. No implicit floating tolerance. For an explicitly marked existing `within` target or tolerance retain normal expression checking. Never grant exemptions to subexpressions of an ineligible payload.
4. Lower to a check instruction with a typed constant, operator and source span. It has no reusable Boolean result. Hash the payload into check and replay identity. Emit actual and expected on failure. Keep expected constants out of world generation, provenance ledgers and leverage. Preserve the actual side’s dependencies, reach and support checks.

## Migration and canaries

- [Core L83–102](../spec/CORE_CALCULUS.md#units-refinements-and-standing-v0-core) gains both summaries and group expansion. [Grammar L10–17 and L50–53](../spec/GRAMMAR.md) gains groups, bounds and terminal built-ins. [Diagnostics L14, L125–140](../spec/DIAGNOSTICS.md#campaign-semantics-v0-core) specifies payload isolation. [Exact mode L17](../spec/STOCHASTIC_SEMANTICS.md) uses the same canonical domain on both sides.
- In [05 L19, L22](../../tests/decision-theory/05_clairvoyance_and_real_options.omn) wrap each difference and 3 in `assert_eq`. In [06 L9, L11](../../tests/decision-theory/06_bayesian_update.omn) use the two posterior checks above. In [the power contract](../../tests/corpus/power_contract_composed.omn) remove the caller’s phase split after changing the schedule contract.
- Reject `assert_eq(mean(Beta(5,4)), 5/9)` for unmarked actual inputs. Reject `assert_eq(x, helper(3))` as a nonconstant payload. Reject a Days expectation for USD with E-UNIT and an invalid Beta shape with E-REFINEMENT. A second canonical law constructor must work without checker changes. Verify that a global Guess also passed as an argument still fails `introduces {Fact}`.
