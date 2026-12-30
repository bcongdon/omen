# E-CLAIRVOYANCE: a decision reads information it cannot have yet

The view of `decide @ t`, or a condition leading to it, is released after `t`, is hidden,
or cannot be ordered with `t`.

```omn-fragment
enum Trade { Buy, Pass }
let later = date("2030-02-01");
fn good() -> Bool { sample("demand", Bernoulli(guess(0.5, "even")), later) }
policy Invest(view: Bool) -> Trade { if view { Buy } else { Pass } }
fn early() -> Bool { decide @ now Invest(good()) == Buy }
```

If the decision can really wait, move it:

```omn
enum Trade { Buy, Pass }
let later = date("2030-02-01");
fn good() -> Bool { sample("demand", Bernoulli(guess(0.5, "even")), later) }
policy Invest(view: Bool) -> Trade {
    if view { Buy } else { Pass }
}
fn delayed() -> Bool { decide @ later Invest(good()) == Buy }
```

Otherwise pass only what is known at `now` (for example a sourced forecast), or wrap the
value in `oracle(...)` to price perfect information as a benchmark (W-ORACLE).

If a real instrument reports a hidden value before the decision, declare a `sensor` and
read it with `measure` (W-DECLASSIFY). The same error covers a sensor reading something
that has not happened by its release date, an `as_of_cut` date not provably at or before
`now`, and an `oracle` signal that depends on the decision being compared.

If the error offers names, each one is public in time and passes every other check. Pick by
meaning: an early signal is a different input from the one it replaces.

Traps:

- `late || measure(...)` is refused like the same `if`, since `late` decides whether the
  reading happens. Bind the reading with `let` first.
- Moving the date asks a different question. Include the fees and lost chances of waiting.
- Changing the release to `now` asserts the fact is public today.
- `oracle` results are not a strategy anyone can execute.
