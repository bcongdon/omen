# Reading reports

We use the forecast model from the [tour](tour.md): rent a tent or not, with an imperfect
forecast on Thursday.

<!-- omen-test: name forecast.omn -->
```omn
let thursday = date("2030-06-06");
let tent_price = fact(200.USD, "rental shop's quote");
let spoiled = guess(800.USD, "food and hired chairs, if it rains on them");

fn rain() -> Bool { believe("rain", Bernoulli(guess(0.3, "this month in recent years"))) }
sensor bulletin(wet: Bool) -> Bool because "the Thursday evening forecast" {
    Bernoulli(if wet {
        guess(0.8, "rainy days it calls")
    } else {
        guess(0.2, "dry days it calls wet")
    })
}
fn warned() -> Bool { measure(bulletin, "bulletin", rain(), thursday) }

enum Cover { Tent, Open }
policy Plan(warned: Bool) -> Cover {
    if warned { Tent } else { Open }
}
fn cost(cover: Cover) -> USD {
    match cover {
        Tent => tent_price,
        Open => if rain() { spoiled } else { 0.USD }
    }
}
report party = compare_actions(EU, Plan, -cost(decide @ thursday Plan(warned())));
```

## The header and the summary

```text
$ omen run forecast.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model c1f593d2

forecast.party
  Best: Tent if true else Open, beats always Tent by 74.7 USD (win 55.7%)
  Worth learning first: rain (worth about 65.7 USD)
  Flips to always Tent if rain (this month in recent years) goes above about 0.59
```

The header is what repeats the run: date, seed, worlds and a digest of the model. A **world** is
one complete imagined future. The summary names the best plan, what is worth finding out, and
where the advice changes.

## Outcomes

```text
$ omen run forecast.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model c1f593d2
...
  unit USD
  policy                    mean     se   p05   p25   p50   p75   p95
  always Tent               -200      0  -200  -200  -200  -200  -200
  Open if true else Tent  -313.1  2.797  -800  -200  -200  -200     0
  Tent if true else Open  -125.3  1.969  -800  -200     0     0     0
  always Open             -238.4  3.659  -800  -800     0     0     0
```

One row per plan. `mean` is the average. `p05` is the value that 5% of worlds fall at or
below, so `p05` and `p95` bracket the middle 90%. The best plan still loses 800 in its bad
tail: it is the rain nobody warned of.

`se` is the standard error, the size of the Monte Carlo noise from sampling a finite number
of worlds. A mean is usually within two of them of the true value. By hand, always Open
costs 240 and the report says 238.4. To cut the noise in half, run four times as many worlds
with `--worlds 40000`. To remove it, use `check exact` on a finite model.

## Paired differences

```text
$ omen run forecast.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model c1f593d2
...
paired differences (common random numbers)
  forecast.party: Tent if true else Open minus
  policy                   mean     se    win    tie   pairs
  always Tent              74.7  1.969  55.7%  38.1%  10,000
  Open if true else Tent  187.8  3.164  79.4%   0.0%  10,000
  always Open             113.1  2.797  23.7%  61.9%  10,000
```

Every plan is run in the same worlds, with the same rain and the same forecast errors. This
is called common random numbers. It lets the report subtract one plan from another world by
world, so luck that hits both cancels. Against always Open, the difference has an error of
2.8. Comparing two independent runs would give about 4.2 from the same number of worlds.

`win` is the share of worlds where the best plan did strictly better than that row. `tie` is
the share where they did the same. The rest are losses.

