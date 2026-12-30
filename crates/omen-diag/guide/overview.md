# Omen: a language for possible-worlds models with decisions, time, units and sources

```text
omen check ENTRY [--format human|json]
omen run ENTRY --as-of DATE [--data [Hook=]PATH]... [--seed U64] [--worlds N]
omen test ENTRY [--as-of DATE] [--data [Hook=]PATH]... [--seed U64] [--worlds N] [--replay TOKEN]
omen xray ENTRY [--root NAME] [--as-of DATE --worlds N]
omen guide [TOPIC|CODE] [--format human|json]
omen fmt ENTRY [--check]
```

All commands accept `--format`. `check` runs the full static checker without sampling, `test`
runs the checks and `run` simulates the reports. `xray` prints a static graph, and adds
simulated weights when given `--as-of` and `--worlds`.

```omn
fn delay() -> Bool { sample("delay", Bernoulli(guess(0.25, "provisional rate")), now) }
report risk = probability(delay());
check exact calibration { assert_eq(probability(delay()), 0.25) }
```

Topics:

```text
syntax    item forms, types, expressions, precedence
std       every prelude name
effects   effect labels, needs rows, handlers
keys      random draws and coupling
time      epochs, release, horizons
policies  decisions, decision theories, ranking rules
testing   check, reject, coverage, replay
host      data, provide, snapshots, JSON and WASM ABI
```

`omen guide <CODE>` explains a diagnostic, for example `omen guide E-KEY`.
