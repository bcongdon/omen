# E-UNIT: dimensions or money bases differ

`+`, `-` and comparisons need matching units. `*` and `/` combine them. Units of one
dimension convert in operators (`1.MWh + 500.kWh`). Different ones never do, and neither do
the money bases `PreTax<USD>`, `AfterTax<USD>` and `RealUSD<2026>`.

```omn-fragment
unit Seat;
let price = fact(12.USD, "price list");
let count = fact(100.Seat, "signed orders");
fn total() -> USD { price + count }
```

A price is a rate, and the total is rate times count:

```omn
unit Seat;
let price = fact(12.USD, "price list") / 1.Seat;
let count = fact(100.Seat, "signed orders");
fn total() -> USD { price * count }
```

An argument, result, annotation, field or list item needs the exact unit. Convert it:

```omn
unit Wh;
unit kWh = 1000 * Wh;
unit MWh = 1000 * kWh;
let used = fact(3.MWh, "meter");
fn metered() -> kWh { convert(used, kWh) }
```

- A `unit` is defined by an exact positive number times other units. An exchange rate or a
  price changes, so it is a value with a source: `fact(1.08.USD, "...") / 1.EUR`.
- `Month` and `Year` have no fixed number of days. Money bases need a sourced rate.
- A bare nonzero number never picks up a unit: write `10.USD`. Zero fits any unit.
- For a money basis, name it first: `type Gross = PreTax<USD>;` and then `10.Gross`.

Trap: rewriting a signature from `USD` to whatever the body produces, or dropping the
unit, hides a missing price, tax rate or deflator.