Pairing depends on [stable keys](style.md#keys). If two plans draw under different keys, they
are no longer facing the same luck.

## Value of information

```text
$ omen run forecast.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model c1f593d2
...
leverage: Research
  forecast.party
  rank  source  EVPI  interval        unit  sweep
     1  rain    65.7  [62.92, 69.02]  USD
```

EVPI, the expected value of perfect information, is how much better the best plan would do on
average if you knew this input before choosing. It caps what any study of it is worth. It is reported for `believe` draws and for constants written `guess(uniform(..))` or
`guess(lognormal90(..))`, and for a scenario given odds by `assume_prior`, under `EU`,
`CVaR` and `MinimaxRegret`.

The heading sorts the inputs:

- **Research**: knowing it would pay.
- **Ignore**: even the top of its interval is tiny next to the spread of outcomes.
- **Reflect**: a `preference` that changes the answer. No study settles it. Think it over.
- **Unresolved**: no value could be given, often because the input is a plain number. Look
  at its sweep.

A slightly negative estimate is sampling error.

## Flip points

```text
$ omen run forecast.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model c1f593d2
...
leverage: Unresolved
  forecast.party
  rank  source                             EVPI  interval  unit  sweep
     -  spoiled                               -  -         USD   no flip ×0.5 to ×2
     -  rain (this month in recent years)     -  -         USD   flips
     -  bulletin (dry days it calls wet)      -  -         USD   no flip ×0.5 to ×2
     -  bulletin (rainy days it calls)        -  -         USD   no flip ×0.5 to ×1.25
  flip rain (this month in recent years): Tent if true else Open to always Tent between 0.5859 and
    0.6
```

A sweep multiplies one constant by factors from a half to two, in 1,000 worlds, and narrows
down where the best plan changes. Read "no flip" narrowly. It means no change across the
factors tried, moving this one number with all the others fixed. A factor that would push a
probability past 1 is not tried, so the range can be shorter. Two inputs moving together can
still change the answer. `--no-sweeps` skips this step.

## Sources

```text
$ omen run forecast.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model c1f593d2
...
sources
  Decision  forecast.Plan                     choice made by Plan
  Fact      forecast.tent_price#value         rental shop's quote
  Guess     forecast.spoiled#value            food and hired chairs, if it rains on them
  Guess     forecast.rain#body/arg1/arg0      this month in recent years
  Guess     forecast.bulletin#body/arg0/else  dry days it calls wet
  Guess     forecast.bulletin#body/arg0/then  rainy days it calls
```

Everything the numbers rest on. Show it with any result you pass on.
The `variance` section says how much of the outcome's spread each input explains.

## Scenarios, deadlines and fans

[`saas_runway.omn`](../../examples/saas_runway.omn) has all three.

```text
$ omen run examples/saas_runway.omn --as-of 2030-01-01
omen run  as of 2030-01-01  seed 0  10,000 worlds  model 41dcbe52
...
saas_runway.profit [Demand=Soft]
  unit Date
  by 2031-12-01
  policy     mean  se  completed  Pending  quantiles            p05         p25         p50         p75         p95
  Bootstrap     -   -      22.4%    77.6%  of all        2031-03-01     Pending     Pending     Pending     Pending
                                           of completed  2030-11-01  2031-04-01  2031-07-01  2031-10-01  2031-12-01
...
```

`[Demand=Soft]` marks a **stratum**: the results inside one scenario. Strata are never
averaged together.

`Pending` is the share of worlds still waiting at the deadline, which is not the same as
never. `of all` counts those worlds as later than any date. `of completed` looks only at
worlds that finished, which flatters the plan, so read it next to the Pending share.

A fan chart is printed as a table of dates:

```text
$ omen run examples/saas_runway.omn --as-of 2030-01-01
omen run  as of 2030-01-01  seed 0  10,000 worlds  model 41dcbe52
...
saas_runway.cash [Demand=Soft]
  policy Bootstrap
  unit USD
  13 of 24 steps
  at             mean      p05      p25      p50      p75      p95
  2030-01-01  579,374  578,803  579,074  579,312  579,596  580,155
...
```

Each row is the spread across worlds on that date. It is not one world's path: the `p05`
column can jump between worlds from row to row. The terminal shows a subset of the steps.

## X-Ray

`omen xray` shows how the model is wired: what each result depends on. Given a date it
adds simulated summaries.

```text
$ omen xray forecast.omn --as-of 2030-06-01 --worlds 10000
report:forecast.party: 14 nodes, 17 edges, 10000 worlds as of 2030-06-01, seed 0
...
#10 measure forecast.bulletin @ 2030-06-06
...
```

`hidden` marks values no policy may read. Edges marked `~` are not causes.

## Model pages

A `name.view.js` file beside `name.omn` is a web page for that model, with sliders and
charts, running the same engine. See [ui/README.md](../../ui/README.md) for
how to build it and preview a page.
