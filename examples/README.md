# Examples

Every company, figure, and scenario in these models is invented. If you're reading through them to
get a feel for Omen, the order below ramps up gradually from a single forecast to multi-year
trajectories and scenario ambiguity.

Build the CLI once with `cargo build --release -p omen-cli` (below, `omen` refers to
`target/release/omen`). You can pass `--worlds` or `--seed` to vary any run, and `omen test` runs
the checks embedded in each file. The numbers quoted below use `--as-of 2030-01-01`, seed 0, and
10,000 worlds.

## 1. [Party tent](party_tent.omn)

Should you rent a tent for Saturday's garden party, given a weather forecast that arrives on
Thursday evening?

A compact starting point covering a hidden state (`believe`), a noisy `sensor`, a `policy` over the
forecast, `compare_actions`, and exact hand-checked tests (`check exact`).

```sh
omen run examples/party_tent.omn --as-of 2030-01-01
```

[playground](https://bcongdon.github.io/omen/#party_tent)

<!-- omen-test: says omen run examples/party_tent.omn --as-of 2030-01-01 | expect: Best: Tent if true else Open | expect: 76.32 USD -->
Following the Thursday forecast beats always renting a tent by about 76.32 USD on average.

## 2. [Used van](used_van.omn)

Should you buy a used van on Friday after a mechanic takes it for a ten-minute test drive?

Similar structure to `party_tent.omn`, paired with an interactive browser Model Page
([`used_van.view.js`](used_van.view.js)) that includes a custom SVG illustration.

```sh
omen run examples/used_van.omn --as-of 2030-01-01
```

[playground](https://bcongdon.github.io/omen/#used_van)

<!-- omen-test: says omen run examples/used_van.omn --as-of 2030-01-01 | expect: Best: Walk if true else Buy | expect: 1,152 | expect: 481.5 -->
Walking away on a warning averages 1,152 USD, compared to 481.5 USD for always buying.

## 3. [Forecast sizing](forecast_sizing.omn)

How much of a flower stall's cash should ride on an amateur forecaster's call of a dry Saturday?

Introduces Bayesian updating from a short track record (`update`), discounting a small sample,
`Grid` candidate search, and exact sanity checks.

```sh
omen run examples/forecast_sizing.omn --as-of 2030-01-01
```

[playground](https://bcongdon.github.io/omen/#forecast_sizing)

<!-- omen-test: says omen run examples/forecast_sizing.omn --as-of 2030-01-01 | expect: Best: 0.25, -->
Across the candidate grid, staking a quarter of the face-value amount comes out ahead.

## 4. [Port buffer](port_buffer.omn)

Castings are on a ship and the port may be congested: should you wait, buy local buffer stock, or
book air freight?

Covers user-declared units, persistent delays (`ar1`), `By` deadlines that may remain `Pending`,
and `reject` blocks verifying errors the type checker must refuse.

```sh
omen run examples/port_buffer.omn --as-of 2030-01-01
```

[playground](https://bcongdon.github.io/omen/#port_buffer)

<!-- omen-test: says omen run examples/port_buffer.omn --as-of 2030-01-01 | expect: Best: Clear: Wait, Busy: Buffer, Jammed: Air -->
The optimal policy waits on a clear bulletin, buys buffer stock when busy, and flies parts when
jammed.

## 5. [Portfolio glidepath](portfolio_glidepath.omn)

What share of a household's savings should stay in stocks over a ten-year horizon?

Demonstrates records, `PreTax` vs `AfterTax` money, block-bootstrapping historical returns, `scan`
trajectories, fan charts via `by_policy`, and a concrete case where `EU` and `CVaR` disagree.

```sh
omen run examples/portfolio_glidepath.omn --as-of 2030-01-01
```

[playground](https://bcongdon.github.io/omen/#portfolio_glidepath)

<!-- omen-test: says omen run examples/portfolio_glidepath.omn --as-of 2030-01-01 | expect: Best: Growth, | expect: Best: Cautious, -->
`EU` favors the growth allocation, whereas `CVaR` over the worst tenth favors the cautious one.

## 6. [Software company runway](saas_runway.omn)

Should a small software company stay lean or hire a sales team now, when nobody can put honest odds
on market demand?

Combines unweighted `scenario` axes, `MinimaxRegret`, `assume_prior`, value of information, and
reports stratified by both scenario and policy.

```sh
omen run examples/saas_runway.omn --as-of 2030-01-01
```

[playground](https://bcongdon.github.io/omen/#saas_runway)

<!-- omen-test: says omen run examples/saas_runway.omn --as-of 2030-01-01 | expect: Best: HireEarly, its largest regret | expect: Best: Bootstrap, beats -->
`MinimaxRegret` recommends hiring early, while `EU` under the founder's assumed prior favors
bootstrapping.

## Model pages

Dropping a `name.view.js` file beside a model creates a tailored browser view for decision makers:
see [party tent](party_tent.view.js), [used van](used_van.view.js), [software
runway](saas_runway.view.js), and [portfolio glidepath](portfolio_glidepath.view.js). To preview one
locally, build the WASM bundle once and run the dev server:

```sh
./ui/build.sh
node ui/serve.mjs examples/used_van.view.js
```

It binds to `127.0.0.1` only, prints the local URL, and reloads automatically on save (pass
`--port` to choose a port). See the [UI notes](../ui/README.md) for more.

## Larger models

[`tests/corpus/`](../tests/corpus/) holds four composed models combining multiple features:

- [Endowment trajectory](../tests/corpus/endowment_trajectory.omn) ([playground](https://bcongdon.github.io/omen/#endowment_trajectory))
- [Offshore commissioning](../tests/corpus/offshore_commissioning.omn) ([playground](https://bcongdon.github.io/omen/#offshore_commissioning))
- [Power contract](../tests/corpus/power_contract_composed.omn) ([playground](https://bcongdon.github.io/omen/#power_contract_composed))
- [Prediction market Kelly](../tests/corpus/prediction_market_kelly.omn) ([playground](https://bcongdon.github.io/omen/#prediction_market_kelly))

## Decision theory

[`tests/decision-theory/`](../tests/decision-theory/) contains eight classic problems with
hand-worked analytical checks (run any of them with `omen test`):

- [Newcomb](../tests/decision-theory/01_newcomb.omn) ([playground](https://bcongdon.github.io/omen/#01_newcomb))
- [Smoking lesion](../tests/decision-theory/02_smoking_lesion.omn) ([playground](https://bcongdon.github.io/omen/#02_smoking_lesion))
- [Twin prisoner's dilemma](../tests/decision-theory/03_twin_prisoners_dilemma.omn) ([playground](https://bcongdon.github.io/omen/#03_twin_prisoners_dilemma))
- [Ellsberg urn](../tests/decision-theory/04_ellsberg_knightian.omn) ([playground](https://bcongdon.github.io/omen/#04_ellsberg_knightian))
- [Clairvoyance and real options](../tests/decision-theory/05_clairvoyance_and_real_options.omn) ([playground](https://bcongdon.github.io/omen/#05_clairvoyance_and_real_options))
- [Bayesian update](../tests/decision-theory/06_bayesian_update.omn) ([playground](https://bcongdon.github.io/omen/#06_bayesian_update))
- [Conservation and coupling](../tests/decision-theory/07_linear_conservation_and_coupling.omn) ([playground](https://bcongdon.github.io/omen/#07_linear_conservation_and_coupling))
- [Imp and transparent Newcomb](../tests/decision-theory/08_imp_and_transparent_newcomb.omn) ([playground](https://bcongdon.github.io/omen/#08_imp_and_transparent_newcomb))
