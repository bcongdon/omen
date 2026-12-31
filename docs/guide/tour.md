# A tour: should we rent a tent?

Imagine you're planning a garden party for Saturday. Renting a tent costs money up front, while
getting caught in the rain without one costs quite a bit more -- and on Thursday evening, a weather
forecast comes out. We'll build this decision up in three small steps until it matches
[`examples/party_tent.omn`](../../examples/party_tent.omn) (every number here is invented).

If you haven't installed the CLI yet, run `cargo install --path crates/omen-cli` from a checkout of
this repository.

## One uncertain thing

Let's start with just the weather, before introducing any choice at all:

<!-- omen-test: name rain.omn | test -->
```rust
// Will it rain on Saturday?
fn rain() -> Bool { believe("rain", Bernoulli(guess(0.3, "June rain rate in recent years"))) }
report wet = probability(rain());
check exact three_in_ten { assert_eq(probability(rain()), 0.3) }
```

A few Omen basics are already doing real work in those three lines:

- `guess(0.3, "...")` attaches a source string to an input. Omen refuses bare numeric literals
  other than `0`, `1`, and `2`, so every empirical number in a model has to say where it came from
  (use `fact` for something you can actually cite, and `guess` for an estimate).
- `Bernoulli(p)` is a yes-or-no distribution that returns `true` with probability `p`.
- `believe` draws an uncertain fact that is already determined in the world, even though you don't
  know it yet. The string `"rain"` is its key: within a single simulated world, reading the same
  key always gives the same answer.
- `report` declares what you want printed when you run the model, while `check exact` is a test
  that enumerates every branch analytically without Monte Carlo sampling.

You can type-check the file and run its tests right away:

```sh
omen check rain.omn    # types, units, provenance, and timing (no simulation)
omen test rain.omn     # runs check and reject items
```

`omen run` simulates 10,000 worlds by default, and requires `--as-of` so the run never silently
depends on your machine's wall clock:

```text
$ omen run rain.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model f2ac5227

rain.wet: mean 0.3023
```

The exact probability is 0.3, so the sampled mean is pretty close -- and because Omen derives every
draw deterministically from the seed and key, re-running with the same inputs will always produce
the exact same numbers.

## Adding a decision

Next, let's name the available choices with an `enum` and wire up a `policy` to choose between
them:

<!-- omen-test: name tent.omn | test -->
```rust
// Rent a tent for Saturday's garden party? Every number is invented.
let tent_price = fact(200.USD, "rental shop's quote");
let spoiled = guess(800.USD, "food and chairs ruined by rain");

fn rain() -> Bool { believe("rain", Bernoulli(guess(0.3, "June rain rate in recent years"))) }

enum Cover { Tent, Open }
policy Choose(view: Unit) -> Cover { Open }
fn outcome() -> USD {
    match decide @ now Choose(()) {
        Tent => -tent_price,
        Open => if rain() { -spoiled } else { 0.USD }
    }
}
report party = compare_actions(EU, Choose, outcome());

// Open costs 0.3 * 800 = 240 on average; Tent costs 200.
check exact best_is_tent { assert_eq(value(compare_actions(EU, Choose, outcome())), -200.USD) }
```

- `decide @ now Choose(())` marks the decision point. Passing `()` (the unit value) means the
  decision maker doesn't get to see any extra signal before choosing.
- The body of `Choose` (`Open`) represents the default or habitual action; `compare_actions`
  evaluates every possible action instead.
- `EU` ranks plans by expected utility (plain average), where higher is better -- which is why
  `outcome()` returns negative costs.

It's a good habit to work the first version out by hand and lock it into a `check exact`. Without a
tent, rain hits 30% of the time for an average cost of $240, compared to $200 for the tent.

```text
$ omen run tent.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model fd6d8e22

tent.party
  Best: Tent, beats Open by 33.84 USD (win 29.2%)
  Worth learning first: rain (worth about 141.5 USD)
  Flips to Tent or Open if rain (June rain rate in recent years) goes below about 0.27
```

A few details worth noticing in that summary:

- The sampled difference is $33.84 rather than the exact $40 purely from Monte Carlo noise across
  10,000 worlds.
- `win 29.2%` is the share of worlds where renting the tent strictly beat going without. You
  actually "lose" in the ~70% of dry worlds by spending $200 unnecessarily, yet the tent still wins
  on expected value because getting soaked is four times as expensive.
