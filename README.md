<p align="center">
  <img src="docs/boat.webp" width="160" alt="A card showing one small sailboat crossing sun, rain and night">
</p>

<h1 align="center">Omen</h1>

<p align="center"><b>An agent-native programming language for possible worlds.</b></p>

Omen is a probabilistic and decision-modeling language for working through uncertain futures. Write
down what might happen, what you can choose and when you will know what in a compact, readable
program. Omen runs the simulation and returns distributions, time-series fan charts, paired policy
comparisons, decision-flip thresholds and what is worth learning first, with zero analysis
boilerplate.

## What you can model

- **Savings and portfolios:** multi-year balances, money before and after tax as different types,
  whole blocks of return history (`bootstrap_window`), and allocations that suit the average decade
  or the worst ones ([`portfolio_glidepath.omn`](examples/portfolio_glidepath.omn),
  [`endowment_trajectory.omn`](tests/corpus/endowment_trajectory.omn)).
- **Business plans:** month-by-month cash runways with fan charts, demand scenarios nobody will put
  odds on, and when a plan first turns a profit
  ([`saas_runway.omn`](examples/saas_runway.omn),
  [`power_contract_composed.omn`](tests/corpus/power_contract_composed.omn)).
- **Supply chains and schedules:** persistent delays (`ar1`), workday calendars (`weekdays`), noisy
  public signals, and explicit `Pending` mass for runs that miss the deadline
  ([`port_buffer.omn`](examples/port_buffer.omn),
  [`offshore_commissioning.omn`](tests/corpus/offshore_commissioning.omn)).
- **Forecasting and sizing:** Bayesian updating from observed records
  (`update prior from Data using ...`) and policy grids for Kelly or risk-capped stakes
  ([`forecast_sizing.omn`](examples/forecast_sizing.omn),
  [`prediction_market_kelly.omn`](tests/corpus/prediction_market_kelly.omn)).
- **Everyday decisions:** buy or walk, inspect then decide, lease or buy, and whether more research
  is worth doing before you commit ([`used_van.omn`](examples/used_van.omn)).

## A quick taste

A used van is for sale. It may need a new gearbox, and a mechanic can look it over before Friday.
This is [`examples/used_van.omn`](examples/used_van.omn):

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

From 23 lines of model code, Omen works out the best conditional policy (walk if the mechanic warns
you, buy otherwise), pairs it against always buying on the same simulated worlds, prices the
remaining value of perfect information on the gearbox (~$240 even after inspection), and finds the
exact `sound_value` threshold where the choice flips. The full report also includes each policy's
distribution, paired differences and the source ledger behind every number.

## Why Omen

Spreadsheets collapse once assumptions interact over time, and one-off Python Monte Carlo scripts
bury the model under sampling loops, sensitivity sweeps and plotting glue. Omen keeps the model
small and handles the decision analysis for you:

