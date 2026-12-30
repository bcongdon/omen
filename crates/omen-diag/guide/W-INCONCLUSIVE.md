# W-INCONCLUSIVE: the evidence cannot decide

The 95% interval overlaps the edge of the target band, a `possible` event was not
sampled, a comparison is unsupported, or a fit is too sparse. Inconclusive tests exit
nonzero.

```omn
fn hit() -> Bool { sample("h", Bernoulli(guess(0.5, "rate")), now) }
check estimate share { within(probability(hit()), fact(0.5, "target"), fact(0.001, "tolerance")) }
```

10000 worlds cannot resolve +/- 0.001. Read the reported estimate and interval, then:

- Raise `--worlds`, or
- use `check exact` when the model is finite:

```omn
fn hit() -> Bool { sample("h", Bernoulli(guess(0.5, "rate")), now) }
check exact share { assert_eq(probability(hit()), 0.5) }
```

For `monotone_increasing`, dependent data with no valid resampling unit also lands here.

Traps:

- Not inconclusive does not mean false: a sampled zero is never a proof of impossibility.
- Widening the tolerance until it passes changes the claim.
- Trying seeds until one passes is selection, not evidence.
