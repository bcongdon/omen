# Traps

A quick catalog of common mistakes people hit when writing Omen models, each with the diagnostic
you'll see, a minimal wrong snippet, and the fix. For deeper detail on any code, run
`omen guide E-...`.

## Bare numeric literals

Symptom: `E-PROVENANCE`.

<!-- omen-test: error E-PROVENANCE -->
```rust
fn fee() -> USD { 35.USD }
```

Fix: wrap empirical numbers in a source constructor like `fact(35.USD, "tariff")` or
`guess(35.USD, "rough estimate")`. Only `0`, `1`, and `2` are exempt.

## Bare literals inside a check

Symptom: `E-PROVENANCE` complaining about the expected value in your own test.

<!-- omen-test: error E-PROVENANCE -->
```rust
fn fee() -> USD { fact(3.USD, "tariff") }
check exact three { fee() == 3.USD }
```

Fix: use `assert_eq(fee(), 3.USD)` -- its expected argument is evaluated as a test target and
doesn't require a source marker.

## Peeking at hidden or future state

Symptom: `E-CLAIRVOYANCE`, because a policy was handed something the decision maker couldn't know
yet.

<!-- omen-test: error E-CLAIRVOYANCE -->
```rust
fn wet() -> Bool { believe("wet", Bernoulli(guess(0.3, "season"))) }
enum Cover { Tent, Open }
policy Plan(seen: Bool) -> Cover {
    if seen { Tent } else { Open }
}
fn go() -> Cover { decide @ now Plan(wet()) }
```

Fix: pass a public value, or route the hidden state through a `sensor` with `measure`. Note that
the same error fires if a sensor measures an event before it physically occurs, or if a hidden
condition short-circuits a measurement (as in `ready || measure(...)`, where `ready` decides
whether the measurement even runs -- bind the reading with `let` first if it always happens).

## Reusing one key with two different laws

Symptom: `E-KEY`.

<!-- omen-test: error E-KEY -->
```rust
let old = guess(0.25, "old price");
let new = guess(0.75, "new price");
fn gained() -> Bool {
    let before = sample("shopper", Bernoulli(old), latent);
    let after = sample("shopper", Bernoulli(new), latent);
    after && !before
}
```

Fix: if you mean the same underlying shopper under two thresholds, draw one `Uniform01()` and
compare both thresholds against it:

<!-- omen-test: test -->
```rust
let old = guess(0.25, "old price");
let new = guess(0.75, "new price");
fn gained() -> Bool {
    let taste = sample("shopper", Uniform01(), latent);
    taste < new && !(taste < old)
}
check possible some { gained() }
```

(Renaming one of the keys also fixes `E-KEY`, though it makes the two shoppers statistically
independent -- which is a different model.)

## Keys that accidentally break pairing

Symptom: no compiler error, just noticeably noisier paired differences (or two actions that ought
to see the same world somehow diverging).

<!-- omen-test: test -->
```rust
enum Size { Small, Large }
fn demand(size: Size) -> Int { sample(("demand", size), UniformInt(0, 2), latent) }
check possible differs { demand(Small) != demand(Large) }
```

The fact that `differs` passes is actually the bug: putting `size` into the RNG key gave the two
choices completely different crowds. Fix: key the draw only by the uncertain event (`"demand"`),
and let the choice affect what you do with that demand.

## Averaging across an unweighted scenario

Symptom: `E-SCENARIO`.

<!-- omen-test: error E-SCENARIO -->
```rust
enum Crowd { Thin, Full }
fn sales() -> Real {
    if scenario(Crowd) == Thin { guess(10, "slow") } else { guess(30, "busy") }
}
report average = expected(sales());
```

Fix: stratify with `by_scenario(Crowd, expected(sales()))`, or compare plans using a prior-free
rule like `Maximin` or `MinimaxRegret`. You can also supply explicit weights with `assume_prior`,
as long as you're willing to defend them.

## Treating a deadline as if it always finishes

Symptom: `E-HORIZON`.

<!-- omen-test: error E-HORIZON -->
```rust
let due = date("2030-06-30");
fn done() -> By<Date, Date> { by(due, Some(date("2030-03-01"))) }
fn early() -> Bool { done() < date("2030-04-01") }
```

Fix: `match` explicitly on `Reached(d)` and `Pending`, and decide what `Pending` means in your
model. Be careful about lazily writing `Pending => due` -- that silently pretends unfinished worlds
completed right on the deadline.

## Continuous distributions inside `check exact`

Symptom: `E-TYPE` ("needs simulation").

<!-- omen-test: error E-TYPE -->
```rust
fn draw() -> Bool {
    sample("rate", Bernoulli(believe("p", Beta(guess(2, "a"), guess(3, "b")))), now)
}
check exact share { assert_eq(probability(draw()), 0.4) }
```

Fix: switch to `check estimate share { within(probability(draw()), target, tolerance) }`. Note that
conjugate posteriors themselves can still be checked exactly (e.g., `assert_eq(rate(), Beta(7, 3))`).

## Adding incompatible units

Symptom: `E-UNIT`.

<!-- omen-test: error E-UNIT -->
```rust
unit Seat;
let price = fact(12.USD, "price list");
let count = fact(100.Seat, "orders");
fn total() -> USD { price + count }
```

Fix: express the price as a rate (`12.USD / 1.Seat`) and multiply by `count`.

## Indexing a list without a bounds proof

Symptom: `E-REFINEMENT`.

<!-- omen-test: error E-REFINEMENT -->
```rust
let sizes = fact([1, 2, 2], "survey");
fn pick(i: Int) -> Int { sizes[i] }
```

Fix: use `get(sizes, i)` and handle `None`, or draw the index directly with `UniformIndex(sizes)`
(which statically proves the index is in bounds).

## Syntax habits from other languages

All of these raise `E-SYNTAX`:

| Don't write | Write instead |
|---|---|
| `if x > 2 { 2 }` | `if x > 2 { 2 } else { x }` |
| `0 < x < 2` | `0 < x && x < 2` |
| `1e6` | `1000000` |
| `.5` | `0.5` |
| `14 Days` | `14.Days` |
| `for`, `while`, `return` | `fold`, `scan`, `map` |

Also watch out for lambdas whose body starts with `{`: the lambda ends at the matching `}`, so
write `|x| { x + 1 }` rather than `|x| { x } + 1`.

## Subtle things a clean run doesn't guarantee

- A passing sampled `check always` or `check possible` is empirical evidence across the worlds
  simulated, not a mathematical proof (only `check exact` is exhaustive).
- Plain `sample` draws never receive EVPI rows -- if an uncertainty is a hidden fact you could
  realistically investigate beforehand, model it with `believe`.
- "No flip" only covers single-parameter sweeps across the tested factor range (`0.5×` to `2×`).
- `oracle(x)` computes a theoretical upper bound assuming impossible foresight; it isn't an
  executable strategy.
