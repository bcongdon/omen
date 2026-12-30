# ADR 0011: Declared, scaled and derived units

**Decision for M4C · 2026-12-30.** Replaces the closed registry of [ADR 0006 §3](0006-m1-ambiguities-and-surface-contracts.md#3-units).

`Share` was a prelude unit because the first models held shares. A model of seats, containers or electricity had to drop its units or borrow that one. Units are now declared like structs, and the prelude keeps only time and `USD`.

## Declarations

~~~omn
unit Seat;                       // base: measures something of its own
unit Wh;
unit kWh = 1000 * Wh;            // scaled: an exact multiple
pub unit MWh = 1000 * kWh;
unit Power = MWh / Hours;        // derived: a name for a product
~~~

1. **Identity.** A base or scaled unit is nominal and belongs to its module, as a struct does. `unit Seat;` in two modules declares two units. `pub unit` exports it, as `energy.MWh` in a type and `5.energy.MWh` on a number. Names need no uppercase initial, so `kWh` keeps its spelling.
2. **The right side** is a product of units and unsuffixed number literals, with `*`, `/` and parentheses. The number is the definition, so it is exact, positive and closed. Names of values, calls, markers and draws are E-UNIT. An exchange rate can therefore never become a unit: it was measured or guessed, so it stays a value with a source, such as `fact(1.08.USD, "...") / 1.EUR`.
3. **A factor of 1** makes an abbreviation. `Power` *is* `MWh / Hours`, and messages print it that way. Any other factor makes a new unit with that size.
4. A right side with no unit left (`12`, `Wh / Wh`), or with two scales of one dimension (`MWh / kWh`), is E-UNIT. A definition that reaches itself is E-CYCLE. A factor that leaves the 128-bit rationals is E-UNIT.

## Prelude

`Seconds` stands alone, and `Minutes`, `Hours`, `Days` and `Weeks` are exact multiples. `Duration` is another name for `Days`. `Month` and `Year` stay separate from days and from each other, since their lengths vary. `USD` is the only currency. `Share` is gone: write `unit Share;`.

`PreTax<U>` and `AfterTax<U>` now take `USD` or any declared unit that stands alone, and `after_tax` keeps it. A scaled base is refused, so one basis has one scale. `RealUSD<Y>` is unchanged. These bases never convert.

## Conversion

Every unit has an exact size in units that stand alone. Two dimensions *match* when those bases have the same exponents.

- **Operators convert.** `+`, `-`, the comparisons, `max`, `min` and the expected value of `assert_eq` bring the right operand to the unit of the left one. `1.MWh + 500.kWh` is `1.5.MWh`, and `500.kWh + 1.MWh` is `1500.kWh`.
- **Products cancel.** A dimension never holds two scales of one base. In `a * b` and `a / b` the units of `b` take the scales of `a`, so `42.USD / 1.MWh * 500.kWh` is `21.USD`. A scaled unit over a compound, such as `unit MW = 1000 * kWh / Hours`, comes apart into its bases when the other side shares one of them. Prefer an abbreviation (`unit MW = MWh / Hours`) if the product should stay readable.
- **Boundaries do not convert.** An argument, result, annotation, field, list item or branch must have exactly the unit asked for. Otherwise a signature would no longer say what its body computes in. `convert(x, U)` is explicit: `U` is a unit or a product such as `USD / kWh`. `days(x)` and `weeks(x)` are `convert(x, Days)` and `convert(x, Weeks)`.
- Dimensions that do not match are E-UNIT, as before: `1.USD + 1.EUR`, `1.USD + 1.Seat`, `PreTax<USD> + AfterTax<USD>`.
- `Date + Days` still needs whole days, in `Days`. `day + convert(36.Hours, Days)` is refused.

I considered converting at boundaries too. It saves a `convert`, but `List<kWh>` could not follow the same rule without copying, and a hint such as "expected `kWh`, found `MWh`" catches real mistakes in formulas that carry hand-written factors.

## Below the checker

Inference records the factors of each operator by site. Lowering multiplies by the numerator and then divides by the denominator, as ordinary arithmetic in the domain of the operand. There is no new instruction, and `WeeksToDays` and `DaysToWeeks` are gone. The scalar machine, the 64-world lanes, the JIT, the store and the exact enumerator therefore needed no change. A `Rat` stays exact. Binary64 rounds at most twice and divides by 24 where a factor of 1/24 would already be rounded.

`where` clauses are proved without a type table, so their factors are kept with the alias: `type Large = kWh where self >= 1.MWh` accepts 1000 kWh, not 1.

## Text

A type prints a declared unit by its own name, `USD/Seat`. If two loaded units share that name, or the prelude has it, each prints its stable ID, `USD/plans.Seat`. The same text goes in reports, X-rays and the `unit` field of snapshot quantities. Prelude units come first in a product, then declared ones by name, so reordering declarations changes nothing. A snapshot must use the unit of the hook. It is not converted.
