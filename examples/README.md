# Examples

Every company, number and person here is invented. Read them in this order.

Build once with `cargo build --release -p omen-cli`. Below, `omen` is `target/release/omen`.
Add `--worlds` or `--seed` to vary a run, and use `omen test` to run a file's checks.
The results quoted here are from as-of 2030-01-01, seed 0 and 10,000 worlds.

## 1. [Used van](used_van.omn)

Buy the van on Friday, when a mechanic can look at it first?

Teaches a hidden fact (`believe`), a noisy `sensor`, a `policy` over what you see, and
`compare_actions`.

```sh
omen run examples/used_van.omn --as-of 2030-01-01
```

<!-- omen-test: says omen run examples/used_van.omn --as-of 2030-01-01 | expect: Best: Walk if true else Buy | expect: 1,152 | expect: 481.5 -->
Walking away only on a warning averages 1,152 USD, against 481.5 USD for always buying.

## 2. [Forecast sizing](forecast_sizing.omn)

How much of a flower stall's cash should ride on an amateur's forecast of a dry Saturday?

Teaches learning from a short record (`update`), distrust of that record, `Grid` candidates,
and checks worked out by hand.

```sh
omen run examples/forecast_sizing.omn --as-of 2030-01-01
```

<!-- omen-test: says omen run examples/forecast_sizing.omn --as-of 2030-01-01 | expect: Best: 0.25, -->
The best of the offered stakes is a quarter of the face-value stake.

## 3. [Port buffer](port_buffer.omn)

Castings are on a ship and the port may be jammed. Buy stock, book air freight, or wait?

Teaches declared units, a persistent process (`ar1`), `By` results that may still be pending,
and `reject` blocks that show what the checker refuses.

```sh
omen run examples/port_buffer.omn --as-of 2030-01-01
```

<!-- omen-test: says omen run examples/port_buffer.omn --as-of 2030-01-01 | expect: Best: Clear: Wait, Busy: Buffer, Jammed: Air -->
The best rule waits on a clear bulletin, buys stock when busy and flies parts when jammed.

## 4. [Portfolio glidepath](portfolio_glidepath.omn)

How much of a household's savings should sit in stocks for ten years?

Teaches records, pre-tax and after-tax money, resampling blocks of history, `scan` paths,
fan charts with `by_policy`, and how `EU` and `CVaR` can disagree.

```sh
omen run examples/portfolio_glidepath.omn --as-of 2030-01-01
```

<!-- omen-test: says omen run examples/portfolio_glidepath.omn --as-of 2030-01-01 | expect: Best: Growth, | expect: Best: Cautious, -->
`EU` picks the growth mix. `CVaR` over the worst tenth picks the cautious one.

## 5. [Software company runway](saas_runway.omn)

Stay lean, or hire a sales team now, when nobody will put odds on demand?

Teaches `scenario`, `MinimaxRegret`, `assume_prior`, information value, and reports by
scenario and by policy.

```sh
omen run examples/saas_runway.omn --as-of 2030-01-01
```

<!-- omen-test: says omen run examples/saas_runway.omn --as-of 2030-01-01 | expect: Best: HireEarly, its largest regret | expect: Best: Bootstrap, beats -->
`MinimaxRegret` says hire early. Under the founder's hunch about odds, `EU` says bootstrap.

## Model pages

A `name.view.js` beside a model is a page written for its reader:
[used van](used_van.view.js), [software runway](saas_runway.view.js) and
[portfolio glidepath](portfolio_glidepath.view.js). To preview one, build the engine once and
start the local server:

```sh
./ui/build.sh
node ui/serve.mjs examples/used_van.view.js
```

It listens on 127.0.0.1 only, prints the address, and reloads when the page or model changes.
`--port` picks a port. See the [UI notes](../ui/README.md).

## Larger models

[`tests/corpus/`](../tests/corpus/) holds four composed models that combine many features:

- [Endowment trajectory](../tests/corpus/endowment_trajectory.omn)
- [Offshore commissioning](../tests/corpus/offshore_commissioning.omn)
- [Power contract](../tests/corpus/power_contract_composed.omn)
- [Prediction market Kelly](../tests/corpus/prediction_market_kelly.omn)

## Decision theory

[`tests/decision-theory/`](../tests/decision-theory/) holds eight small games with answers
worked by hand. Run one with `omen test`.

- [Newcomb](../tests/decision-theory/01_newcomb.omn)
- [Smoking lesion](../tests/decision-theory/02_smoking_lesion.omn)
- [Twin prisoner's dilemma](../tests/decision-theory/03_twin_prisoners_dilemma.omn)
- [Ellsberg urn](../tests/decision-theory/04_ellsberg_knightian.omn)
- [Clairvoyance and real options](../tests/decision-theory/05_clairvoyance_and_real_options.omn)
- [Bayesian update](../tests/decision-theory/06_bayesian_update.omn)
- [Conservation and coupling](../tests/decision-theory/07_linear_conservation_and_coupling.omn)
- [Imp and transparent Newcomb](../tests/decision-theory/08_imp_and_transparent_newcomb.omn)
