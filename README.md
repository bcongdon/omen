<p align="center">
  <img src="docs/boat.webp" width="160" alt="A card showing one small sailboat crossing sun, rain and night">
</p>

<h1 align="center">Omen</h1>

<p align="center"><b>An agent-native programming language for possible worlds.</b></p>

<p align="center">
  <a href="https://bcongdon.github.io/omen/">Playground</a> ·
  <a href="#get-started">Get started</a> ·
  <a href="#examples">Examples</a> ·
  <a href="docs/guide/README.md">Guide</a> ·
  <a href="editors/README.md">Editors</a> ·
  <a href="docs/README.md">Docs</a>
</p>

Omen is a statically-typed language for forward probabilistic and decision modeling. Its type system
tracks units, assumption provenance (`fact`, `guess`, `calibrated`), and timing (when an event
happens vs. when it becomes observable), so bugs like mixed units, unattributed constants, or
lookahead leaks surface as compile errors. Running a program evaluates its possible worlds
deterministically -- natively or in WebAssembly -- and computes policy comparisons
(`CDT`/`EDT`/`FDT`; `EU`, `CVaR`, `MinimaxRegret`), flip thresholds, and EVPI directly.

- **Paired comparisons and provenance:** `compare_actions` runs candidate policies over shared keyed
  BLAKE3 world streams (common random numbers), emitting paired differences, win rates, flip sweeps,
  EVPI, and a constant provenance ledger.
- **Unweighted scenarios (`scenario`):** Uncertainties without credible priors can be declared with
  `scenario` and compared under `MinimaxRegret`, `Maximin`, or `EAdmissible` without assigning
  weights.
- **Deterministic across backends:** The same model, data, `--as-of` date, seed, and world count
  produce identical bytes across machines, thread counts, backends (`scalar`, 64-lane `soa`,
  Cranelift `--jit`), and WebAssembly -- no ambient clock, RNG, or filesystem I/O.
- **In-file checks:** `check exact` runs rational enumeration on finite subgraphs. Sampled checks
  (`check always`, `check possible`, `check estimate`) and compile-fail `reject` items live in the
  model and run via `omen test`.
- **Machine-readable tooling:** Every command supports `--format json` against a versioned schema,
  diagnostics verify suggested fixes through the type checker before printing them, and offline
  topic/error cards ship in `omen guide`.

Omen is at edition 0: syntax and semantics can still evolve, and
[OPEN_QUESTIONS.md](OPEN_QUESTIONS.md) lists the boundaries intentionally left out for now
(multi-stage decisions, general posterior queries, non-nominal policy linkage).

## Get started

Paste this into your coding agent (uses [`skills/omen/SKILL.md`](skills/omen/SKILL.md)):

```text
Read https://raw.githubusercontent.com/bcongdon/omen/main/skills/omen/SKILL.md and follow it. Help me model a decision in Omen -- start by asking what I'm deciding.
```

To build and run the CLI directly (requires Rust 1.88+, or 1.98+ for `--features jit`):

```sh
cargo install --path crates/omen-cli
omen run examples/party_tent.omn --as-of 2030-06-01
omen guide
```

The [tour](docs/guide/tour.md) builds the same example from scratch.

## Examples

### Noisy forecast and policy comparison

