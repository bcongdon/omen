# time

Every value has two times: when it physically resolves and when it becomes public. A
decision may use only what is public by its date. A date value may name a future
appointment that is already known today.

## Release and decisions

- `sample(key, dist, event)`: a date makes the result public then, or later if its key,
  distribution or control flow is later. `hidden_at(date)` happens then but is never
  public. `latent` is undated hidden noise. A draw from a hidden law stays hidden.
- `believe` draws are hidden. Only a `measure` through a declared sensor publishes hidden
  state (W-DECLASSIFY).
- `decide @ t P(v)`: `v` and the conditions leading to the call must be public by `t`, and
  `t` must be known by `t`. Otherwise E-CLAIRVOYANCE.
- `belief(x | @t)`: the law of `x` given what is visible at `t`. It reveals no sample.
- `oracle(x)`: reveals `x` for a labeled benchmark. Warns W-ORACLE.

```omn
enum Trade { Buy, Pass }
let later = date("2030-02-01");
fn good() -> Bool { sample("demand", Bernoulli(guess(0.5, "balanced demand")), later) }
policy Invest(view: Bool) -> Trade {
    if view { Buy } else { Pass }
}
fn delayed() -> Rat {
    let a = decide @ later Invest(good());
    if a == Buy && good() { 1 } else { 0 }
}
report r = under(CDT, EU, Invest, delayed());
```

`now` is a fixed request parameter (`--as-of`). There is no wall clock. An ordering the
checker cannot prove is rejected; `require now <= date("...");` states one.

## Data over time

A data hook is read as of `now`. A model that uses data inside dated events needs
`require now <= date("...");` with a date no later than the first event.

A `Series<T>` hook keeps every version of each record. Read it only through
`as_of_cut(series, t)`, where `t` is provably no later than `now`. A fixture row is
`(id, event, available, revision, Some(value))`, with `None` last for a deletion.

```omn
require date("2030-01-01") <= now;
data Prices: Series<USD>;
provide Prices = [
    ("a", date("2029-12-01"), date("2029-12-02"), 0, Some(1.USD)),
    ("a", date("2029-12-01"), date("2029-12-09"), 1, Some(2.USD))
];
fn total() -> USD { fold(as_of_cut(Prices, date("2030-01-01")), 0.USD, |sum, row| sum + row.value) }
report known = total();
```

## Dates and bounded horizons

`date("2030-03-01")`; `b - a` is Days; `d + n * 1.Days` shifts by an Int `n`.
`weekdays(a, b, [Mon, Thu])` is inclusive and ascending, empty when `b < a`.
There are no loops or random stopping times: `fold` over a schedule and guard each step.

```omn
fn finish(h: Date) -> By<Date, Date> {
    let start = date("2030-01-01");
    let found = fold(weekdays(start, h, [Sat]), None, |done, day| {
        match done {
            Some(d) => done,
            None => if sample(("pass", day), Bernoulli(guess(0.2, "weekly odds")), day) {
                Some(day)
            } else {
                None
            }
        }
    });
    by(h, found)
}
report done = finish(date("2030-06-30"));
```

`Pending` means not reached by the bound, not never. Handle it with `match` (E-HORIZON).
