# W-NONTERMINATION: some worlds are still pending at the bound

A positive share of weight did not finish by the horizon. It does not mean those worlds
never finish.

```omn
fn finish(h: Date) -> By<Date, Date> {
    let day = date("2030-05-01");
    let ok = sample("ok", Bernoulli(guess(0.8, "pass odds")), day);
    by(h, if ok { Some(day) } else { None })
}
report done = finish(date("2030-06-30"));
```

About 20% are pending. In the report:

- Pending mass is out of all worlds.
- Completed quantiles are conditional on finishing; read them with the denominator.
- An unconditional quantile that lands in Pending stays Pending.

If later dates matter, extend the bound and compare. If the deadline is the question, the
warning is the answer: report the share.

Traps:

- Quoting a median of completed worlds as if it covered everyone.
- Filling `Pending` with the deadline or a guessed date without saying so.
- Comparing two results with different bounds.
