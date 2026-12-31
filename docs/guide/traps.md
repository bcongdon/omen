# Traps

Each trap has a symptom, a small wrong example and a fix. For any code,
`omen guide E-...` says more.

## A bare number

Symptom: E-PROVENANCE.

<!-- omen-test: error E-PROVENANCE -->
```omn
fn fee() -> USD { 35.USD }
```

Fix: say where it comes from, as in `fact(35.USD, "tariff")` or `guess(35.USD, "why")`. Only
0, 1 and 2 pass without one.

## A literal in a check

Symptom: E-PROVENANCE on the expected value of your own test.

<!-- omen-test: error E-PROVENANCE -->
```omn
fn fee() -> USD { fact(3.USD, "tariff") }
check exact three { fee() == 3.USD }
```

Fix: use `assert_eq(fee(), 3.USD)`. Its expected value needs no source.

## Peeking at hidden state

Symptom: E-CLAIRVOYANCE. A policy is handed something nobody can see yet.

<!-- omen-test: error E-CLAIRVOYANCE -->
```omn
fn wet() -> Bool { believe("wet", Bernoulli(guess(0.3, "season"))) }
enum Cover { Tent, Open }
policy Plan(seen: Bool) -> Cover {
    if seen { Tent } else { Open }
}
fn go() -> Cover { decide @ now Plan(wet()) }
```

Fix: pass a public value, or a `measure` of the hidden one through a `sensor`. The same
error appears if a sensor reads an event before it has happened. It also hides in
`ready || measure(..)`, where `ready` decides whether the reading happens at all. Bind the
reading with `let` first.

## One key, two laws

Symptom: E-KEY.

<!-- omen-test: error E-KEY -->
```omn
let old = guess(0.25, "old price");
let new = guess(0.75, "new price");
fn gained() -> Bool {
    let before = sample("shopper", Bernoulli(old), latent);
    let after = sample("shopper", Bernoulli(new), latent);
    after && !before
}
```

Fix: draw the shopper once and apply both thresholds.

<!-- omen-test: test -->
```omn
let old = guess(0.25, "old price");
let new = guess(0.75, "new price");
fn gained() -> Bool {
    let taste = sample("shopper", Uniform01(), latent);
    taste < new && !(taste < old)
}
check possible some { gained() }
```

Renaming one key also silences the error, and makes the two shoppers unrelated.

## Keys that break pairing

Symptom: no error. Paired differences are far noisier than you expect, or two choices that
should agree in a world do not.

<!-- omen-test: test -->
```omn
enum Size { Small, Large }
fn demand(size: Size) -> Int { sample(("demand", size), UniformInt(0, 2), latent) }
check possible differs { demand(Small) != demand(Large) }
```

The check passes, which is the bug: the two stalls face different crowds. Fix: key the draw
by what is uncertain, `"demand"`, and let the choice change only what you do with it.

## Averaging a scenario

Symptom: E-SCENARIO.

<!-- omen-test: error E-SCENARIO -->
```omn
enum Crowd { Thin, Full }
fn sales() -> Real {
    if scenario(Crowd) == Thin { guess(10, "slow") } else { guess(30, "busy") }
}
report average = expected(sales());
```

Fix: `by_scenario(Crowd, expected(sales()))`, or rank with `Maximin` or `MinimaxRegret`.
`assume_prior` with a 50/50 weight also works, and it is an assumption you must defend.

## Forgetting that it may not happen

Symptom: E-HORIZON.

<!-- omen-test: error E-HORIZON -->
```omn
let due = date("2030-06-30");
fn done() -> By<Date, Date> { by(due, Some(date("2030-03-01"))) }
fn early() -> Bool { done() < date("2030-04-01") }
```

Fix: `match` on `Reached(d)` and `Pending`, and decide what `Pending` means. Writing
`Pending => due` treats "not yet" as "done on the last day".

## Continuous numbers in an exact check

Symptom: E-TYPE, "needs simulation".

<!-- omen-test: error E-TYPE -->
```omn
fn draw() -> Bool {
    sample("rate", Bernoulli(believe("p", Beta(guess(2, "a"), guess(3, "b")))), now)
}
check exact share { assert_eq(probability(draw()), 0.4) }
```

Fix: `check estimate share { within(probability(draw()), target, tolerance) }`. A posterior
can still be checked exactly, as in `assert_eq(posterior(), Beta(7, 3))`.

## Adding unlike things

Symptom: E-UNIT.

<!-- omen-test: error E-UNIT -->
```omn
unit Seat;
let price = fact(12.USD, "price list");
let count = fact(100.Seat, "orders");
fn total() -> USD { price + count }
```

Fix: make the price a rate, `12.USD / 1.Seat`, and multiply.

## Indexing without proof

Symptom: E-REFINEMENT.

<!-- omen-test: error E-REFINEMENT -->
```omn
let sizes = fact([1, 2, 2], "survey");
fn pick(i: Int) -> Int { sizes[i] }
```

Fix: use `get(sizes, i)` and handle `None`, or draw the position with `UniformIndex(sizes)`.

## Habits from other languages

All of these are E-SYNTAX.

| Wrong | Write |
|---|---|
| `if x > 2 { 2 }` | `if x > 2 { 2 } else { x }` |
| `0 < x < 2` | `0 < x && x < 2` |
| `1e6` | `1000000` |
| `.5` | `0.5` |
| `14 Days` | `14.Days` |
| `for`, `while`, `return` | `fold`, `scan`, `map` |

A lambda whose body starts with `{` ends at the matching `}`, so write `|x| { x + 1 }`.

## Reading too much into a clean run

- A passing `check always` or `check possible` on sampled worlds is evidence, not proof.
- A plain `sample` draw gets no value of information. If it is a fact you could find out,
  use `believe`.
- "No flip" covers only the factors tried, one constant at a time.
- `oracle(x)` prices perfect knowledge. Nobody can carry out that plan.
