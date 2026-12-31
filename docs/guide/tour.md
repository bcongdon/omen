# A tour: should we rent a tent?

You are planning a garden party for Saturday. A tent costs money. Rain without one costs
more. On Thursday a forecast arrives. We will build this up in three files. Every number is
invented.

Install the tool from a checkout with `cargo install --path crates/omen-cli`.

## One uncertain thing

<!-- omen-test: name rain.omn | test -->
```omn
// Will it rain on Saturday?
fn rain() -> Bool { believe("rain", Bernoulli(guess(0.3, "this month in recent years"))) }
report wet = probability(rain());
check exact three_in_ten { assert_eq(probability(rain()), 0.3) }
```

- `guess(0.3, "...")` is a number with a stated source. Omen refuses bare numbers other than
  0, 1 and 2, so every input says where it came from. `fact` is for something you can cite.
- `Bernoulli(p)` is a yes-or-no law that says yes with probability `p`.
- `believe` draws something that is already one way or the other, but that you do not know.
  The string `"rain"` is the draw's key. The same key gives the same answer everywhere in
  one simulated world.
- `report` is what you want printed. `check exact` is a test that works through every case
  without sampling.

```sh
omen check rain.omn    # types, units, sources, timing. No simulation.
omen test rain.omn     # runs the checks
```

`run` simulates 10,000 worlds. It needs the date you are standing on.

```text
$ omen run rain.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model 378a84be

rain.wet: mean 0.3023
```

The exact answer is 0.3. The sampled answer is close. The same seed, model and data give the
same numbers every time.

## A decision

Name the choices with an `enum`, and put the choice in a `policy`.

<!-- omen-test: name tent.omn | test -->
```omn
// Rent a tent for a garden party on Saturday? Every number is invented.
let tent_price = fact(200.USD, "rental shop's quote");
let spoiled = guess(800.USD, "food and hired chairs, if it rains on them");

fn rain() -> Bool { believe("rain", Bernoulli(guess(0.3, "this month in recent years"))) }

enum Cover { Tent, Open }
policy Plan(view: Unit) -> Cover { Open }
fn cost() -> USD {
    match decide @ now Plan(()) {
        Tent => tent_price,
        Open => if rain() { spoiled } else { 0.USD }
    }
}
report party = compare_actions(EU, Plan, -cost());

// Open: 0.3 * 800 = 240. Tent: 200.
check exact best_is_tent { assert_eq(value(compare_actions(EU, Plan, -cost())), -200.USD) }
```

- `decide @ now Plan(())` is the moment of choice. `()` means the chooser sees nothing.
- The body of the policy (`Open`) is what you would do by habit. `compare_actions` ignores it
  and tries every possible choice.
- `EU` ranks choices by expected utility, which is the plain average. Higher is better, so we
  report minus the cost.

Work the answer out by hand and put it in a check. Open air costs 800 in 3 worlds out of
10, so 240 on average. The tent costs 200. The check says the best choice is worth -200.

```text
$ omen run tent.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model fb664f13

tent.party
  Best: Tent, beats Open by 33.84 USD (win 29.2%)
  Worth learning first: rain (worth about 141.5 USD)
  Flips to Tent or Open if rain (this month in recent years) goes below about 0.27
```

- The sample says the tent is ahead by 34, not the 40 you worked out. That gap is sampling
  noise.
- `win 29.2%` is the share of worlds where the tent did strictly better. It loses in most
  worlds, the dry ones. It still has the better average.
- "Worth learning first" is the EVPI, the expected value of perfect information. It is how
  much better off you would be on average if you learned the answer before choosing. Here:
  with certainty you pay 200 only when it rains, so about 60 instead of 200.
- A flip point is the value of an input where the advice changes. By hand it is 200 / 800,
  a rain chance of 0.25. The report says about 0.27 because it searches with 1,000 sampled
  worlds.

## A forecast, and a date

A forecast is an imperfect reading of something hidden. That is a `sensor`. `measure` takes
a reading and makes it public on a date.

<!-- omen-test: name forecast.omn | test -->
```omn
// The same party, with a forecast on Thursday. Every number is invented.
let thursday = date("2030-06-06");
let tent_price = fact(200.USD, "rental shop's quote");
let spoiled = guess(800.USD, "food and hired chairs, if it rains on them");

fn rain() -> Bool { believe("rain", Bernoulli(guess(0.3, "this month in recent years"))) }
sensor bulletin(wet: Bool) -> Bool because "the Thursday evening forecast" {
    Bernoulli(if wet {
        guess(0.8, "rainy days it calls")
    } else {
        guess(0.2, "dry days it calls wet")
    })
}
fn warned() -> Bool { measure(bulletin, "bulletin", rain(), thursday) }

enum Cover { Tent, Open }
policy Plan(warned: Bool) -> Cover {
    if warned { Tent } else { Open }
}
fn cost(cover: Cover) -> USD {
    match cover {
        Tent => tent_price,
        Open => if rain() { spoiled } else { 0.USD }
    }
}
fn outcome() -> USD { -cost(decide @ thursday Plan(warned())) }
report party = compare_actions(EU, Plan, outcome());

// P(warned) = 0.3 * 0.8 + 0.7 * 0.2 = 0.38. After a warning, rain has probability 12 / 19,
// so open air would cost 505 against a tent at 200. Otherwise it is 3 / 31: 77 against 200.
// Following the forecast: 0.38 * 200 + 0.3 * 0.2 * 800 = 124.
check exact calls { assert_eq(probability(warned()), 0.38) }
check exact follow { assert_eq(value(compare_actions(EU, Plan, outcome())), -124.USD) }
```

The policy now takes `warned` as its view, so the choice may depend on it. There are four
ways to map yes or no to a choice, and the report compares all of them.

```text
$ omen run forecast.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model cb90f72b

forecast.party
  Best: Tent if true else Open, beats always Tent by 74.7 USD (win 55.7%)
  Worth learning first: rain (worth about 65.7 USD)
  Flips to always Tent if rain (this month in recent years) goes above about 0.59
```

Rent after a warning, otherwise do not. By hand the forecast is worth 200 - 124 = 76. Even
with it, knowing the weather for certain would be worth about 64 more.

`omen check` also prints W-DECLASSIFY. It is a reminder that the model claims a real
instrument publishes this reading. Keep the line only if one does.

## What Omen stops you doing

You cannot let the policy look at the weather itself. It is hidden.

<!-- omen-test: error E-CLAIRVOYANCE -->
```omn
let thursday = date("2030-06-06");
fn rain() -> Bool { believe("rain", Bernoulli(guess(0.3, "this month in recent years"))) }

enum Cover { Tent, Open }
policy Plan(wet: Bool) -> Cover {
    if wet { Tent } else { Open }
}
fn peek() -> Cover { decide @ thursday Plan(rain()) }
```

In a spreadsheet this mistake is easy to make and hard to see. It makes the choice look much
better than it can be. `omen guide E-CLAIRVOYANCE` explains the repairs.

Next: [recipes](modeling-patterns.md), or [how to read the full report](reading-reports.md).