[`examples/party_tent.omn`](examples/party_tent.omn) models a Saturday garden party: renting a tent
costs $200, rain without one ruins ~$800 of food and chairs, and a noisy Thursday forecast
(`sensor bulletin`) observes Saturday's hidden `rain()` before the decision deadline.
[Open in playground](https://bcongdon.github.io/omen/#party_tent).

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

`omen run` simulates 10,000 worlds and compares all four policies mapping Thursday's forecast
(`Bool`) to `Cover`:

```text
$ omen run examples/party_tent.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model e9509253

party_tent.party
  Best: Tent if true else Open, beats always Tent by 76.32 USD (win 56.5%)
  Worth learning first: rain (worth about 64.76 USD)
  Flips to always Tent or Tent if true else Open if bulletin (rainy Saturdays it calls) goes below
    about 0.42
```

Following the forecast beats always renting by ~76 USD in expectation (the two `check exact` items
verify `-124 USD` and `0.38` via rational enumeration, without sampling). EVPI on `rain` is ~65 USD
above the forecast, and if the forecast's true-positive rate drops below ~0.42, always renting ties
or wins.

All four policies face the same weather in each world (common random numbers), canceling shared
variance in the paired difference. The run also warns `W-DECLASSIFY`: `measure` exposes a hidden
value at `thursday`, and the checker flags every such boundary.

### Timing checks and typed holes

Passing Saturday's hidden `rain()` directly to Thursday's `decide @ thursday` is a lookahead leak
and fails type-checking with `E-CLAIRVOYANCE`:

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

Before printing a suggestion, the checker substitutes the candidate (`forecast()`) and re-checks the
program to confirm it introduces no new errors. A typed hole (`?`) queries the same solver directly,
reporting the required type, observability cutoff, and valid in-scope candidates:

<!-- omen-test: mutate examples/party_tent.omn | replace: Choose(forecast()) | with: Choose(?) -->
```text
error[E-TYPE] party_tent.omn:21:36
21 |     match decide @ thursday Choose(?) {
   |                                    ^ still to be written
This hole needs `Bool`, public by 2030-06-06.
Help: It could be `forecast()`, which fits and adds no error.
Guide: omen guide E-TYPE
```

### Declared units and tax states

Dimensions, linear unit scales, and tax status (`PreTax<USD>` vs. `AfterTax<USD>`) are checked
statically:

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

Both `plan + used` and `bonus + after_tax(bonus, ...)` fail with `E-UNIT`. Fixed scale ratios belong
in `unit` declarations (`kWh = 1000 * Wh`), while time-varying prices and FX rates remain sourced
values (`42.USD / 1.MWh`) so their provenance and uncertainty stay visible.

### Unweighted scenarios and trajectories

When an input has no defensible prior, `scenario` keeps its branches unweighted. Below, `Footfall`
(`Quiet` or `Busy`) carries no probability weights: `compare_actions(MinimaxRegret, ...)` chooses
between one cart and two by minimizing worst-case regret across scenarios, while `scan`,
`by_scenario`, and `by_policy` produce monthly cash trajectories:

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

`coffee_carts.cash` emits monthly quantile bands for each `(Footfall, Plan)` pair, coupled on the
same keyed `("weather", m)` draws across plans.

### Updating beliefs from external data

Programs perform no filesystem I/O. External records enter through typed `data` hooks, bound at
runtime via `--data` and folded into priors with `update`:

<!-- omen-test: name parcels.omn -->
```rust
// How often is the cheap courier late?
data Late: List<Bool>;
let prior = Beta(guess(1, "as if one late parcel"), guess(4, "and four on time"));
fn late() -> Dist<Prob> needs { Data<Late> } { update prior from Late using Bernoulli }
report rate = late();
```

Passing a CSV log with one late delivery in eight (`late.csv`):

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

`--data` accepts CSV, TSV, and JSON snapshots (which can carry source URIs, observation timestamps,
and `max_age_days` freshness limits -- snapshots dated after `--as-of` are rejected, and stale ones
warn `W-STALE-FACT`). See [data and snapshots](docs/guide/data-and-snapshots.md).

## More models

All examples use synthetic data. [`examples/`](examples/README.md) indexes them in reading order.

| Model | Question | Features exercised |
|---|---|---|
| [`party_tent.omn`](examples/party_tent.omn) ([playground](https://bcongdon.github.io/omen/#party_tent)) | Rent a tent for Saturday? | `sensor`/`measure`, `decide`, EVPI, `check exact` |
| [`used_van.omn`](examples/used_van.omn) ([playground](https://bcongdon.github.io/omen/#used_van)) | Buy a used van, or walk away? | Noisy inspection, custom Model Page |
| [`forecast_sizing.omn`](examples/forecast_sizing.omn) ([playground](https://bcongdon.github.io/omen/#forecast_sizing)) | How much to stake on a forecaster? | Conjugate `update` from a track record, `Grid` policy search |
| [`port_buffer.omn`](examples/port_buffer.omn) ([playground](https://bcongdon.github.io/omen/#port_buffer)) | Wait for the ship, or pay for buffer stock? | `ar1` delays, `By` deadlines, compile-fail `reject` checks |
| [`portfolio_glidepath.omn`](examples/portfolio_glidepath.omn) ([playground](https://bcongdon.github.io/omen/#portfolio_glidepath)) | Equity allocation for a savings horizon? | Block-bootstrapped history, `EU` vs. `CVaR` disagreement |
| [`saas_runway.omn`](examples/saas_runway.omn) ([playground](https://bcongdon.github.io/omen/#saas_runway)) | Hire sales now, or stay lean? | Unweighted `scenario`, `MinimaxRegret`, monthly cash fans |

[`tests/corpus`](tests/corpus) holds four larger composed models, and
[`tests/decision-theory`](tests/decision-theory) encodes eight canonical decision-theory problems
(Newcomb, smoking lesion, twin prisoner's dilemma, Ellsberg's urn, etc.) with exact checks.

## Tools

```sh
omen check model.omn                      # types, units, provenance, and timing checks
omen run model.omn --as-of 2030-01-01     # simulate reports, sweeps, and EVPI
omen test model.omn                       # run check and reject assertions
omen xray model.omn                       # static (or with --as-of, weighted) dependency graph
omen fmt model.omn                        # canonical formatter
omen guide E-UNIT                         # offline reference card for a topic or diagnostic code
```

Every command supports `--format json` against the [host ABI](docs/spec/HOST_ABI.md) schema.
`--cache` persists content-addressed modules, fits, and world rows in a local SQLite database, and
`--jit` enables the optional Cranelift backend for numeric plans. Defaults and engine limits live in
[docs/defaults.md](docs/defaults.md).

**Coding agents.** Start from [`skills/omen/SKILL.md`](skills/omen/SKILL.md). JSON reports include
flip thresholds and EVPI rankings for prioritizing which assumptions to refine next.

**Editors.** [`editors/`](editors/README.md) ships a Tree-sitter grammar plus Zed and Neovim setup.

**Browser UI.** [`ui/`](ui/README.md) runs the same engine compiled to WebAssembly (`omen-wasm`)
with no backend. It renders sliders, distributions, and fan charts for any `.omn` file, plus optional
`*.view.js` Model Pages (four examples include one):

```sh
./ui/build.sh
node ui/serve.mjs examples/used_van.view.js
```

## Repository

| Path | Contents |
|---|---|
| [`docs/guide/`](docs/guide/README.md) | Tour, modeling patterns, report reading, style, and common traps |
| [`docs/`](docs/README.md) | Language specs, ADRs, defaults, and compiler invariants |
| [`examples/`](examples/README.md) | Worked `.omn` models and `*.view.js` Model Pages |
| [`editors/`](editors/README.md) | Tree-sitter grammar, Zed and Neovim configs |
| [`skills/omen/`](skills/omen/SKILL.md) | Modeling and CLI instructions for coding agents |
| [`ui/`](ui/README.md) | WASM explorer and Model Pages kit |
| [`crates/`](AGENTS.md) | Compiler pipeline, bytecode VM, SQLite cache, Cranelift JIT, CLI, and WASM crates |

For compiler work, see [AGENTS.md](AGENTS.md) and [the workflow](docs/compiler-workflow.md):

```sh
cargo test --workspace    # requires Rust 1.98+ for omen-jit
cargo clippy --workspace --all-targets -- -D warnings
```

MIT licensed.
