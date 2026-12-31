# Modeling patterns

Here are short, self-contained recipes for common situations you'll run into when writing Omen
models. Every code block below is a complete file (and every figure is invented).

## Declare the units you count in

Omen's built-in units cover money and time (`USD`, `Days`, `Weeks`, and so on); anything else you
want checked statically, you declare yourself. Scaled units take an exact positive factor, and
operators convert between matching scales automatically:

<!-- omen-test: test -->
```rust
unit Jar;
unit Gram;
unit Kilo = 1000 * Gram;

let price = fact(6.USD, "stall price list") / 1.Jar;
let fruit = guess(300.Gram, "last year's batches") / 1.Jar;
let harvest = guess(12.Kilo, "one tree, a middling year");

fn jars() -> Jar { harvest / fruit }
fn takings() -> USD { jars() * price }
report revenue = takings();

check exact forty { assert_eq(jars(), 40.Jar) }
check exact money { assert_eq(takings(), 240.USD) }
```

Write prices as rates (like `6.USD / 1.Jar`). When a function signature asks for one specific scale,
convert explicitly with `convert(x, Gram)`. Exchange rates and prices fluctuate, so they should
always be sourced values rather than fixed unit definitions (see
[ADR 0011](../adr/0011-user-and-scaled-units.md)).

## Keep pre-tax and after-tax money apart

`PreTax<USD>` and `AfterTax<USD>` are distinct nominal units, so you can't accidentally add gross
and net dollars together. `after_tax` is the explicit bridge across, and giving each a short `type`
alias lets you attach them directly to literals:

<!-- omen-test: test -->
```rust
type Gross = PreTax<USD>;
type Net = AfterTax<USD>;

let salary = fact(1000.Gross, "offer letter");
let rate = guess(0.25, "a rough marginal rate");
let savings = fact(500.Net, "bank statement");

fn spendable() -> Net { after_tax(salary, rate) + savings }
report cash = spendable();

check exact total { assert_eq(spendable(), 1250.Net) }
reject "E-UNIT" { salary + savings }
```

Notice the `reject` block at the bottom: it acts as a compile-fail test asserting that adding
`salary` and `savings` continues to fail with `E-UNIT`.

## Step through months and build a fan chart

Omen has no `for` or `while` loops; instead, `scan` walks a list and records the state after each
step. Whenever a `report` evaluates to `List<(Date, T)>`, Omen treats it as a trajectory (producing
per-date quantiles plus sample world paths, which the UI renders as a fan chart):

<!-- omen-test: run --as-of 2030-01-01 | expect: 2030-12-01 -->
```rust
// A vegetable box round, month by month.
struct State { month: Date, cash: USD }
let opening = fact(2000.USD, "bank statement");
let rent = fact(600.USD, "plot and van");
let takings = guess(uniform(500.USD, 900.USD), "a normal month");
fn path() -> List<State> {
    scan(
        months(now, date("2030-12-01")),
        State { month: now, cash: opening },
        |s, m| {
            let wet = sample(("wet", m), Bernoulli(guess(0.2, "washout months")), latent);
            let sold = if wet { takings / 2 } else { takings };
            State { month: m, cash: s.cash + sold - rent }
        }
    )
}
report cash = map(path(), |s| (s.month, s.cash));
```

- Keying the draw by `("wet", m)` gives each month an independent coin flip.
- Putting `uniform(500.USD, 900.USD)` inside `guess` represents parameter uncertainty: each
  simulated world draws one underlying monthly rate and holds it fixed across all months.
- `scan` returns the states *after* each step, so the initial state isn't included as the first row.

## Compare one fan per choice

If you want to inspect trajectories across every candidate action without ranking them, wrap the
path in `by_policy`. Every action gets simulated in the exact same worlds:

<!-- omen-test: run --as-of 2030-01-01 | expect: policy Small | expect: policy Big -->
```rust
struct State { month: Date, cash: USD }
enum Stall { Small, Big }
policy Rent(view: Unit) -> Stall { Small }
let small_fee = fact(20.USD, "market tariff");
let big_fee = fact(45.USD, "market tariff");
let sale = guess(30.USD, "takings per busy hour");

fn opening() -> State { State { month: now, cash: guess(100.USD, "float") } }
fn path(stall: Stall) -> List<State> {
    scan(months(now, date("2030-08-01")), opening(), |s, m| {
        let busy = sample(("busy", m), UniformInt(0, 2), latent);
        let room = if stall == Big { 2 * busy } else { busy };
        let fee = if stall == Big { big_fee } else { small_fee };
        State { month: m, cash: s.cash + room * sale - fee }
    })
}
report fans = by_policy(Rent, map(path(decide @ now Rent(())), |s| (s.month, s.cash)));
```

## Correlated inputs that move together

Treating uncertain variables as independent can make bad-tail outcomes look far rarer than they
really are. `GaussianCopula` ties multiple distributions together with a correlation matrix while
preserving each marginal distribution as written:

<!-- omen-test: run --as-of 2030-01-01 | expect: copula -->
```rust
let link = guess(0.6, "copula: hot days raise both");
fn day() -> Real {
    let (scoops, queue) = sample(
        "day",
        GaussianCopula(
            (
                Normal(guess(200, "scoops sold"), guess(400, "variance")),
                Gamma(guess(4, "shape"), guess(1, "rate"))
            ),
            [[1, link], [link, 1]]
        ),
        latent
    );
    scoops - guess(5, "sales lost per queuing person") * queue
}
report margin = day();
```

Two details to keep in mind: the second parameter of `Normal` is variance (not standard deviation),
and the correlation applies to the underlying normal scores -- so for skewed marginals like `Gamma`,
the resulting Pearson correlation will differ slightly (see
[ADR 0012](../adr/0012-correlated-inputs.md)).

## Resample historical data in blocks

When you have historical records and want to preserve both contemporaneous columns and short-term
autocorrelation, draw contiguous windows of whole rows rather than shuffling individual values:

<!-- omen-test: test -->
```rust
struct Week { sales: Rat, waste: Rat }
let history = fact(
    [
        Week { sales: 120, waste: 9 },
        Week { sales: 95, waste: 14 },
        Week { sales: 130, waste: 6 },
        Week { sales: 110, waste: 11 },
        Week { sales: 80, waste: 20 },
        Week { sales: 125, waste: 8 }
    ],
    "invented till records"
);
let pair = fact(2, "weeks that tend to go together");
let season = fact(8, "weeks in the season");

fn net(weeks: List<Week>) -> Rat { fold(weeks, 0, |total, w| total + w.sales - w.waste) }
fn one_block() -> Rat { net(bootstrap_window("block", history, pair, latent)) }
fn whole_season() -> Rat { net(bootstrap_blocks("season", history, pair, season, latent)) }

report fortnight = one_block();
report eight_weeks = whole_season();
check always eight { len(bootstrap_blocks("season", history, pair, season, latent)) == season }
```

`bootstrap_window` draws a single contiguous stretch of rows, while `bootstrap_blocks` chains
random blocks together until it reaches the requested length.

## Deadlines that may never be met

When you ask "when does X happen?", one honest answer is "not before the deadline." Omen models
this with `By<H, T>`, whose values are either `Reached(x)` or `Pending` -- forcing you to handle
the unfinished case explicitly instead of silently dropping it:

<!-- omen-test: run --as-of 2030-01-01 | expect: Pending -->
```rust
let start = date("2030-03-01");
let due = date("2030-03-29");

fn arrives() -> By<Date, Date> {
    let days = weekdays(start, due, [Mon, Wed, Fri]);
    let found = fold(days, None, |seen, day| {
        match seen {
            Some(d) => seen,
            None => if sample(("post", day), Bernoulli(guess(0.15, "per delivery")), day) {
                Some(day)
            } else {
                None
            }
        }
    });
    by(due, found)
}
fn late_fee() -> USD {
    match arrives() {
        Reached(_) => 0.USD,
        Pending => fact(40.USD, "venue rules")
    }
}
report parcel = arrives();
report missing = never(arrives());
report fee = expected(late_fee());
```

`never(arrives())` reports the probability of still being `Pending` at the bound.

## Resources that can only be used once

Declaring a `linear struct` guarantees that every instance is consumed exactly once along every
execution path. This is handy for inventory lots, batches, or contracts that shouldn't be double-
counted or silently discarded (and `peek(x).field` lets you inspect an unrestricted field without
consuming the value):

<!-- omen-test: test -->
```rust
unit Loaf;
linear struct Batch { loaves: Loaf, cost: USD }

let price = fact(5.USD, "chalkboard") / 1.Loaf;
facts "this morning's bake, invented" {
    let baked = 12.Loaf;
    let flour = 18.USD;
}

fn sell(batch: Batch) -> USD {
    let Batch { loaves, cost } = batch;
    loaves * price - cost
}
fn morning() -> USD { sell(Batch { loaves: baked, cost: flour }) }

check exact margin { assert_eq(morning(), 42.USD) }
reject "E-LINEAR" {
    let batch = Batch { loaves: baked, cost: flour };
    sell(batch) + sell(batch)
}
```

## Update a rate from observed data

To learn from a log of outcomes, start with an explicit prior and `update` it against a `data`
hook. Here `Beta(1, 1)` is a uniform prior (every probability between 0 and 1 equally plausible):

<!-- omen-test: test -->
```rust
data Germinated: List<Bool>;
provide Germinated = [true, true, false, true, true, true, false, true];

fn rate() -> Dist<Prob> needs { Data<Germinated> } {
    let prior = Beta(guess(1, "flat: successes"), guess(1, "flat: failures"));
    update prior from Germinated using Bernoulli
}
fn next_seed() -> Bool { sample("seed", Bernoulli(believe("rate", rate())), latent) }

report germination = rate();
check exact counts { assert_eq(rate(), Beta(7, 3)) }
check estimate next { within(probability(next_seed()), fact(0.7, "7 / 10"), fact(0.02, "slack")) }
```

With six successes in eight trials, the conjugate update produces `Beta(7, 3)` analytically.
`check estimate` passes only when the entire 95% confidence interval of the simulated statistic
falls inside the requested tolerance band. To feed real files in at runtime instead of using an
in-source `provide` fixture, see [data and snapshots](data-and-snapshots.md).
