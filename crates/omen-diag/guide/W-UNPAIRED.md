# W-UNPAIRED: two alternatives cannot be compared world by world

The alternatives have different target weights (for example an `observe` that depends on
the action) or lack comparable pairs. Paired standard error and win rate are omitted.

```omn
enum Plan { Safe, Bold }
policy Choose(view: Unit) -> Plan { Safe }
fn payoff() -> Real {
    let plan = decide @ now Choose(());
    let u = sample("u", Uniform01(), latent);
    let _ = observe(plan == Safe || u < guess(0.5, "survival odds"));
    u
}
report r = under(CDT, EU, Choose, payoff());
```

Under `Bold` only surviving worlds are kept, so it describes a different population from
`Safe`. A higher mean there may only reflect who was removed.

Decide which question you mean. If failure is an outcome, score it instead of filtering:

```omn
enum Plan { Safe, Bold }
policy Choose(view: Unit) -> Plan { Safe }
fn payoff() -> Real {
    let plan = decide @ now Choose(());
    let u = sample("u", Uniform01(), latent);
    if plan == Safe || u < guess(0.5, "survival odds") { u } else { 0 }
}
report r = under(CDT, EU, Choose, payoff());
```

Trap: subtracting the two means by hand and calling it the effect of the choice.
