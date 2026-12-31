# Reading reports

To see what every section of `omen run` and `omen xray` actually tells you, let's walk through the
full output of [`examples/party_tent.omn`](../../examples/party_tent.omn) (from the
[tour](tour.md)): deciding whether to rent a tent for Saturday's garden party given Thursday
evening's forecast.

## Header and headline summary

```text
$ omen run examples/party_tent.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model e9509253

party_tent.party
  Best: Tent if true else Open, beats always Tent by 76.32 USD (win 56.5%)
  Worth learning first: rain (worth about 64.76 USD)
  Flips to always Tent or Tent if true else Open if bulletin (rainy Saturdays it calls) goes below
    about 0.42
```

The first line pins everything needed to reproduce the run: the as-of date, RNG seed, number of
simulated worlds (each **world** is one complete imagined future), and a short digest of the model.
Right below it, the headline summary gives you the recommended plan, which unknown is most worth
learning first, and the closest flip point where the recommendation changes.

## Outcomes

```text
$ omen run examples/party_tent.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model e9509253
...
  unit USD
  policy                    mean     se   p05   p25   p50   p75   p95
  always Tent               -200      0  -200  -200  -200  -200  -200
  Open if true else Tent    -312  2.777  -800  -200  -200  -200     0
  Tent if true else Open  -123.7  1.969  -800  -200     0     0     0
  always Open             -235.7  3.647  -800  -800     0     0     0
```

Each row summarizes one candidate policy. `mean` is the average across worlds, and the percentiles
(`p05` through `p95`) show the shape of outcomes -- notice that even the best policy still loses
$800 in its `p05` tail, which is the case where Saturday rains despite a clear Thursday forecast.

`se` is the standard error from finite Monte Carlo sampling (essentially, a rough measure of how
noisy the mean is -- the true expectation usually sits within about two standard errors). For
example, `always Open` has an exact cost of -$240, while this 10,000-world sample lands at -$235.7.
Cutting sampling noise in half takes 4× as many worlds (`--worlds 40000`), or you can eliminate it
entirely on finite models with `check exact`.

## Paired differences

```text
$ omen run examples/party_tent.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model e9509253
...
paired differences (common random numbers)
  party_tent.party: Tent if true else Open minus
  policy                   mean     se    win    tie   pairs
  always Tent             76.32  1.969  56.5%  37.4%  10,000
  Open if true else Tent  188.3  3.144  79.8%   0.0%  10,000
  always Open               112  2.777  23.4%  62.6%  10,000
```

Every candidate plan is evaluated against the exact same simulated Saturdays and forecast errors
(common random numbers). Subtracting outcomes world by world lets shared luck cancel out: against
`always Open`, the paired difference has an `se` of 2.78, whereas comparing two independent
simulations of the same size would have an `se` around 4.1.

`win` is the share of worlds where the winning plan strictly beat that row, `tie` is where they
produced the exact same outcome, and the remainder are losses. Keep in mind that pairing depends on
[stable keys](style.md#keys): if two policies draw under different keys, they stop facing the same
world.

## Value of information (EVPI)

```text
$ omen run examples/party_tent.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model e9509253
...
leverage: Research
  party_tent.party
  rank  source   EVPI  interval        unit  sweep
     1  rain    64.76  [61.88, 67.58]  USD
```

EVPI (expected value of perfect information) tells you how much better you'd do on average if you
could learn an uncertain input before committing -- which puts a clean upper bound on what any
investigation or experiment is worth. Omen computes EVPI for `believe` draws, range-valued guesses
(`guess(uniform(..))` or `guess(lognormal90(..))`), and scenarios weighted by `assume_prior`, under
`EU`, `CVaR`, and `MinimaxRegret`.

Leverage rows are grouped into four buckets:

- **Research:** Learning this input would genuinely improve your decision.
- **Ignore:** Even the upper end of the EVPI interval is negligible compared to outcome spread.
- **Reflect:** A `preference` that swings the choice -- no data resolves it, you just have to think
  about what you care about.
- **Unresolved:** Omen couldn't assign an EVPI (typically because the input is a fixed scalar
  guess rather than a distribution); inspect its flip sweep instead.

(A slightly negative EVPI estimate is just sampling noise.)

## Flip points

