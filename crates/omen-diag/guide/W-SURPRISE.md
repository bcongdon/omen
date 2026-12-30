# W-SURPRISE: the model finds the evidence very unlikely

The estimated probability of the discrete evidence is below 0.001. The posterior is still
computed, but the model that produced it may be wrong. Raw continuous densities are not
compared with this cutoff.

```omn
fn state() -> Bool {
    let u = sample("u", Uniform01(), latent);
    let _ = observe(u < guess(0.0001, "chance of the logged event"));
    u < guess(0.00005, "subcase")
}
report r = probability(state());
```

Inspect:

- The likelihood: inverted condition, wrong unit, swapped parameters (`Normal` takes
  variance, `Gamma` takes rate).
- The prior: is it far narrower than your real uncertainty?
- The log: duplicated, mislabeled or out of scope records.
- Calibration against data that was not used in the fit.

Sometimes rare things happen. If the inputs hold up, keep the warning and report it.

Traps: deleting the surprising record, or widening the prior until the warning goes away,
fits the model to the answer. If you revise it, say why.
