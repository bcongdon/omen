# ADR 0013: Information value under `CVaR` and `MinimaxRegret`

**Decision for M5A · 2026-12-30.** Extends the ranking evidence of [ADR 0007](0007-m3-runtime-contracts.md#ranking-and-its-evidence), which covered `EU` alone.

Models that rank by the worst outcomes or by regret had no EVPI, so they could not say what to learn first. Both rules act on whole plans, not on single worlds, so the EU formula does not carry over.

## One definition

An informed plan `δ` chooses a candidate from the input `X` before acting. The value of `X` is

~~~text
EVPI(X) = R(best informed plan) - R(best plan without X)
~~~

where `R` is the criterion of the ranking applied to **the outcome law of the whole plan**, seen from before `X` is known. Under EU this is the old formula. A plan that ignores `X` is an informed plan, so the value cannot be negative.

The rejected alternative applies `R` after `X` is known and averages. For a risk measure that is a different preference: it can say that free information hurts, and it would rank an input by a number the ranking itself never uses.

## CVaR

`CVaR(α)` of a law is `max over t of t - E[max(t - Y, 0)] / α`. For a fixed `t` the best plan takes, for each value of `X`, the candidate with the least expected shortfall below `t`. A search over `t` is therefore a search over plans. At most 64 thresholds are tried, half of them in the lowest `2α` of outcomes. The chosen plan is then valued by its real tail, not by the threshold.

A value of zero is common and true: when the worst worlds are bad whatever is chosen, or the best candidate for them is the same for every `X`, learning `X` does not help the tail.

## MinimaxRegret

Regret in scenario `s` is measured against the best **single candidate without `X`** in `s`, as in the ranking. An informed plan may do better than that yardstick, so its largest regret can be negative.

The yardstick must not know `X`. If it did, both sides would be measured against something that improves with information, and the value of learning could be negative.

Both sides may mix plans by chance. Without this an input that means nothing would have value as a coin: hedging between two candidates can halve the largest regret, and any continuous input can be used to hedge. The uninformed side is therefore the best mixture of candidates. **The ranking still picks one candidate**, so its score can be above the uninformed value used here. The two agree when one candidate is best alone.

The mixtures are matrix games, solved by a small simplex method that adds the best answer to the hardest scenario weights until none helps.

An input must have the same values in every scenario to be one input. If its draw depends on the scenario, the row says so and gives no value.

## Estimation

Unchanged from EU: values of `X` go to at most 32 bins, plans are chosen on four fifths of the worlds and valued on the rest, and 200 bootstrap replicates refit everything. For `CVaR` the held-out outcomes of all folds are pooled before the tail is taken, since the mean of five tails is not the tail. The estimate is honest about noise, so an input worth nothing comes out near zero on either side. A negative estimate is error and stays visible.

`Maximin` and `EAdmissible` still have no information value. `EAdmissible` has no score to improve. `Maximin` has the same definition as regret with a yardstick of zero and is left until a model needs it. EDT conditions on the act, so its worlds are not paired.
