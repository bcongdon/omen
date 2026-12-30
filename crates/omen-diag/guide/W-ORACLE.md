# W-ORACLE: a benchmark used information nobody has at decision time

`oracle(x)` reveals a future or hidden value. Every ranking that depends on it is labeled.
It shows what perfect information would be worth, not what you can achieve.

```omn
enum Trade { Buy, Pass }
let later = date("2030-02-01");
fn good() -> Bool { sample("demand", Bernoulli(guess(0.5, "even")), later) }
policy Invest(view: Bool) -> Trade {
    if view { Buy } else { Pass }
}
fn gain(a: Trade) -> Rat {
    if a == Pass {
        0
    } else {
        if good() { fact(8, "upside") } else { -fact(6, "downside") }
    }
}
fn blind() -> Rat { gain(decide @ now Invest(false)) }
fn informed() -> Rat { gain(decide @ now Invest(oracle(good()))) }
check exact ceiling {
    assert_eq(value(under(CDT, EU, Invest, informed())) - value(under(CDT, EU, Invest, blind())), 3)
}
```

Here 3 is an upper bound on what learning demand could add, before any cost.

Traps:

- Presenting the informed value or table as a plan.
- Treating it as the value of waiting: waiting gives the same only with identical
  information and unchanged payoffs and choices. Use `value_of_waiting` for that.
- Hiding `oracle` in a helper. The requirement and the warning follow the call.
