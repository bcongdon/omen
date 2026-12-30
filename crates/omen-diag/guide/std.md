# std: the prelude

## Types
```text
Unit Bool Int(signed 64-bit) Rat(exact) Real(binary64) String Date
Prob                 0..1
Option<T>            Some(x) | None
List<T>  Map<K,V>  Vec<T,n>
Simplex<N>           Vec<Prob,N> summing to one
Dist<T>              a law, not a draw
By<H,T>              Reached(T) | Pending, with bound H
Series<T>            vintage data hook, read only through as_of_cut
Record<T>            id: String, event: Date, available: Date, value: T
```
## Units
```text
USD
Seconds  Minutes  Hours  Days  Weeks    one dimension; Duration = Days
Month  Year                        separate: their lengths vary
Rate<1/Year>                       alias for the indicated quantity
PreTax<USD>  AfterTax<USD>  RealUSD<2030>    distinct nominal money bases
convert(x, U)                      x in the unit U, as convert(e, kWh) or convert(p, USD / kWh)
```

Declare everything else. A factor is exact and positive, never a value or a marker:

```omn
unit Seat;
unit Wh;
unit kWh = 1000 * Wh;
unit MWh = 1000 * kWh;
unit Power = MWh / Hours;
check exact mixed { assert_eq(1.MWh + 2.kWh, 1002.kWh) }
check exact bill { assert_eq(2.USD / 1.kWh * 1.MWh, 2000.USD) }
```

`+ - < == max min` bring the right side to the unit of the left, and products cancel across
scales. Arguments, results, annotations and list items need the exact unit: use `convert`.
`PreTax` and `AfterTax` also take a declared unit without a factor. Zero fits any unit.
## Constants and constructors
```text
true false ()      Some(x) None      Reached(x) Pending
pi  EULER          Real constants, not available in exact Rat arithmetic
now                the run date, fixed per request
hidden             type annotations only: Bool @ hidden
latent             draw time for undated noise: sample(k, d, latent)
hidden_at(date) -> event time    draw time for a hidden event on that date
Mon Tue Wed Thu Fri Sat Sun      weekday names
```
## Distributions (parameters need sources)
```text
Bernoulli(p: Prob) -> Dist<Bool>
Categorical(outcomes: List<T>, w: Simplex<N>) -> Dist<T>   distinct outcomes, N of them
Beta(a, b) -> Dist<Prob>          positive shapes
Uniform01() -> Dist<Real>         strictly inside (0,1)
UniformInt(a: Int, b: Int) -> Dist<Int>    inclusive
UniformIndex(xs: List<T>) -> Dist<Int>     a position of xs, each as likely
WeightedIndex(xs: List<T>, w: Simplex<N>) -> Dist<Int>     a position of xs, N items
WindowStart(xs: List<T>, count: Int) -> Dist<Int>     where count consecutive items may begin
Normal(m, v)                      v is variance
Gamma(a, b)                       b is rate
Poisson(theta)                    counts
GaussianCopula((d1, d2, ...), matrix) -> Dist<(T1, T2, ...)>     laws that move together
uniform(l: T, h: T)               only inside guess: flat on [l, h]
lognormal90(l: T, h: T)           only inside guess: 5th and 95th percentiles, 0 < l < h
simplex(ps: List<Prob>) -> Simplex<N>      literal list summing to one
```

Draw a row of a table by position, so equal rows stay apart and its fields stay together:

```omn
struct Year { stocks: Prob, bonds: Prob }
let years = fact([Year { stocks: 0.1, bonds: 0.04 }, Year { stocks: 0.4, bonds: 0.02 }], "made up");
fn year() -> Year { years[sample("year", UniformIndex(years), latent)] }
check exact average { assert_eq(expected(year().stocks), 0.25) }
```

