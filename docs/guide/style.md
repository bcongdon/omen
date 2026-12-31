# Style

A model is an argument. Write it so that a reader can check it.

## Order of a file

1. A comment that states the question in one or two lines, and says if numbers are invented.
2. Units, enums, structs and dates.
3. Inputs, grouped by where they come from.
4. The world: what happens, as small functions.
5. The choice: an enum, a policy and the payoff.
6. Reports.
7. Checks.

Run `omen fmt` before you share it. `omen fmt --check` says whether you did.

## Names

Name things after the world, not the arithmetic: `tent_price`, not `c1`. Put the unit in the
type, not in the name. Give policies the name of the decision (`Plan`, `Stock`) and enum
variants the names of actions (`Buy`, `Walk`), because they appear in reports.

## Honest sources

| Marker | Use it for |
|---|---|
| `fact(x, "citation")` | something you can point to: a quote, a contract, a statement |
| `calibrated(x, n, "source")` | a figure estimated from `n` observations |
| `guess(x, "why")` | your estimate |
| `preference(x, "why")` | what you value, which no data settles |

Never promote a guess to a fact to make a report look firmer. Write a range as
`guess(uniform(l, h), "why")` when you do not know a figure; the report can then say what
learning it is worth. A `facts`, `guesses` or `preferences` block marks several constants
with one citation:

<!-- omen-test: test -->
```omn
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

A draw is identified by its key and the file it is written in. Draws with the same key are
the same draw.

- Name a key after the thing that is uncertain: `"rain"`.
- For repeats, add what distinguishes them: `("rain", day)`. Use a date or a stable ID.
- Do not build keys from a running count. Editing the model would reshuffle the luck.
- Do not put the choice in the key. Both choices should meet the same world.

Renaming a key changes which random numbers it gets, so results move a little even though
the model means the same. More in `omen guide keys`.

## Split modules

Move a part into its own file when two models need it, or when it stands alone. Only `pub`
items are visible to an importer, and only the entry file's reports and checks run.

<!-- omen-test: name prices.omn -->
```omn
pub let entry = fact(12.USD, "price list, invented");
pub fn takings(visitors: Int) -> USD { entry * visitors }
```

<!-- omen-test: name fair.omn | test -->
```omn
import "prices.omn" as prices;

fn visitors() -> Int { guess(100, "last year's count") }
report gate = prices.takings(visitors());

check exact hundred { assert_eq(prices.takings(visitors()), 1200.USD) }
```

A draw keeps the key space of the file it is written in, so two models that import the same
generator share its luck.

## Checks you can verify by hand

Write at least one check whose answer you worked out on paper, with the working in a comment.

- `check exact` for finite models. It enumerates every case.
- `check estimate` for sampled figures, with a tolerance you can defend.
- `check possible` to confirm that an interesting case can occur at all.
- `reject "E-..."` to record a mistake the types must keep refusing.

A test that only repeats the model's own formula proves little. Test a simple case: every
item fails, nothing arrives, the price is zero. `omen guide testing` has the details.
