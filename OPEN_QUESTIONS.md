# Open language design questions [v0-core]

These boundaries are intentional. Each question has a conservative working rule and a test that could justify changing it.

## 1. Linear resources and multi-shot effects [v0-core]

Replaying a closed root creates a fresh hypothetical ledger. It cannot duplicate a real external claim. What if a model must carry a linear queue across an SMC checkpoint? A blanket ban is simple but makes long simulations expensive. Persistent snapshots would need branch-indexed ownership, non-escaping results and a proof that no two resumed ledgers settle into the same parent. Require a preservation argument for split, prune, resample and join before relaxing the ban. Test a queue with partial fills and a dropped sibling. Separately, use-once does not stop two constructor calls from minting the same asset. Should issuance require a unique source token?

## 2. What counts as the same procedure? [v0-core]

Nominal PolicyId plus explicit shadow links makes Newcomb and twins auditable. Extensional equality could wrongly couple unrelated agents with equal code. Nominal equality loses intended linkage across wrappers, approximate simulations and copies at different information states. A table intervention also changes off-path cells, while a single-input intervention can leave an upstream predictor unchanged. Require separate tests for renamed imports, independently declared clones, different views and mutually predicting agents. Keep cyclic linkage and multiple target Act sites outside the first edition. Decide whether a later language needs a declared equivalence relation, a morphism between views or a theory of logical uncertainty. The current semantics capture stipulated links only.

## 3. What information does a public observation reveal? [v0-core]

A hidden propensity may produce a visible outage report. Treating every hidden dependency as hidden would block learning. Unrestricted release would allow a disguised oracle via a degenerate law. Current measurement boundaries are explicit modeling commitments visible in X-ray. Should they require a separate sensor capability and declared observation kernel? Test two models with identical public histories but different latent states for identical candidate actions. Include absence of an event and the fact that a decision site was reached.

## 4. Coupling and statistical identification [v1-solver]

A stable key chooses a joint law across counterfactual worlds. Equal marginals cannot identify that joint law. Alternative couplings can preserve EU and change win rates or individual treatment effects. Should a report require a sensitivity envelope for those quantities? Separately, correlated guesses may share a fitted parameter. Conditional predictive value, causal effect and value of a feasible experiment can rank them differently. Require a declared baseline, intervention cost and estimand before turning information value into advice.

## 5. Random stopping-time filtrations [v2-research]

The event “first successful inspection has happened by t” is observable if inspection results arrive immediately. “Last success before the horizon” generally requires future knowledge. An epoch named by a random Date cannot distinguish them. Should the language generate stopping times only from adapted first-hit folds, or accept certificates of measurability? The latter is more expressive and harder to verify under censoring, missing records and path-dependent clocks. Model the no-hit case as infinity and prove that shifting decisions to the stop does not condition away that mass. Compare bounded unrolling with a certified random-time rule on every finite trace.

## 6. Exact inference across a continuous boundary [v2-research]

When a finite subgraph shares a continuous parent with downstream decisions, integrating its unconditional marginal can destroy both evidence and coupling. Which interface carries sufficient conditional state? Require agreement with full enumeration on discretized parents before permitting elimination. A proof of zero needs a support argument over every parent value, including unseen regions.
