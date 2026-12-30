# E-BUDGET: a declared limit was exceeded

Worlds, arena memory, candidate tables or exact enumeration went over the limit. Exact
checks default to 65536 leaves per root. The message gives the limit and usage.

```omn
fn rainy_mondays() -> Int {
    let days = weekdays(date("2030-01-01"), date("2030-12-31"), [Mon]);
    fold(days, 0, |n, day| {
        if sample(("rain", day), Bernoulli(guess(0.5, "toy")), day) { n + 1 } else { n }
    })
}
check exact some { probability(rainy_mondays() > 0) > 0 }
```

Each draw doubles the paths. Either check a smaller case that you can verify by hand:

```omn
fn rainy_mondays(end: Date) -> Int {
    let days = weekdays(date("2030-01-01"), end, [Mon]);
    fold(days, 0, |n, day| {
        if sample(("rain", day), Bernoulli(guess(0.5, "toy")), day) { n + 1 } else { n }
    })
}
check exact some { probability(rainy_mondays(date("2030-01-31")) > 0) > 0 }
```

or use `check possible`, `check always` or `check estimate`, which sample.

Traps: a shorter horizon answers a different question. A sampled pass is not a proof.
