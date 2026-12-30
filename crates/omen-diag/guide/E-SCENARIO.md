# E-SCENARIO: averaging over alternatives that have no weights

`scenario(S)` has no probability. `expected` or `probability` over it would invent one. A
report that still has an open scenario (also written `model`) is this error. A check may
leave it open and must then hold in every scenario.

```omn-fragment
enum Mix { BlackRich, YellowRich }
fn chance() -> Prob {
    if scenario(Mix) == BlackRich { fact(2 / 3, "urn rule") } else { 0 }
}
report black = expected(chance());
```

Default repair: keep one labeled result per scenario.

```omn
enum Mix { BlackRich, YellowRich }
fn chance() -> Prob {
    if scenario(Mix) == BlackRich { fact(2 / 3, "urn rule") } else { 0 }
}
report black = by_scenario(Mix, expected(chance()));
```

Note the nesting: the table is outside the reducer.

Other repairs:

- For a choice, use `under` with `Maximin`, `MinimaxRegret` or `EAdmissible`.
- With `EAdmissible(C)`, C's axes must be exactly the scenarios the model leaves open, and
  each cell must name one variant of every axis.
- For a single mean, `assume_prior` with sourced weights:

```omn
enum Mix { Low, High }
let weights = guess(simplex([1 / 2, 1 / 2]), "illustrative prior");
fn high() -> Bool { scenario(Mix) == High }
report mass = probability(assume_prior(Mix, weights, high()));
```

Traps:

- A 50/50 prior is an assumption, not a neutral default. It enters every affected result.
- Replacing `scenario` with `sample(..., Bernoulli(...))` smuggles in the same prior.
