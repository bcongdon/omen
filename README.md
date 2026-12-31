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

Omen is a small language for decisions whose outcome you can't know yet. You write down what might
happen, what you can choose, and when you will find things out. Omen simulates the possible worlds
and tells you how the choices compare, what would change the answer, and what is worth learning
before you commit.

- **The analysis comes with the model.** Every comparison reports paired gains, the assumptions
  that would flip the choice, and what is worth learning first.
- **The checker knows about models.** It catches mixed units, numbers without a source, and
  decisions that use information from the future.
- **You can leave the odds open.** When nobody can put a probability on something, declare a
  `scenario` and compare plans without inventing one.
- **The same seed gives the same bytes**, on any machine, on one thread or many.
- **People and coding agents share the tools.** The manual works offline, errors come with checked
  suggestions, and every command can answer in JSON.

Omen is at edition 0. The language can still change, and
[OPEN_QUESTIONS.md](OPEN_QUESTIONS.md) says what it leaves out on purpose.

## Get started

You need Rust 1.88 or later. From a checkout of this repository:

```sh
cargo install --path crates/omen-cli
omen run examples/used_van.omn --as-of 2030-06-01
omen guide
```

Or ask your coding agent:

```text
Read skills/omen/SKILL.md, then help me model a decision in Omen. Start by asking what I'm deciding.
```

The [tour](docs/guide/tour.md) builds a first model step by step.

## Examples

### Decide after an imperfect test

A used van is for sale, and it may need a new gearbox. A mechanic can look it over before Friday,
but mechanics miss things. This is [`examples/used_van.omn`](examples/used_van.omn), all of it:

<!-- omen-test: file examples/used_van.omn -->
```omn
// Buy the van on Friday? A mechanic can look at it first.
let friday = date("2030-06-07");
let price = fact(6000.USD, "seller's listing");
let sound_value = guess(8000.USD, "similar vans nearby");
let repair = guess(5000.USD, "quote for a new gearbox");

fn faulty() -> Bool { believe("gearbox", Bernoulli(guess(0.3, "age and mileage"))) }
sensor inspection(faulty: Bool) -> Bool because "the mechanic drives it for ten minutes" {
    Bernoulli(if faulty { guess(0.9, "hit rate") } else { guess(0.1, "false alarms") })
}
fn warned() -> Bool { measure(inspection, "inspection", faulty(), friday) }

enum Deal { Buy, Walk }
policy Choose(warned: Bool) -> Deal {
    if warned { Walk } else { Buy }
}
fn profit() -> USD {
    match decide @ friday Choose(warned()) {
        Buy => sound_value - price - if faulty() { repair } else { 0.USD },
        Walk => 0.USD
    }
}
report van = compare_actions(EU, Choose, profit());
```

```text
$ omen run examples/used_van.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model 2404d169

used_van.van
  Best: Walk if true else Buy, beats always Buy by 670.9 USD (win 27.1%)
  Worth learning first: faulty (worth about 240.2 USD)
  Flips to always Walk if sound_value goes below about 6,300 USD
```

The best plan is to walk away if the mechanic warns you and buy if not. It only does better than
always buying in about a quarter of worlds, but those are the ones where the gearbox is gone.
Knowing the gearbox for certain would be worth about $240 more. And if a sound van is worth less
than about $6,300, it isn't worth having at all.

Both plans face the same simulated vans, so luck that hits both cancels out. The full report goes on
to list every distribution and the source behind every number. Omen also prints a warning here: the
inspection makes something hidden public, so be sure a real mechanic will look by Friday.

### Catch a mistake about time

It is easy to let a simulated decision see something it couldn't have known, and the result looks
better than it should. Say the buyer looks at `faulty()`, the real state of the gearbox, where only
the mechanic's verdict is available:

<!-- omen-test: mutate examples/used_van.omn | replace: Choose(warned()) | with: Choose(faulty()) -->
```text
error[E-CLAIRVOYANCE] used_van.omn:18:34
18 |     match decide @ friday Choose(faulty()) {
   |                                  ^^^^^^^^ hidden
`Choose` must choose at 2030-06-07, but its view comes later. Nothing makes it public.
See: used_van.omn:7:23 depends on `gearbox`
Help: If the choice can wait, move its date.
      Otherwise pass something known by then: a public draw, or a `measure` of the hidden value.
      It could be `warned()`, which fits and adds no error.
Guide: omen guide E-CLAIRVOYANCE
```

The last suggestion was tested: Omen put `warned()` in that place and checked the whole program
again. You can ask the same question yourself by leaving a hole, written `?`:

<!-- omen-test: mutate examples/used_van.omn | replace: Choose(warned()) | with: Choose(?) -->
```text
error[E-TYPE] used_van.omn:18:34
18 |     match decide @ friday Choose(?) {
   |                                  ^ still to be written
This hole needs `Bool`, public by 2030-06-07.
Help: It could be `warned()`, which fits and adds no error.
Guide: omen guide E-TYPE
```

