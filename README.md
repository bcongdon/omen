<p align="center">
  <img src="docs/boat.webp" width="160" alt="A card showing one small sailboat crossing sun, rain and night">
</p>

<h1 align="center">Omen</h1>

<p align="center"><b>An agent-native programming language for possible worlds.</b></p>

<p align="center">
  <a href="#get-started">Get started</a> ·
  <a href="#examples">Examples</a> ·
  <a href="docs/guide/README.md">Guide</a> ·
  <a href="editors/README.md">Editors</a> ·
  <a href="docs/README.md">Docs</a>
</p>

Omen is a small language for modeling decisions whose outcomes you don't know yet. The core idea is
pretty straightforward: you write down what might happen, what you can choose, and when you will
actually find things out. Omen simulates those possible worlds and tells you how the choices compare,
which assumptions would flip the recommendation, and what is worth learning before you commit.

- **Analysis is built into the model.** Rather than bolting sensitivity checks on after the fact,
  every comparison automatically reports paired gains, flip points, and the value of learning
  hidden inputs first.
- **The type checker catches modeling bugs, not just syntax errors.** It refuses mixed units,
  unattributed numbers, and decisions that accidentally peek at information from the future.
- **You don't have to make up probabilities.** When nobody can put honest odds on an uncertainty,
  you can declare a `scenario` and compare plans using regret or worst-case rules instead of
  inventing a prior.
- **Runs are bit-for-bit reproducible.** The same model, data, date, and seed produce identical
  bytes across machines, whether on one thread or many (and in both the CLI and WebAssembly).
- **Humans and coding agents share the same workflow.** Reference cards live offline in the binary,
  type errors come with compiler-checked suggestions, and every command speaks JSON.

To be clear, Omen is at edition 0: the language can still evolve, and
[OPEN_QUESTIONS.md](OPEN_QUESTIONS.md) documents the boundaries it deliberately leaves out for now.

## Get started

You'll need Rust 1.88 or later (1.98 for the optional Cranelift JIT). From a checkout of this repo:

```sh
cargo install --path crates/omen-cli
omen run examples/party_tent.omn --as-of 2030-06-01
omen guide
```

Or hand it straight to a coding agent:

```text
Read skills/omen/SKILL.md, then help me model a decision in Omen. Start by asking what I'm deciding.
```

If you want to build a first model from scratch, the [tour](docs/guide/tour.md) walks through the
same garden party example step by step.

## Examples

### Decide after an imperfect forecast

Suppose you're hosting an outdoor garden party on Saturday. Renting a tent costs $200 up front,
while getting rained on without one ruins roughly $800 of food and chairs. On Thursday evening a
weather forecast comes out -- helpful, though obviously not infallible. Here is the complete model
in [`examples/party_tent.omn`](examples/party_tent.omn):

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

Running it simulates 10,000 worlds and compares all four possible rules for mapping Thursday's
forecast to a choice:

```text
$ omen run examples/party_tent.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model e9509253

party_tent.party
  Best: Tent if true else Open, beats always Tent by 76.32 USD (win 56.5%)
  Worth learning first: rain (worth about 64.76 USD)
  Flips to always Tent or Tent if true else Open if bulletin (rainy Saturdays it calls) goes below
    about 0.42
```

Following the forecast saves about $76 on average over always renting (the two `check exact` lines
at the bottom verify the exact hand-worked arithmetic without sampling). Even with Thursday's
forecast, knowing Saturday's weather with certainty would still be worth about $65 more, and if the
forecast's hit rate dropped below roughly 42%, you'd be better off ignoring it and always renting.

Because every candidate plan faces the exact same simulated weather (common random numbers), luck
that affects all plans cancels out in the paired comparison. The full report continues with each
plan's distribution, flip sweeps, and the provenance ledger behind every number. Notice that Omen
also emits a `W-DECLASSIFY` warning here: `measure` turns a hidden state into something public on
Thursday, so the checker flags it as a reminder to make sure that forecast actually exists in time.

### Catch mistakes about time before running anything

In a spreadsheet or an ad-hoc script, it is surprisingly easy to let a simulated decision peek at
an outcome it couldn't actually know yet -- which makes the plan look much better than it really is.
If you accidentally hand Thursday's decision Saturday's `rain()` instead of Thursday's
`forecast()`, the checker refuses to compile it:

<!-- omen-test: mutate examples/party_tent.omn | replace: Choose(forecast()) | with: Choose(rain()) -->
```text
error[E-CLAIRVOYANCE] party_tent.omn:21:36
21 |     match decide @ thursday Choose(rain()) {
   |                                    ^^^^^^ hidden
`Choose` must choose at 2030-06-06, but its view comes later. Nothing makes it public.
See: party_tent.omn:6:21 depends on `rain`
Help: If the choice can wait, move its date.
      Otherwise pass something known by then: a public draw, or a `measure` of the hidden value.
      It could be `forecast()`, which fits and adds no error.
Guide: omen guide E-CLAIRVOYANCE
```

