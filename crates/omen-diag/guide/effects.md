# effects

A function's row lists what it still needs from outside. Rows are inferred, including
through imports. An optional `needs { ... }` clause is an upper bound on that row.

| Label | Introduced by | Discharged by |
|---|---|---|
| Sample | sample | expected, probability, or a root |
| Believe | believe | expected, probability, or a root |
| Observe | observe | expected, probability, or a root |
| Data<h> | reading a data hook h | the root: provide fixture or host binding |
| Scenario<S> | scenario(S) | by_scenario, assume_prior, or a robust rule in under |
| Model<M> | model(M) (older spelling of Scenario) | by_model |
| Link<P> | shadow(P, v) | under(..., P, ...) or natural(P, x) |
| DataOf<f> | written in `needs` only: the Data labels of f | same as Data |
| Decide<P> | decide @ t P(v) | under(..., P, ...) |

```omn
data Trials: List<Bool>;
provide Trials = [true, false, true];
fn posterior() -> Dist<Prob> needs { Data<Trials> } {
    let prior = Beta(guess(2, "prior successes"), guess(3, "prior failures"));
    update prior from Trials using Bernoulli
}
fn trial() -> Bool needs { Data<Trials>, Believe, Sample } {
    let p = believe("rate", posterior());
    sample("trial", Bernoulli(p), now)
}
report success = probability(trial());
```

`DataOf<f>` saves listing hooks, including private ones, that a called function reads. It
adds no other label and grants no access to the hooks:

```omn
data Rates: List<Bool>;
provide Rates = [true, false];
fn late() -> Bool { fold(Rates, false, |any, x| any || x) }
fn report_late() -> Bool needs { DataOf<late> } { late() }
report r = report_late();
```

A root (report, check) may simulate Sample, Believe and Observe and bind declared data.
It never picks a scenario, model or decision for you. A check may leave scenarios open and
must then hold in every one; a report may not (E-SCENARIO).

`expected` and `probability` accept only Sample, Believe and Observe as leftovers. Put the
table outside the reducer:

```omn
enum Demand { Low, High }
fn sales() -> Real {
    if scenario(Demand) == Low { guess(10, "slow case") } else { guess(30, "busy case") }
}
report table = by_scenario(Demand, expected(sales()));
```

`expected(by_scenario(Demand, sales()))` is ill-typed because the inner result is a table.

A handler removes a label only. Sources and time bounds of what it handled stay on the
result. Aggregate results cannot feed a policy view. `belief(x | @t)` supports finite
enumeration and recognized conjugate cases only, otherwise E-EFFECT.
Only built-in handlers exist. See E-EFFECT and E-SCENARIO.