- "Worth learning first" is the EVPI (expected value of perfect information): how much better off
  you'd be on average if you knew whether it would rain before deciding. With perfect foresight
  you'd pay $200 only on the 30% of rainy Saturdays ($60 average instead of $200), so the exact
  value is $140.
- The flip point marks where the advice switches. Analytically it's `200 / 800 = 0.25`; the report
  quotes ~0.27 because flip sweeps run on 1,000 sampled worlds to stay fast.

## Bringing in Thursday's forecast

In real life you don't have to commit blind: a weather forecast shows up on Thursday evening. In
Omen, an imperfect reading of a hidden state is a `sensor`, and `measure` releases that reading on
a specific date. Putting it together gives us the complete model from
[`examples/party_tent.omn`](../../examples/party_tent.omn):

<!-- omen-test: file examples/party_tent.omn -->
```rust
// Rent a tent for Saturday's garden party? A forecast arrives on Thursday.
let thursday = date("2030-06-06");
let tent_price = fact(200.USD, "rental shop's quote");
let spoiled = guess(800.USD, "food and chairs ruined by rain");

fn rain() -> Bool { believe("rain", Bernoulli(guess(0.3, "June rain rate in recent years"))) }
sensor bulletin(wet: Bool) -> Bool because "Thursday evening weather forecast" {
    Bernoulli(if wet {
        guess(0.8, "rainy Saturdays it calls")
    } else {
        guess(0.2, "dry Saturdays it calls wet")
    })
}
fn forecast() -> Bool { measure(bulletin, "bulletin", rain(), thursday) }

enum Cover { Tent, Open }
policy Choose(warned: Bool) -> Cover {
    if warned { Tent } else { Open }
}
fn outcome() -> USD {
    match decide @ thursday Choose(forecast()) {
        Tent => -tent_price,
        Open => if rain() { -spoiled } else { 0.USD }
    }
}
report party = compare_actions(EU, Choose, outcome());

// P(forecast) = 0.3 * 0.8 + 0.7 * 0.2 = 0.38.
// Following it costs 0.38 * 200 + 0.3 * 0.2 * 800 = 124 USD on average, vs 200 USD for always Tent.
check exact forecast_rate { assert_eq(probability(forecast()), 0.38) }
check exact follow_forecast { assert_eq(value(compare_actions(EU, Choose, outcome())), -124.USD) }
```

Now that `Choose` takes a `Bool` view (`warned`), there are four possible decision rules (always
rent, always stay open, follow the forecast, or do the exact opposite), and `compare_actions` tests
all four in the same worlds:

```text
$ omen run examples/party_tent.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model e9509253

party_tent.party
  Best: Tent if true else Open, beats always Tent by 76.32 USD (win 56.5%)
  Worth learning first: rain (worth about 64.76 USD)
  Flips to always Tent or Tent if true else Open if bulletin (rainy Saturdays it calls) goes below
    about 0.42
```

Following the forecast drops the exact average cost from $200 to $124 (so the forecast itself is
worth $76), and reduces the remaining value of perfect weather knowledge from $140 down to $64.
When you run `omen check`, you'll also see `W-DECLASSIFY` -- a deliberate reminder that `measure`
claims a real forecast is available by Thursday, so you should double-check that assumption.

## What Omen refuses to let you do

You can't shortcut the sensor and hand Saturday's `rain()` straight to Thursday's decision, because
`rain()` is still hidden at that date:

<!-- omen-test: error E-CLAIRVOYANCE -->
```rust
let thursday = date("2030-06-06");
fn rain() -> Bool { believe("rain", Bernoulli(guess(0.3, "June rain rate in recent years"))) }

enum Cover { Tent, Open }
policy Choose(wet: Bool) -> Cover {
    if wet { Tent } else { Open }
}
fn peek() -> Cover { decide @ thursday Choose(rain()) }
```

In a spreadsheet, accidental time travel like this is easy to introduce and hard to notice; it just
quietly inflates your expected payoff. Running `omen guide E-CLAIRVOYANCE` explains the possible
fixes.

From here, you can jump into [modeling patterns](modeling-patterns.md) for reusable recipes, or
[reading reports](reading-reports.md) to unpack the rest of `omen run` and `omen xray`.
