# E-EFFECT: something is left unhandled

A root or a `needs` clause has a leftover effect, a mechanism or provider is missing, or a
`belief` projection is unsupported (only finite enumeration and conjugate cases work).
The diagnostic lists the leftover labels and the handlers for them.

```omn-fragment
enum Act { Go, Stay }
policy Choose(view: Unit) -> Act { Stay }
fn payoff() -> Rat {
    let a = decide @ now Choose(());
    if a == Go { 1 } else { 0 }
}
report r = expected(payoff());
```

`Decide<Choose>` is unhandled: a report will not pick a decision for you. Compare the
candidates:

```omn
enum Act { Go, Stay }
policy Choose(view: Unit) -> Act { Stay }
fn payoff() -> Rat {
    let a = decide @ now Choose(());
    if a == Go { 1 } else { 0 }
}
report r = under(CDT, EU, Choose, payoff());
```

Other repairs: `by_model` for `Model<M>`; `under` or `natural(P, x)` for `Link<P>` left by
a `shadow`; add the label (or `DataOf<f>`) to `needs { ... }`, or remove the clause so it
is inferred; declare the `data` hook.

Traps: replacing `decide` with `shadow` or a constant removes the question. Choosing CDT,
EDT or FDT changes the answer. See `omen guide effects`.
