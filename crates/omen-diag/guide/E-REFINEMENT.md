# E-REFINEMENT: a predicate is false or unproved

A value must satisfy a constraint, such as `Prob` in 0..1, `|rho| < 1` for `ar1`, or a
`Simplex` summing to one. The diagnostic gives the known interval and the missing premise.

```omn-fragment
fn late() -> Bool { sample("late", Bernoulli(guess(1.5, "rate")), now) }
```

1.5 is not a probability. Correct the input to what was meant:

```omn
fn late() -> Bool { sample("late", Bernoulli(guess(0.15, "rate")), now) }
```

For a value that is only known at run time, use the checked constructor and handle failure:

```omn
fn chance(x: Rat) -> Prob {
    match Prob.check(x) {
        Some(p) => p,
        None => 0
    }
}
```

There are no unchecked casts and no implicit clamping. Also provable from branch
conditions: test the bound in an `if` and use the value inside that branch.

A strict index `xs[i]` is this error unless `i` is proved to be inside the list. Use
`get(xs, i)` and say what a missing row means, or draw the position from the list itself:

```omn
let sizes = fact([1, 2, 2], "made-up survey");
fn size() -> Int { sizes[sample("size", UniformIndex(sizes), latent)] }
fn after(i: Int) -> Int { match get(sizes, i + 1) { Some(x) => x, None => 0 } }
```

A `credal` set whose bounds admit no weighting is also this error: loosen or remove the
bound that conflicts with the others.

Traps:

- Clamping with `if` or `max` turns bad input into a confident number.
- The `None => 0` above is itself an assumption. Use it only if "impossible" is meant.