```text
$ omen run examples/party_tent.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model e9509253
...
leverage: Unresolved
  party_tent.party
  rank  source                                 EVPI  interval  unit  sweep
     -  spoiled                                   -  -         USD   no flip ×0.5 to ×2
     -  rain (June rain rate in recent years)     -  -         USD   flips
     -  bulletin (dry Saturdays it calls wet)     -  -         USD   no flip ×0.5 to ×2
     -  bulletin (rainy Saturdays it calls)       -  -         USD   flips
  flip rain (June rain rate in recent years): Tent if true else Open to always Tent between 0.5297
    and 0.5437
  flip bulletin (rainy Saturdays it calls): Tent if true else Open to always Tent or Tent if true
    else Open between 0.415 and 0.43
```

For each scalar input, Omen sweeps it across multipliers from 0.5× to 2× (using 1,000 worlds) and
brackets any point where the optimal policy changes. Take "no flip" with the right caveat: it only
says that moving *that single constant* across the valid part of `[0.5×, 2×]` didn't change the
winner (for probabilities, factors that would exceed 1 aren't tested). Two assumptions shifting
together can still flip the decision. If you're iterating quickly, `--no-sweeps` skips this phase.

## Sources and variance

```text
$ omen run examples/party_tent.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model e9509253
...
sources
  Decision  party_tent.Choose                   choice made by Choose
  Fact      party_tent.tent_price#value         rental shop's quote
  Guess     party_tent.spoiled#value            food and chairs ruined by rain
  Guess     party_tent.rain#body/arg1/arg0      June rain rate in recent years
  Guess     party_tent.bulletin#body/arg0/else  dry Saturdays it calls wet
  Guess     party_tent.bulletin#body/arg0/then  rainy Saturdays it calls
```

The `sources` ledger lists every assumption, citation, and decision backing the output -- if you
share a result with someone else, include this ledger alongside it. Just above it, the `variance`
table estimates how much of the outcome's spread each uncertain input explains.

## Scenarios, deadlines, and fan charts

[`examples/saas_runway.omn`](../../examples/saas_runway.omn) exercises all three together:

```text
$ omen run examples/saas_runway.omn --as-of 2030-01-01
omen run  as of 2030-01-01  seed 0  10,000 worlds  model 925ef53d
...
saas_runway.profit [Demand=Soft]
  unit Date
  by 2031-12-01
  policy     mean  se  completed  Pending  quantiles            p05         p25         p50         p75         p95
  Bootstrap     -   -      22.4%    77.6%  of all        2031-03-01     Pending     Pending     Pending     Pending
                                           of completed  2030-11-01  2031-04-01  2031-07-01  2031-10-01  2031-12-01
...
```

- `[Demand=Soft]` labels a **stratum** (one scenario cell); strata are never silently pooled.
- `Pending` is the share of worlds that still hadn't reached the milestone by the horizon (which is
  not the same as "never"). `of all` orders `Pending` after every date, while `of completed`
  conditions on the worlds that did finish -- so always read the `of completed` row alongside the
  `Pending` percentage so you don't fool yourself.

Trajectories render as a date-indexed quantile table in the terminal:

```text
$ omen run examples/saas_runway.omn --as-of 2030-01-01
omen run  as of 2030-01-01  seed 0  10,000 worlds  model 925ef53d
...
saas_runway.cash [Demand=Soft]
  policy Bootstrap
  unit USD
  13 of 24 steps
  at             mean      p05      p25      p50      p75      p95
  2030-01-01  579,374  578,803  579,074  579,312  579,596  580,155
...
```

Note that each row is a cross-sectional slice across all worlds on that date, not a single
trajectory (the `p05` column isn't necessarily the same world from month to month).

## Inspecting structure with `omen xray`

`omen xray` prints the dependency graph behind a report; passing `--as-of` annotates nodes with
simulated summaries:

```text
$ omen xray examples/party_tent.omn --as-of 2030-06-01 --worlds 10000
report:party_tent.party: 14 nodes, 17 edges, 10000 worlds as of 2030-06-01, seed 0
...
#10 measure party_tent.bulletin @ 2030-06-06
...
```

`hidden` marks values no policy is allowed to read directly, and edges marked `~` represent
non-causal links (such as information or evidence edges).

## Interactive Model Pages

If you want to explore a model visually with sliders and charts, adding a `name.view.js` beside
`name.omn` opens it as an interactive browser page backed by the exact same WASM engine. See
[ui/README.md](../../ui/README.md) for how to build and preview one locally.
