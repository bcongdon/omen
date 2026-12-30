# E-CHECK: a test did not pass

An assertion failed, a required site was never reached, a result was inconclusive, or a
`reject` block did not fail with exactly its stated error. Evidence includes the check ID.

```omn
fn delay() -> Bool { sample("d", Bernoulli(guess(0.25, "rate")), now) }
check exact calibration { assert_eq(probability(delay()), 0.5) }
```

The model gives 0.25 and the check expects 0.5. Find out which is wrong. Here the target
was:

```omn
fn delay() -> Bool { sample("d", Bernoulli(guess(0.25, "rate")), now) }
check exact calibration { assert_eq(probability(delay()), 0.25) }
```

By mode:

- `always`: replay the counterexample world.
- `possible`: a missed witness may only mean too few worlds.
- `estimate`: an interval overlapping the band is inconclusive (W-INCONCLUSIVE).
- `reject`: the block must have that primary error and no other independent one. The
  target must come from name resolution, types or lowering, not E-SYNTAX, a warning or a
  run failure.
- `assert_eq` goes last in `exact` or `always`, and its expected side is a constant.

The check ID is `check:module.name`, or `reject:module.0` for the first reject block.

Traps:

- Copying the computed number into the expected value makes a test that checks nothing.
- Widening a tolerance, loosening a guard or changing the seed until it passes hides the
  failure.
