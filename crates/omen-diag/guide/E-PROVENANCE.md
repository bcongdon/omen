# E-PROVENANCE: a number has no stated source, or breaks a source contract

Empirical magnitudes need `fact`, `guess`, `preference` or calibrated data, including
inside distributions. Exempt: 0, 1, 2, pi, EULER, unit identities such as `1.Share`, type
indices, definitional conversions, calendar dates and `assert_eq` expected values.

```omn-fragment
fn fee() -> USD { 35.USD }
```

Say honestly where it comes from:

```omn
fn fee() -> USD { guess(35.USD, "remembered, not yet checked") }
```

A contract such as `/ {Fact}` limits the sources a result may depend on, including
through branch conditions and calls:

```omn-fragment
fn rate(high: Bool) -> Prob / {Fact} {
    if high { fact(0.2, "toy schedule") } else { guess(0.1, "my estimate") }
}
```

The `else` value is a Guess. Either cite a real source for it, or widen the contract to
`/ {Fact, Guess}` and let callers see the uncertainty.

`introduces {Fact}` limits only what the body itself adds, so a schedule can accept an
uncertain input while its own numbers stay factual:

```omn
facts "synthetic schedule, revision 1" {
    let low_rate: Prob = 0.05;
    let high_rate: Prob = 0.20;
}
fn rate(high: Bool) -> Prob introduces {Fact} {
    if high { high_rate } else { low_rate }
}
```

The caller's result still carries the sources of `high`. Moving a guessed number into a
module constant or helper does not get past `introduces`. A `facts`, `guesses` or
`preferences` group marks every member, including 0, 1 and 2.

Traps:

- Never invent a citation or relabel a guess as `fact`. The checker cannot tell.
- Do not split a number into exempt pieces such as `2 * 2 * 2` to avoid marking it.
- Restructuring control flow to hide which input chose a value does not remove its source.