### Count in your own units

<!-- omen-test: run --as-of 2030-01-01 | expect: bill: mean 21 USD | expect: total: mean 1.5 MWh | expect: kept: mean 700 AfterTax<USD> | reject E-UNIT: report bad = plan + used; | reject E-UNIT: report bad = bonus + after_tax(bonus, 0); -->
```omn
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

Adding `plan` to `used` is a compile error, and so is adding money before tax to money after it. An
exchange rate or a price is a value with a source, never a unit.

### Compare plans without inventing odds

Nobody can say whether the new spot will be busy, so this model doesn't guess. `scenario` keeps the
two cases apart, and `MinimaxRegret` picks the plan you would regret least in the worse one.

<!-- omen-test: name coffee_carts.omn -->
```omn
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

The second report is a fan chart for each plan in each case: the spread of cash month by month, with
both plans meeting the same weather.

### Update a belief from a file

<!-- omen-test: name parcels.omn -->
```omn
// How often is the cheap courier late?
data Late: List<Bool>;
let prior = Beta(guess(1, "as if one late parcel"), guess(4, "and four on time"));
fn late() -> Dist<Prob> needs { Data<Late> } { update prior from Late using Bernoulli }
report rate = late();
```

Give it a table, here one column with one late parcel in eight:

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

`--data` reads CSV and TSV tables, and JSON snapshots that carry a source and an age. The model
stays the same as the log grows. See [data and snapshots](docs/guide/data-and-snapshots.md).

## More models

Each one is short, commented and invented. [`examples/`](examples/README.md) suggests an order.

| Model | The question | What it shows |
|---|---|---|
| [`used_van.omn`](examples/used_van.omn) | Buy, or walk away? | A noisy inspection, and what certainty is worth |
| [`forecast_sizing.omn`](examples/forecast_sizing.omn) | How much to stake on an amateur forecaster? | Learning from a track record, a grid of stakes |
| [`port_buffer.omn`](examples/port_buffer.omn) | Wait for the ship, or pay to be safe? | Delays that persist, deadlines that may be missed |
| [`portfolio_glidepath.omn`](examples/portfolio_glidepath.omn) | How much to keep in stocks? | Whole blocks of history, average against worst decades |
| [`saas_runway.omn`](examples/saas_runway.omn) | Hire a sales team now? | Demand without odds, regret, monthly cash |

[`tests/corpus`](tests/corpus) has four larger models. [`tests/decision-theory`](tests/decision-theory)
has eight classic problems, such as Newcomb's and Ellsberg's, with exact answers.

## Tools

```sh
omen check model.omn                      # types, units, sources, timing
omen run model.omn --as-of 2030-01-01     # simulate the reports
omen test model.omn                       # run the model's own checks
omen xray model.omn                       # what each result depends on
omen fmt model.omn
omen guide E-UNIT                         # a card for each topic and error
```

All of them take `--format json`. `--cache` keeps results between runs, and
[defaults](docs/defaults.md) lists every setting Omen picks for you.

**Coding agents** should start with [`skills/omen/SKILL.md`](skills/omen/SKILL.md). The JSON output
has [published schemas](docs/spec/HOST_ABI.md), and a report names the guess most worth researching
next.

**Editors.** [`editors/`](editors/README.md) has a tree-sitter grammar, with setup for Zed and Neovim.

**In the browser.** [`ui/`](ui/README.md) runs the same engine on your own computer, with no server
behind it. A model opens as a page with live sliders and fan charts, and a `*.view.js` file beside it
says how that page should read. Three of the examples have one:

```sh
./ui/build.sh
node ui/serve.mjs examples/used_van.view.js
```

## Repository

| Path | Contents |
|---|---|
| [`docs/guide/`](docs/guide/README.md) | A tour, modeling patterns, how to read a report, common traps |
| [`docs/`](docs/README.md) | Specifications, decision records, defaults and invariants |
| [`examples/`](examples/README.md) | The models above, and pages for three of them |
| [`editors/`](editors/README.md) | Tree-sitter grammar, Zed and Neovim |
| [`skills/omen/`](skills/omen/SKILL.md) | Instructions for coding agents |
| [`ui/`](ui/README.md) | The browser explorer and the kit for model pages |
| [`crates/`](AGENTS.md) | The compiler, engine, cache, JIT, command line and WASM build |

To work on Omen itself, read [AGENTS.md](AGENTS.md) and the
[compiler workflow](docs/compiler-workflow.md).

```sh
cargo test --workspace    # needs Rust 1.98, for the JIT
cargo clippy --workspace --all-targets -- -D warnings
```

MIT licensed.