## Source markers
Provenance kinds: Fact Calibrated Guess Preference Decision. `decide` introduces Decision.
```text
fact(x: T, "citation") -> T        ground constant with a nonempty citation
guess(x: T, "why") -> T            nonblank rationale
preference(x: T, "why") -> T       nonblank rationale
calibrated(x: T, n: Int, "src") -> T     positive literal n and source
Prob.check(x) -> Option<Prob>      from a dynamic value
```
## Time, lists, numbers
```text
date("YYYY-MM-DD") -> Date         Date - Date is Days
weekdays(a: Date, b: Date, [Mon, Thu]) -> List<Date>    a to b inclusive, empty if b < a
days(x) -> Days  weeks(x) -> Weeks     convert from any unit of time
year(d) month(d) day(d) -> Int     Gregorian parts; day is the day of the month
weekday(d: Date) -> Weekday
months(a: Date, b: Date) -> List<Date>     each first of a month from a to b inclusive
after_tax(gross: PreTax<USD>, rate: Prob) -> AfterTax<USD>    gross * (1 - rate)
by(h, option: Option<T>) -> By<H,T>      Reached(x) iff Some(x) and x <= h
reached(r: By<H,T>) -> Bool
never(r)                           probability of Pending at r's bound
fold(xs: List<X>, z: A, |acc, x| body) -> A      strict left fold
scan(xs: List<X>, z: A, |acc, x| body) -> List<A>      every state after z, one per item
map(xs: List<X>, |x| body) -> List<B>
max(a: T, b: T) -> T   min(a: T, b: T) -> T     like units, or two dates
abs(x: T) -> T
floor(x) ceil(x) round(x)          Int for a plain number, else the same unit; round: ties away from 0
sum(xs: List<T>) -> T   len(xs) -> Int   concat(a, b) -> List<T>     empty sum is 0
xs[i] -> T      get(xs: List<T>, i: Int) -> Option<T>     from 0; None outside
window(xs: List<T>, start: Int, count: Int) -> List<T>     consecutive items, in order
as_of_cut(s: Series<T>, t: Date) -> List<Record<T>>     versions visible at t
peek(x)                            read a linear value's plain fields without using it
```
## Math
```text
exp(x) ln(x) normal_cdf(x) normal_icdf(p) -> Real     plain numbers only
pow(x, y)       exact if y is an integer written in place, as pow(r, 3); else Real
sqrt(x) -> Real        every unit an even number of times: USD*USD gives USD
```
Real results are not available to `check exact`. Outside a domain (`ln(0)`, `normal_icdf(1)`,
a negative base to a fraction) is E-NUMERIC. Results match bit for bit on every platform.
## Effects and processes
```text
sample(key, dist: Dist<T>, event) -> T      keyed draw; event is a date, hidden_at or latent
believe(key, dist: Dist<T>) -> T            hidden keyed draw from a belief
bootstrap_window(key, xs: List<T>, count: Int, event) -> List<T>     one random window of a history
bootstrap_blocks(key, xs: List<T>, block: Int, count: Int, event) -> List<T>    a path of such windows
ar1(key, start: Date, day: Date, rho) -> Real     daily Gaussian AR(1), |rho|<1, day>=start
scenario(Enum) -> Enum             unweighted alternative
observe(w)                         Bool or nonnegative likelihood factor
shadow(Policy, view) -> A          read a policy's action without acting
measure(sensor, key, hidden_value, release: Date) -> T     publish a sensor's output
```

`bootstrap_window` resamples a history in blocks. It draws one start, each as likely, and keeps
the rows whole and in order, so neither the link between columns nor the one between months is
lost. One key per block gives independent blocks:

```omn
struct Month { stocks: Rat, bonds: Rat }
let history = fact([Month { stocks: 0.02, bonds: 0 }, Month { stocks: -0.03, bonds: 0.01 },
    Month { stocks: 0.01, bonds: 0 }, Month { stocks: 0.04, bonds: 0 }], "made-up returns");
let block = guess(2, "months that move together");
fn returns(m: Date) -> Month {
    let half = if month(m) <= block { 0 } else { 1 };
    bootstrap_window(("block", year(m)), history, block, latent)[half]
}
report spring = expected(returns(date("2030-04-01")).stocks);
```

A window longer than its list, or of no items, is E-REFINEMENT where that is known and
E-NUMERIC otherwise. Using a key again with another list, order, count or date is E-KEY.

