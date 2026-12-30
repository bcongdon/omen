# W-LOW-ESS: few worlds carry the weight

Effective sample size `(sum w)^2 / sum w^2` fell below max(20, 0.1 N). The estimate rests
on a few worlds, so it can be far off and its error bar too narrow.

```omn
fn rare() -> Bool {
    let x = sample("x", Uniform01(), latent);
    let _ = observe(x < guess(0.001, "rare evidence"));
    x < guess(0.0005, "rare outcome")
}
report r = probability(rare());
```

Look at N, ESS, the stage and the support fraction in the diagnostic. Then:

- Raise `--worlds`.
- Use a conjugate `update` in place of observing record by record, where it applies.
- Check `check exact` on a small finite version against the sampled result.
- Inspect whether the data really conflicts with the model.

Traps:

- Removing or softening `observe` raises ESS by discarding evidence.
- Trying seeds until the warning stops picks a lucky run.
- More worlds do not help if the model gives the evidence no support (E-SUPPORT).