- **Units for your domain.** Declare what you count, scale it exactly, and let the checker do the
  algebra ([below](#units-you-declare)). The prelude has only money and time.
- **Batteries for real models.** Refinements (`Prob`), calendar helpers (`months`, `weekdays`),
  record updates, and stateful `fold`/`scan` pipelines. Returning `(Date, value)` pairs
  automatically produces trajectory fan charts with coupled sample worlds.
- **Automatic sensitivity and value of information.** Draws are keyed by common random numbers so
  policies face the same luck. Every comparison reports paired gains, EVPI ("worth learning first")
  and assumption flip thresholds without extra code.
- **Honest deep uncertainty.** When macro regimes or strategic scenarios have no credible odds,
  declare a `scenario`. Omen keeps results cleanly stratified by scenario or ranks policies under
  robust rules (`Maximin`, `MinimaxRegret`, or `EAdmissible` credal bounds) instead of silently
  smearing made-up weights across them.
- **Live updates from data.** Declare typed `data` hooks and pass JSON snapshots via `--data` so
  models update posteriors and re-evaluate decisions as new observations arrive, without editing
  source code.
- **Fast, deterministic and portable.** Worlds run 64 at a time by default, natively and in the
  browser (WASM SIMD128). `--cache` keeps results between edits in SQLite, and a build with
  `--features jit` adds a Cranelift backend (`--jit`). For a given seed, a model produces the exact
  same bytes in every mode and at every thread count.
- **Guardrails that keep growing models trustworthy.** As a model spans files, dates and policies,
  the type checker tracks the invariants that quietly break hand-rolled simulations:
  - *Units & refinements:* catches `USD + Seat` or out-of-range probabilities at compile time.
  - *Provenance:* every number is tagged as a `fact`, `guess`, `calibrated` value or `preference`
    with its source, so results always carry the assumptions they rest on.
  - *Timing & sensors:* tracks when events happen and when they become observable, so decisions only
    use information available by their date.
  - *Linear resources:* a `linear struct` such as a tax lot or contract allocation is settled
    exactly once, never accidentally double-counted or dropped.

### Units you declare

```omn
unit Seat;
unit Wh;
unit kWh = 1000 * Wh;
unit MWh = 1000 * kWh;

let plan = fact(50.USD, "price list") / 1.Seat;
let power = guess(42.USD, "broker's quote") / 1.MWh;
let used = fact(500.kWh, "meter");
report bill = power * used; // 21 USD: scales cancel by themselves
report total = 1.MWh + used; // 1.5 MWh: the left side sets the unit
report metered = convert(1.MWh, kWh); // 1000 kWh, where a signature wants kWh
```

`plan + used` is a compile error, and so is adding pre-tax to after-tax money. A factor must be an
exact constant, so an exchange rate stays what it is: a value with a source.

### Catching subtle model bugs before they mislead you

In a hand-rolled simulation, it is easy to accidentally condition a decision on hidden or future
state and get an inflated profit estimate. If `used_van.omn` passes `faulty()` directly to `Choose`
instead of the mechanic's `warned()` verdict, Omen flags the timing mismatch and checks in-scope
replacements against the full program:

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

That suggestion is not a heuristic guess: the checker substituted each in-scope candidate into the
program and verified that `warned()` compiles cleanly with zero new errors.

## Built for coding agents

Omen is built to be an ergonomic modeling workspace for AI coding agents as well as interactive
editors.

When an agent (or author) is unsure what expression satisfies a slot's type, unit, provenance and
date constraints, writing a typed hole (`?`) asks the checker to verify real in-scope candidates
against the full program. `Choose(?)` returns:

```text
error[E-TYPE] used_van.omn:18:34
18 |     match decide @ friday Choose(?) {
   |                                  ^ still to be written
This hole needs `Bool`, public by 2030-06-07.
Help: It could be `warned()`, which fits and adds no error.
Guide: omen guide E-TYPE
```

Beyond verified holes, the CLI and output formats are built for tool-use loops:

- **Structured JSON everywhere.** `omen check`, `run`, `test`, `xray` and `fmt` all support
  `--format json` with published JSON Schemas (`Diagnostic`, `RunReport`, `XRay`), giving agents
  stable, parseable diagnostics and results.
- **Offline reference and agent skill.** `omen guide` serves concise reference cards for the whole
  language and every error code locally with no network access, paired with
  [`skills/omen/SKILL.md`](skills/omen/SKILL.md) for agent workflows.
- **Built-in research prioritization.** Every run outputs EVPI, flip thresholds and a source ledger,
  telling an agent which shaky `guess` is actually worth researching next instead of refining
  numbers that cannot change the decision.

Omen also supports exact rational arithmetic (`check exact`) for finite models and exact
decision-theory evaluation (`CDT`, `EDT`, `FDT` with `EU`, `CVaR`, `Maximin`, `MinimaxRegret` and
`EAdmissible`), verified against an eight-problem litmus suite in
[`tests/decision-theory`](tests/decision-theory).

## Interactive browser explorer

[`ui/`](ui/README.md) is a zero-backend static web app that runs `omen-wasm` directly in Web
Workers:

- **X-Ray dependency graph** with variance-weighted edges and full ancestry tracing.
- **Live What-If sliders** on assumptions, streaming fast 250-world drafts while dragging and full
  runs with flip points on release.
- **Trajectory fan charts** (`p05`–`p95`, mean and `Pending` gaps) with coupled sample world paths
  highlighted across panels.
- **JSON snapshot loading** matching `omen run --data`.

```sh
cd ui
./build.sh                                  # build omen-wasm + bundle models
python3 -m http.server -b 127.0.0.1 8000    # open http://127.0.0.1:8000
```

## Try it

You need Rust 1.88 or later.

```sh
cargo install --path crates/omen-cli
omen run examples/used_van.omn --as-of 2030-06-01
omen run examples/saas_runway.omn --as-of 2030-01-01
omen run examples/portfolio_glidepath.omn --as-of 2030-01-01
omen run examples/forecast_sizing.omn --as-of 2030-01-01
omen test examples/port_buffer.omn
omen run tests/corpus/power_contract_composed.omn --as-of 2030-01-01 --cache
omen test tests/decision-theory/01_newcomb.omn
omen xray tests/corpus/power_contract_composed.omn
omen guide                     # the whole language, offline
omen guide E-CLAIRVOYANCE      # one card per error code
```

Start with [`examples`](examples), which are short and commented. There are more models in
[`tests/corpus`](tests/corpus) (four composed ones) and
[`tests/decision-theory`](tests/decision-theory) (eight classic decision-theory problems with exact
answers). To feed external JSON snapshots into a model, see [HOST_ABI.md](docs/spec/HOST_ABI.md).

## Specifications & Development

- Language specs: [GRAMMAR.md](docs/spec/GRAMMAR.md),
  [CORE_CALCULUS.md](docs/spec/CORE_CALCULUS.md),
  [STOCHASTIC_SEMANTICS.md](docs/spec/STOCHASTIC_SEMANTICS.md),
  [DIAGNOSTICS.md](docs/spec/DIAGNOSTICS.md), [HOST_ABI.md](docs/spec/HOST_ABI.md)
- [Decision records](docs/adr), including [ADR 0007](docs/adr/0007-m3-runtime-contracts.md)
  (engine boundaries), [ADR 0008](docs/adr/0008-performance-sqlite-cache-soa-jit.md) (SQLite cache
  and 64-lane SIMD execution), [ADR 0009](docs/adr/0009-holes-and-checked-suggestions.md) (typed
  holes), [ADR 0010](docs/adr/0010-lists-as-data-and-trajectories.md) (tables and trajectories) and
  [ADR 0011](docs/adr/0011-user-and-scaled-units.md) (declared units)
- [OPEN_QUESTIONS.md](OPEN_QUESTIONS.md) (Edition 0 design boundaries) and
  [skills/omen/SKILL.md](skills/omen/SKILL.md) (agent skill)

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo check --target wasm32-unknown-unknown -p omen-wasm
```

[AGENTS.md](AGENTS.md) maps the crates. `omen-testgen` generates random programs and cross-checks
the engine against a second, deliberately simple interpreter. `fuzz/` holds the `cargo fuzz`
targets.

MIT licensed.