That suggestion isn't a guess: Omen actually substituted `forecast()` into the expression and
re-checked the entire program to verify it compiles cleanly. You can ask the checker the same
question directly by writing a typed hole (`?`) wherever you aren't sure what fits:

<!-- omen-test: mutate examples/party_tent.omn | replace: Choose(forecast()) | with: Choose(?) -->
```text
error[E-TYPE] party_tent.omn:21:36
21 |     match decide @ thursday Choose(?) {
   |                                    ^ still to be written
This hole needs `Bool`, public by 2030-06-06.
Help: It could be `forecast()`, which fits and adds no error.
Guide: omen guide E-TYPE
```

### Count in your own units

Omen checks dimensions and scales statically, and keeps pre-tax and after-tax money separate so you
can't accidentally add them together:

<!-- omen-test: run --as-of 2030-01-01 | expect: bill: mean 21 USD | expect: total: mean 1.5 MWh | expect: kept: mean 700 AfterTax<USD> | reject E-UNIT: report bad = plan + used; | reject E-UNIT: report bad = bonus + after_tax(bonus, 0); -->
```rust
unit Seat;
unit Wh;
unit kWh = 1000 * Wh;
unit MWh = 1000 * kWh;
type Gross = PreTax<USD>;

let plan = fact(50.USD, "price list") / 1.Seat;
let power = guess(42.USD, "broker's quote") / 1.MWh;
let used = fact(500.kWh, "meter");
report bill = power * used; // 21 USD: scales cancel by themselves
report total = 1.MWh + used; // 1.5 MWh: the left side sets the unit

let bonus = fact(1000.Gross, "offer letter");
report kept = after_tax(bonus, guess(0.3, "last year's rate")); // 700 USD, after tax
```

Adding `plan` to `used` fails with `E-UNIT`, and so does adding `bonus` to `after_tax(bonus, ...)`.
By contrast, prices and exchange rates change over time, so they are always sourced values (like
`42.USD / 1.MWh`) rather than fixed unit conversions.

### Compare plans without inventing odds

Sometimes you genuinely don't have a defensible probability distribution -- say, deciding whether to
lease a second coffee cart when nobody knows if the new location will be quiet or busy. Declaring a
`scenario` keeps those cases unweighted, and a rule like `MinimaxRegret` picks the plan with the
smallest worst-case regret across them:

<!-- omen-test: name coffee_carts.omn -->
```rust
// Lease a second coffee cart this summer? Nobody can say how busy the new spot will be.
enum Footfall { Quiet, Busy }
enum Plan { OneCart, TwoCarts }
struct Till { month: Date, cash: USD }
policy Expand(view: Unit) -> Plan { OneCart }

let opening = fact(12000.USD, "bank balance");
let margin = guess(uniform(2500.USD, 4500.USD), "monthly margin of one cart");
let lease = fact(2800.USD, "supplier's quote, a month");
let last = date("2030-12-01");
let start = Till { month: now, cash: opening };

fn path(plan: Plan) -> List<Till> {
    // The second cart's margin as a share of the first one's.
    let share = match scenario(Footfall) {
        Quiet => guess(0.3, "second cart's sales, if quiet"),
        Busy => guess(1.4, "second cart's sales, if busy")
    };
    let monthly = if plan == TwoCarts { margin * (1 + share) - lease } else { margin };
    scan(months(now, last), start, |t, m| {
        let luck = sample(("weather", m), Normal(0, guess(0.04, "monthly swings")), latent);
        Till { month: m, cash: t.cash + monthly * (1 + luck) }
    })
}
fn at_year_end(plan: Plan) -> USD { fold(path(plan), opening, |_, t| t.cash) }

report choice = compare_actions(MinimaxRegret, Expand, at_year_end(decide @ now Expand(())));
report cash = by_scenario(
    Footfall,
    by_policy(Expand, map(path(decide @ now Expand(())), |t| (t.month, t.cash)))
);
```

```text
$ omen run coffee_carts.omn --as-of 2030-04-01
...
coffee_carts.choice
  Best: TwoCarts, its largest regret is 3,097 USD less than that of OneCart
  Worth learning first: margin (monthly margin of one cart) (worth about 1,792 USD)
  Flips to OneCart if path (second cart's sales, if busy) goes below about 1.3
```

The second report produces a month-by-month cash trajectory (essentially a fan chart) for each plan
under each footfall scenario, with both plans experiencing the same simulated weather.

### Update a belief from a file

Models never read files directly; instead, they declare a typed `data` hook and you pass records in
at runtime:

