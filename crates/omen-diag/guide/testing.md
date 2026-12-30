# testing

`omen check` runs the full static checker on every root without sampling. `omen test` runs
the checks. Defaults: as-of 2030-01-01, seed 0, 10000 worlds, data from `provide`
fixtures only unless a snapshot is passed.

- `check exact id { b }`: b holds on every supported branch, by exhaustive or analytic
  reduction (default limit 65536 leaves).
- `check always id { b }`: at least one eligible trial and no counterexample. A sampled
  pass is empirical, not a proof.
- `check possible id { b }`: some eligible world makes b true. A miss is inconclusive
  unless the search was exhaustive.
- `check estimate id { within(stat, target, tol) }`: passes if the whole 95% interval is
  inside target +/- tol, fails if disjoint, otherwise inconclusive.
- `assert_eq(actual, expected)`: last assertion of `exact` or `always` (also inside a
  final `when` in `always`). `expected` is a closed constant such as `5 / 9` or
  `Beta(5, 4)` and needs no source mark. No calls or variables there.

```omn
fn delay() -> Bool { sample("d", Bernoulli(guess(0.25, "rate")), now) }
fn cost() -> USD {
    if delay() { fact(40.USD, "fee table") } else { 0.USD }
}
check exact rate { assert_eq(probability(delay()), 0.25) }
check always charged { when(delay(), cost() > 0.USD) }
check possible free { cost() == 0.USD }
check estimate mean_cost {
    within(expected(cost()), fact(10.USD, "derived"), fact(1.USD, "tolerance"))
}
```

`when(guard, a)` counts only worlds where the guard is true. No eligible world gives
W-VACUOUS-CHECK and E-CHECK. Every stratum and scenario must pass. Inconclusive exits
nonzero. Zero-weight worlds do not count. A sampled zero is never a proof.

`correlation(x, y)` is Pearson on matched worlds. `monotone_increasing(grid, |p| ...)`
needs two or more increasing grid points and every adjacent paired difference nonnegative.

`reject "E-..." { expr }` checks one block in isolation and requires exactly that primary
error, with no other independent error and no execution. The target must be an error from
name resolution, types or lowering: not E-SYNTAX, not a warning, not a run or request
failure (E-CHECK).

```omn
unit Share;
linear struct Lot { shares: Share }
fn close(l: Lot) -> Share {
    let Lot { shares } = l;
    shares
}
reject "E-LINEAR" {
    let l = Lot { shares: 1.Share };
    close(l) + close(l)
}
```

Root IDs are `report:module.name`, `check:module.name` and `reject:module.0` (counted
from zero in file order).

Replay a failure with the original snapshot: `omen test m.omn --replay om0_...`.
Tokens reveal model structure, so treat them as sensitive. Keep fixtures synthetic.
