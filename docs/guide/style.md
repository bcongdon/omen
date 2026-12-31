# Style

A good model reads like a clear argument: another person (or future you, six months later) should
be able to skim the file, see what's being assumed, and check whether the logic holds up.

## Suggested file layout

Putting declarations in a consistent order makes models much easier to read:

1. A short top comment stating the decision being modeled (and explicitly noting if numbers are
   invented).
2. Units, enums, structs, and key dates.
3. Inputs (`data`, `facts`, `guesses`, `preferences`), grouped by where they come from.
4. The world model: small functions describing how uncertain events unfold.
5. The decision: an action `enum`, a `policy`, and the payoff function.
6. `report` items.
7. `check` and `reject` tests.

Before sharing or committing a file, run `omen fmt` (or `omen fmt --check` in CI) so formatting
stays canonical.

## Naming

Name bindings after domain concepts rather than algebra (`tent_price` instead of `c1`), and let the
type system carry the units rather than stuffing `_usd` or `_days` into identifiers. Give policies
clear decision names (`Choose`, `Stock`) and enum variants readable action names (`Tent`, `Open`,
`Buy`, `Walk`), since those strings show up verbatim in reports and rankings.

## Keep provenance honest

Omen gives you four source markers; use the one that actually matches your evidence:

| Marker | When to use it |
|---|---|
| `fact(x, "citation")` | Something verifiable you can point to (a quote, contract, or bank statement). |
| `calibrated(x, n, "source")` | A figure estimated from `n` observations. |
| `guess(x, "why")` | A judgment call or rough estimate. |
| `preference(x, "why")` | A value trade-off that data cannot settle on its own. |

Resist upgrading a `guess` to a `fact` just to make the source ledger look cleaner. When you're
genuinely unsure of a parameter, write a range like `guess(uniform(l, h), "why")` instead of a
single point estimate -- that lets Omen compute EVPI and tell you whether narrowing it down is
worth the effort. When several constants share a source, group them with `facts`, `guesses`, or
`preferences`:

<!-- omen-test: test -->
```rust
facts "price list, invented" {
    let entry = 12.USD;
    let lunch = 7.USD;
}
preferences "what the committee said it wanted" {
    let queue_cost = 3.USD;
}
fn per_head() -> USD { entry + lunch - queue_cost }

check exact per_head_total { assert_eq(per_head(), 16.USD) }
```

## Keys

Every draw is identified by its key and the module it lives in; within one simulated world, reading
the same key always yields the same draw. A few habits keep pairing clean:

- Name keys after the underlying uncertain event (e.g., `"rain"`).
- For repeated events, include a stable discriminator like a date or ID: `("rain", day)`.
- Avoid synthetic running counters, since inserting or reordering code would reshuffle every
  downstream draw.
- Never include the chosen action in the key -- candidate policies should face the same underlying
  world so paired comparisons actually cancel out shared noise.

Keep in mind that renaming a key changes which random numbers it hashes to, so sampled figures will
shift slightly within Monte Carlo noise even though the model's meaning hasn't changed. Run
`omen guide keys` for the full rules.

## Splitting into modules

Once a chunk of logic is reused across models (or is big enough to deserve its own file), pull it
out into a separate `.omn` module. Only `pub` declarations are visible to importers, and only the
entry file's reports and checks execute:

<!-- omen-test: name prices.omn -->
```rust
pub let entry = fact(12.USD, "price list, invented");
pub fn takings(visitors: Int) -> USD { entry * visitors }
```

<!-- omen-test: name fair.omn | test -->
```rust
import "prices.omn" as prices;

fn visitors() -> Int { guess(100, "last year's count") }
report gate = prices.takings(visitors());

check exact hundred { assert_eq(prices.takings(visitors()), 1200.USD) }
```

Draws keep the key namespace of the module where they're written, so two models importing the same
generator naturally share its simulated luck.

## Hand-verified checks

Try to include at least one check whose expected value you calculated on paper (with the quick
arithmetic in a comment right above it):

- `check exact` for finite models -- enumerates every branch analytically with zero sampling noise.
- `check estimate` for continuous or sampled quantities, using a tolerance band you can defend.
- `check possible` to verify that a branch or edge case can actually occur (catching dead logic).
- `reject "E-..."` to lock in modeling invariants the type checker must keep refusing.

A check that merely copies the model's own formula doesn't catch much; boundary cases (zero price,
everything fails, nothing arrives) tend to be far more informative. See `omen guide testing` for
details.
