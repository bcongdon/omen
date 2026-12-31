# Omen modeling guide

This guide is for people writing `.omn` models. The pages are meant to be read roughly in order,
though it's also easy to jump straight to a topic once you have the basics down.

| Page | What it covers |
|---|---|
| [tour.md](tour.md) | Build one small model from scratch: a draw, a decision, a forecast, a hand check, and a report. |
| [modeling-patterns.md](modeling-patterns.md) | Practical recipes for units, tax, time series, deadlines, linear resources, and Bayesian updating. |
| [deep-uncertainty.md](deep-uncertainty.md) | Modeling without probabilities (`scenario`, `credal`), plus how `CDT`, `EDT`, and `FDT` differ. |
| [data-and-snapshots.md](data-and-snapshots.md) | Supplying external records from CSV, TSV, and JSON snapshots (including vintage series). |
| [reading-reports.md](reading-reports.md) | Walking through each section of `omen run` and `omen xray` output. |
| [style.md](style.md) | Conventions for laying out models, naming keys, and keeping assumptions honest. |
| [traps.md](traps.md) | Common mistakes and compiler errors, each with a minimal reproducer and fix. |

The CLI also ships with offline reference cards so you don't need a browser or network connection
while editing:

```sh
omen guide                 # commands and the list of topics
omen guide syntax          # one topic
omen guide E-CLAIRVOYANCE  # one diagnostic code
```

For formal rules, see the [specifications](../spec/GRAMMAR.md). For complete worked models, see
[examples](../../examples/README.md).
