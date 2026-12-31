# Modeling patterns

Short recipes. Each block is a complete file. All numbers are invented.

## Declare what you count

The built-in units cover money and time. Declare the rest. A scaled unit takes an exact
factor, and the checker converts between scales.

<!-- omen-test: test -->
```omn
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

Write a price as a rate, `6.USD / 1.Jar`. Where a signature wants one scale, use
`convert(x, Gram)`. An exchange rate is not a unit, because it changes. See
[ADR 0011](../adr/0011-user-and-scaled-units.md).

## Keep taxed and untaxed money apart

`PreTax<USD>` and `AfterTax<USD>` do not add. `after_tax` is the way across. Name the type
first so that you can write literals in it.

<!-- omen-test: test -->
```omn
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

A `reject` block is a test that something does not compile.

## Step through months and draw a fan

There are no loops. `scan` walks a list and keeps the state after each item. A report of
`(Date, number)` pairs becomes a fan chart: the spread at each date, plus sample worlds.

<!-- omen-test: run --as-of 2030-01-01 | expect: 2030-12-01 -->
```omn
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

- The key `("wet", m)` gives each month its own draw.
- `uniform(500.USD, 900.USD)` inside `guess` means you do not know the figure. Each world
  picks one value and keeps it for all months.
- The first row is the state after the first month, since `scan` leaves the start out.

## One fan for each choice

Wrap the path in `by_policy` to draw every action in the same worlds. It ranks nothing.

<!-- omen-test: run --as-of 2030-01-01 | expect: policy Small | expect: policy Big -->
```omn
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

## Inputs that move together

Independent draws make bad luck look rarer than it is. A Gaussian copula links several laws
by a correlation and leaves each law as it was.

<!-- omen-test: run --as-of 2030-01-01 | expect: copula -->
```omn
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

The second argument of `Normal` is the variance. The correlation is between the underlying
normal scores, so for a skewed law the ordinary correlation differs a little. See
[ADR 0012](../adr/0012-correlated-inputs.md).

## Resample a history in blocks

When you have records, draw stretches of them. Rows stay whole, so columns stay linked, and
neighbouring weeks stay neighbours.

<!-- omen-test: test -->
```omn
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

`bootstrap_window` draws one run of consecutive rows. `bootstrap_blocks` joins runs until it
has as many rows as you asked for.

## Deadlines

"When does it happen?" can have the answer "not by then". `By<H, T>` holds either
`Reached(x)` or `Pending`, and you have to say what `Pending` costs.

<!-- omen-test: run --as-of 2030-01-01 | expect: Pending -->
```omn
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

`never` is the chance of still waiting at the bound.

## Things that can be used once

A `linear struct` must be used exactly once on every path. Use it for stock, lots and
contracts that must not be sold twice. `peek(x).field` reads a field without using it up.

<!-- omen-test: test -->
```omn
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

## Learn a rate from records

Start with a prior, which is what you believed before looking, and `update` it with a log.
`Beta(1, 1)` is flat: every rate equally likely.

<!-- omen-test: test -->
```omn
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

Six of eight seeds came up, so the flat prior becomes `Beta(7, 3)`. `check estimate` passes
only when the whole 95% interval of the sampled figure is inside the tolerance. To feed real
records in, see [data and snapshots](data-and-snapshots.md).