<!-- omen-test: name parcels.omn -->
```rust
// How often is the cheap courier late?
data Late: List<Bool>;
let prior = Beta(guess(1, "as if one late parcel"), guess(4, "and four on time"));
fn late() -> Dist<Prob> needs { Data<Late> } { update prior from Late using Bernoulli }
report rate = late();
```

Suppose you pass in a CSV log recording one late parcel out of eight deliveries:

<!-- omen-test: name late.csv -->
```csv
late
false
false
true
false
false
false
false
false
```

```text
$ omen run parcels.omn --as-of 2030-04-01 --data late.csv
...
parcels.rate: mean 0.1538, median 0.136, 90% between 0.03046 and 0.3387
```

`--data` accepts CSV and TSV tables as well as JSON snapshots carrying source URIs, sync timestamps,
and freshness limits, so the model itself doesn't need to change as new records arrive. See
[data and snapshots](docs/guide/data-and-snapshots.md) for the details.

## More models

All of the worked models use synthetic numbers; [`examples/`](examples/README.md) lists them in a
suggested reading order.

| Model | The question | What it illustrates |
|---|---|---|
| [`party_tent.omn`](examples/party_tent.omn) | Rent a tent for Saturday? | A Thursday forecast (`sensor`), `decide`, EVPI, and exact checks |
| [`used_van.omn`](examples/used_van.omn) | Buy a used van, or walk away? | Noisy mechanic inspection and a custom interactive Model Page |
| [`forecast_sizing.omn`](examples/forecast_sizing.omn) | How much to stake on an amateur forecaster? | Updating from a track record and searching a `Grid` of stakes |
| [`port_buffer.omn`](examples/port_buffer.omn) | Wait for the ship, or pay for buffer stock? | Persistent delays (`ar1`), `By` deadlines, and `reject` tests |
| [`portfolio_glidepath.omn`](examples/portfolio_glidepath.omn) | How much savings to keep in stocks? | Block-bootstrapped history, `EU` vs `CVaR` disagreement |
| [`saas_runway.omn`](examples/saas_runway.omn) | Hire a sales team now or stay lean? | Unweighted scenarios, `MinimaxRegret`, and monthly cash fans |

There are also four larger composed models in [`tests/corpus`](tests/corpus), plus eight classic
decision-theory problems (Newcomb's problem, smoking lesion, Ellsberg's urn, and so on) with exact
analytical checks in [`tests/decision-theory`](tests/decision-theory).

## Tools

```sh
omen check model.omn                      # types, units, provenance, and time bounds
omen run model.omn --as-of 2030-01-01     # simulate the reports
omen test model.omn                       # run the model's check and reject items
omen xray model.omn                       # inspect the dependency graph behind each report
omen fmt model.omn
omen guide E-UNIT                         # offline card for any topic or diagnostic code
```

Every command supports `--format json`, `--cache` persists intermediate results in SQLite between
runs, and [defaults](docs/defaults.md) lists all settings and engine limits.

**Coding agents** can start directly from [`skills/omen/SKILL.md`](skills/omen/SKILL.md). Every
JSON payload has a [published schema](docs/spec/HOST_ABI.md), and reports call out which assumption
is most worth researching next.

**Editors.** [`editors/`](editors/README.md) provides a Tree-sitter grammar along with setup notes
for Zed and Neovim.

**In the browser.** [`ui/`](ui/README.md) compiles the exact same engine to WebAssembly and runs it
locally in the browser with no backend server. Opening any model gives you live sliders and fan
charts, and dropping a `*.view.js` file beside a model lets you tailor the narrative around it.
Three of the examples include custom pages:

```sh
./ui/build.sh
node ui/serve.mjs examples/used_van.view.js
```

## Repository

| Path | Contents |
|---|---|
| [`docs/guide/`](docs/guide/README.md) | Step-by-step tour, modeling patterns, report reading, style, and traps |
| [`docs/`](docs/README.md) | Language specs, ADRs, defaults, and compiler invariants |
| [`examples/`](examples/README.md) | Worked models and browser Model Pages |
| [`editors/`](editors/README.md) | Tree-sitter grammar, Zed and Neovim support |
| [`skills/omen/`](skills/omen/SKILL.md) | Operating instructions for coding agents |
| [`ui/`](ui/README.md) | Browser explorer and Model Pages kit |
| [`crates/`](AGENTS.md) | Compiler, bytecode VM, cache, JIT, CLI, and WASM crates |

If you're working on Omen itself, start with [AGENTS.md](AGENTS.md) and the
[compiler workflow](docs/compiler-workflow.md):

```sh
cargo test --workspace    # requires Rust 1.98 for the Cranelift JIT crate
cargo clippy --workspace --all-targets -- -D warnings
```

MIT licensed.
