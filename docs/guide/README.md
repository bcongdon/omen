# Omen modeling guide

For people who write `.omn` models. Read in this order.

| Page | What it covers |
|---|---|
| [tour.md](tour.md) | Build one small model: a draw, a decision, a forecast, a hand check, a report. |
| [modeling-patterns.md](modeling-patterns.md) | Short recipes for units, tax, time series, deadlines, resources and learning. |
| [deep-uncertainty.md](deep-uncertainty.md) | What to do when you have no odds, and how decision theories differ. |
| [data-and-snapshots.md](data-and-snapshots.md) | Feeding records into a model from JSON, CSV and TSV files. |
| [reading-reports.md](reading-reports.md) | What each part of `omen run` and `omen xray` output means. |
| [style.md](style.md) | How to lay out a model so that someone else can trust it. |
| [traps.md](traps.md) | Common mistakes, each with a small example and a fix. |

The tool carries its own reference cards, so they work with no network:

```sh
omen guide                 # commands and the list of topics
omen guide syntax          # one topic
omen guide E-CLAIRVOYANCE  # one diagnostic code
```

For exact rules see the [specifications](../spec/GRAMMAR.md). For finished models see
[examples](../../examples/README.md).
