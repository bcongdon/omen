# W-VACUOUS-CHECK: the check never tested anything

The required site was never reached, or no trial had positive weight. The test cannot
pass, and E-CHECK follows.

```omn
fn late() -> Bool { sample("late", Bernoulli(0), now) }
fn fee() -> USD { fact(25.USD, "fee table") }
check always charged { when(late(), fee() > 0.USD) }
```

The guard is never true. Find out why: here the rate is zero. With a real rate:

```omn
fn late() -> Bool { sample("late", Bernoulli(guess(0.1, "rate")), now) }
fn fee() -> USD { fact(25.USD, "fee table") }
check always charged { when(late(), fee() > 0.USD) }
```

Also look for contradictory guards, an `observe` that removes every world, a stratum
where the path cannot occur, and too few worlds for a rare guard.

A visited predicate that is false is a failure, not vacuity.

Traps:

- Removing `when` makes it pass by asserting nothing about the case you cared about.
- Changing an input only to reach the branch tests a different model.
