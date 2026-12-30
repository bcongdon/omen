# E-UNIT: dimensions or money bases differ

Addition and comparison need identical units. `*` and `/` combine them. `PreTax<USD>`,
`AfterTax<USD>` and `RealUSD<2026>` are distinct and never convert implicitly.

```omn-fragment
let price = fact(12.USD, "term sheet");
let count = fact(100.Share, "allocation letter");
fn total() -> USD { price + count }
```

A price is a rate, and the total is rate times count:

```omn
let price = fact(12.USD, "term sheet") / 1.Share;
let count = fact(100.Share, "allocation letter");
fn total() -> USD { price * count }
```

The message prints both normalized units and the conversion needed.

- Weeks and Days need an explicit scale conversion.
- Money bases need a typed, sourced rate or schedule.
- A bare nonzero number never picks up a unit: write `10.USD`. Zero fits any unit.
- A suffix is one name. For a money basis, name it first: `type Gross = PreTax<USD>;` and
  then `10.Gross`.

Trap: rewriting a signature from `USD` to whatever the body produces, or dropping the
unit, hides a missing price, tax rate or deflator.
