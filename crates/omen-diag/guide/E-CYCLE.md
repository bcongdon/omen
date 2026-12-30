# E-CYCLE: recursion or a causal loop

Functions cannot recurse, the model graph cannot feed back into itself, and a policy view
cannot depend on a prediction of that same policy. The diagnostic prints the cycle.

```omn-fragment
fn count(n: Int) -> Int {
    if n == 0 { 0 } else { 1 + count(n - 1) }
}
```

Use a bounded `fold` over an explicit list:

```omn
fn count(days: List<Date>) -> Int { fold(days, 0, |n, day| n + 1) }
```

Self-prediction looks like this:

```omn-fragment
policy Act(view: Bool) -> Bool { view }
fn seen() -> Bool { shadow(Act, seen()) }
```

A view may depend on a prediction about a fixed, known input, published by a sensor. It may
not depend on a prediction about itself:

```omn
policy Act(view: Bool) -> Bool { view }
sensor forecast(guessed: Bool) -> Bool because "predictor publishes its forecast" {
    Bernoulli(if guessed { 1 } else { 0 })
}
fn acted() -> Rat {
    let signal = measure(forecast, "f", shadow(Act, true), now);
    if decide @ now Act(signal) { 1 } else { 0 }
}
report r = under(FDT, EU, Act, acted());
```

A policy body itself may not contain `decide` or `shadow`.

Traps:

- Copying the policy under a new name removes the loop and also the link between the
  predictor and the agent, which changes what FDT does.
- A fixed number of unrolled steps is a horizon. Report what is still pending at the end.
