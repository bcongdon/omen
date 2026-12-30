# E-POLICY: the decision cannot be compared as written

`under(T, R, P, x)` needs one `decide` site of P reached at most once per world, a finite
view and action type (or a `Grid`), and a supported intervention. The diagnostic points at
the target sites.

```omn-fragment
enum Move { Stay, Go }
policy Choose(view: Unit) -> Move { Stay }
fn payoff() -> Rat {
    let first = decide @ now Choose(());
    let second = decide @ now Choose(());
    if first == second { 1 } else { 0 }
}
report r = under(CDT, EU, Choose, payoff());
```

Act once and reuse the result:

```omn
enum Move { Stay, Go }
policy Choose(view: Unit) -> Move { Stay }
fn payoff() -> Rat {
    let act = decide @ now Choose(());
    if act == Go { 1 } else { 0 }
}
report r = under(CDT, EU, Choose, payoff());
```

A second read of the same choice by a predictor is `shadow(Choose, ())`.

A guard around the one `decide` is fine. Also E-POLICY: zero `decide` sites, a reach
count that is unknown or above one (a `fold` multiplies it), EDT with an unbounded view or
action, or a theory and search combination that is not supported.

More than 4096 tables cannot be searched: supply candidates with
`Grid(P, [params...], candidate)` (see `omen guide policies`).

Traps: turning a real second decision into a `shadow` or a second policy changes the
problem. Several independent decisions by one agent are not supported.
