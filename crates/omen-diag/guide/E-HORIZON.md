# E-HORIZON: a censored result is treated as a plain value

`By<H,T>` is `Reached(x)` or `Pending`. It cannot be used as `T`, reduced as a number, or
pooled with results that have a different bound.

```omn-fragment
let deadline = date("2030-06-30");
fn finish() -> By<Date, Date> { by(deadline, Some(date("2030-03-01"))) }
fn early() -> Bool { finish() < date("2030-04-01") }
```

Say what `Pending` means for this question:

```omn
let deadline = date("2030-06-30");
fn finish() -> By<Date, Date> { by(deadline, Some(date("2030-03-01"))) }
fn early() -> Bool {
    match finish() {
        Reached(d) => d < date("2030-04-01"),
        Pending => false
    }
}
```

`false` is right here only because the cutoff is before the bound, so anything pending is
not early. `reached(r)` and `never(r)` report completion without unwrapping.

Traps:

- `Pending => deadline` turns "not yet" into "done on the last day" and lowers the mean.
- Averaging only `Reached` worlds drops the slow ones. Always show the pending mass next
  to any completed-only figure.
- A mean date needs an explicit loss value for the censored worlds.
