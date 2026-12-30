# policies

`policy P(view: V) -> A { body }` describes how the action is taken naturally (the
baseline). `decide @ t P(v)` is the action. `shadow(P, v)` reads the same per-world choice
without acting, as a predictor would. Candidates are by default all tables from V to A, so
V must be finite (Unit, Bool, payload-free enum) and A an ordered finite enum. At most
4096 tables. The body may draw and read immutable inputs, but has no `decide` or `shadow`.

```omn
enum Box { OneBox, TwoBox }
policy Pick(view: Unit) -> Box {
    if sample("disposition", Bernoulli(guess(0.5, "balanced")), latent) { OneBox } else { TwoBox }
}
fn payoff() -> USD {
    let right = sample("accuracy", Bernoulli(fact(0.99, "game rule")), latent);
    let full = (shadow(Pick, ()) == OneBox) == right;
    let action = decide @ now Pick(());
    let big = if full { fact(1000000.USD, "game rule") } else { 0.USD };
    big + (if action == TwoBox { fact(1000.USD, "game rule") } else { 0.USD })
}
report causal = under(CDT, EU, Pick, payoff());
report evidential = under(EDT, EU, Pick, payoff());
report functional = under(FDT, EU, Pick, payoff());
```

`under(T, R, P, x)` needs one `decide` site of P reached at most once per world, and no
other unhandled decision. The site may be guarded: a world that skips it keeps its
outcome. Any number of shadows is fine. Views cannot depend on the decision itself.

For a large or continuous view, name the candidates. `Grid(P, [params...], candidate)`
replaces the table search; `candidate(param, view)` is a pure function returning an action.
The answer is the best among those supplied.

```omn
enum Act { Sell, Hold }
policy Exit(view: Rat) -> Act { Hold }
fn above(threshold: Rat, offer: Rat) -> Act {
    if offer >= threshold { Sell } else { Hold }
}
fn offer() -> Rat {
    if sample("offer", Bernoulli(guess(0.5, "even odds")), now) { 2 } else { 0 }
}
fn payoff() -> Rat {
    let seen = offer();
    if decide @ now Exit(seen) == Sell { seen } else { 1 }
}
report rule = under(CDT, EU, Grid(Exit, [0, 1, 2], above), payoff());
```

When no linked `shadow` of P reaches `x`, CDT, EDT and FDT describe the same intervention
and `compare_actions(R, P, x)` is short for `under(CDT, R, P, x)`. P may be a `Grid`.
Reports still say CDT. A shadow inside `natural(P, ...)` is not linked. Otherwise it is
E-POLICY: choose the theory yourself.

```omn
policy Carry(view: Unit) -> Bool { false }
fn outcome() -> Rat {
    let rain = sample("rain", Bernoulli(guess(0.5, "forecast")), latent);
    if decide @ now Carry(()) { 1 } else { if rain { 0 } else { 2 } }
}
report umbrella = compare_actions(EU, Carry, outcome());
```

`natural(P, x)` evaluates `x` with shadows of P reading its baseline body, outside any
comparison. `x` may not contain a `decide` of P.

```omn
policy Pay(view: Unit) -> Bool { sample("habit", Bernoulli(guess(0.5, "even")), latent) }
report habit = probability(natural(Pay, shadow(Pay, ())));
```

Theories:

- CDT: replace only the act. Shadows keep the natural choice.
- EDT: keep the natural graph. Where the act is reached, condition on the natural choice
  equalling the candidate in each view value, then mix by view probability. Skipped worlds
  stay as they are. No support means unidentified.
- FDT: replace the policy everywhere: the act and every shadow.

Rules:

- EU: highest mean utility (higher is better).
- CVaR(alpha): highest mean of the lower alpha tail, 0 < alpha <= 1.
- Maximin: highest worst-scenario EU.
- MinimaxRegret: smallest worst-scenario regret.
- EAdmissible: every table that is EU-optimal under some scenario weighting.
- EAdmissible(C): the same, over the weightings in credal set C.

`EAdmissible(C)` keeps only weightings in a named credal set. Bounds are `<=`, `>=` or `==`
between affine expressions over cell weights, and C's axes are exactly the scenarios `x`
leaves open. A cell is a variant, or with several axes a tuple such as `(BlackRich, Down)`.
The rationale is the set's one Guess source.

```omn
enum Mix { BlackRich, YellowRich }
policy Wager(view: Unit) -> Bool { true }
fn win() -> Rat {
    if decide @ now Wager(()) == (scenario(Mix) == BlackRich) { 1 } else { 0 }
}
credal Tilted(Mix) because "urn draw records" {
    BlackRich >= 3 / 5,
    BlackRich <= 4 / 5
}
report kept = best(compare_actions(EAdmissible(Tilted), Wager, win()));
```

Scenario rules choose one table before seeing the scenario. Risk functions apply to the
whole outcome law (for EDT, after mixing). `best` returns all ties in declaration order
(false before true). `value` returns the criterion (positive loss for regret).
`value_of_waiting(a, b)` needs comparable EU studies; include fees in `b`.
The choice of theory and rule is a substantive input. State who chose it.