`scan` keeps the state after each step. A report of `(Date, number)` or `(Int, number)` pairs
with increasing times is a trajectory: the spread at each step and up to 25 whole worlds.
Name a record for the state and project it with `map`:

```omn
struct Pot { month: Date, cash: USD }
let opening = guess(100.USD, "opening balance");
let spend = guess(uniform(5.USD, 15.USD), "monthly spending");
fn path() -> List<Pot> {
    scan(months(now, date("2030-12-01")), Pot { month: now, cash: opening }, |p, m| {
        Pot { ..p, month: m, cash: max(0.USD, p.cash - spend) }
    })
}
report cash = map(path(), |p| (p.month, p.cash));
```

For one fan per action put `by_policy(P, ...)` around the list (`omen guide policies`).

`GaussianCopula` draws several values at once. The matrix is symmetric with ones on its
diagonal and has a row per law. It correlates the normal scores, so each value keeps its own law:

```omn
let link = guess(0.6, "slow months cost more");
fn margin() -> Real {
    let (sales, cost) = sample("month", GaussianCopula(
        (Normal(guess(10, "sales"), guess(4, "spread")), Gamma(guess(9, "shape"), guess(2, "rate"))),
        [[1, -link], [-link, 1]]), latent);
    sales - cost
}
report month = margin();
```

A matrix that no joint law has is E-REFINEMENT where it is known and E-NUMERIC otherwise.

`bootstrap_blocks` makes a path as long as you like from a short history. Block `b` is drawn at
`(key, b)`, so a longer path begins like a shorter one:

```omn
let past = fact([0.02, -0.03, 0.01, 0.04, -0.01], "made-up returns");
let year = fact(12, "months");
fn grown() -> Real { fold(bootstrap_blocks("path", past, 2, year, latent), 1, |w, r| w * (1 + r)) }
report wealth = grown();
```

## Learning
```text
update prior from log using Bernoulli    prior over probabilities: Beta, Categorical, Uniform01
update prior from log using Poisson      prior over nonnegative numbers: Gamma, uniform, Categorical
update prior from log using Normal(v)    prior over the mean, v is the known variance
                                         for a mean in U: log in U, v in U*U
The log is the same in every world: it may not depend on a draw.
```
The result is a law over the prior's values. Beta or Categorical with Bernoulli,
Gamma with Poisson and Normal with Normal stay exact. Other pairs need simulation.

## Handlers, reducers, decisions
```text
expected(x)  probability(b)  mean(dist)          integrate; mean is analytic
variance(x)  stddev(x)             weighted population moments over worlds; stddev is Real
by_scenario(S, x)                                table with one entry per variant
assume_prior(S, weights: Simplex<N>, x)          sourced prior over S
by_policy(Policy, x)                             one entry per action, in the same worlds
under(Theory, Rule, Policy, x)                   compare policy tables
under(Theory, Rule, Grid(Policy, params, candidate), x)    candidate: (param, view) -> action
natural(Policy, x)                 evaluate x with shadows of Policy reading its baseline
oracle(x)                          reveal (benchmarks only)
best(study)                        list of all optimal actions
value(study)                       optimal criterion value
value_of_waiting(a, b)             value(b) - value(a)
compare_actions(Rule, Policy, x)   under(CDT, ...) for x with no linked shadow of Policy
Theory:  CDT  EDT  FDT
Rule:    EU  CVaR(alpha)  Maximin  MinimaxRegret  EAdmissible  EAdmissible(CredalSet)
```
## Inside checks
```text
assert_eq(actual, expected)        final assertion of check exact or always
within(stat, target, tolerance)    correlation(x, y)
monotone_increasing(grid, |p| x)   when(guard, assertion)
```

```omn
let weights = guess(simplex([1 / 2, 1 / 2]), "illustrative prior");
fn coin() -> Bool { sample("coin", Categorical([true, false], weights), now) }
check exact even { assert_eq(probability(coin()), 1 / 2) }
```

A local, parameter or declaration may reuse any name here and hides it. No `split`, `merge` or
`sort_by` yet. Processes are `ar1`, `bootstrap_window` and `bootstrap_blocks`.
