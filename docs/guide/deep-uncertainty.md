# When you have no odds

## Three ways not to know

| Write | It means | Has a probability |
|---|---|---|
| `sample(key, law, date)` | Luck that has yet to play out, or that nobody could learn. | yes |
| `believe(key, law)` | A fact already settled that you do not know. | yes |
| `scenario(Enum)` | An alternative you will not put a number on. | no |

`believe` and `sample` differ in what the report does with them. A `believe` draw can be
given a value of information, what it is worth to learn it before you choose. A plain
`sample` is treated as luck.

`scenario` has no weights, so it cannot be averaged. Keep a separate result for each case.

<!-- omen-test: name market.omn | test -->
```omn
// A market stall. Nobody will put odds on the crowd. Invented.
enum Crowd { Thin, Full }
enum Order { Small, Large }
policy Stock(view: Unit) -> Order { Small }

fn demand() -> USD {
    match scenario(Crowd) {
        Thin => guess(100.USD, "a slow day"),
        Full => guess(400.USD, "a festival day")
    }
}
fn profit() -> USD {
    let sunny = sample("sun", Bernoulli(guess(0.5, "even odds")), latent);
    let sales = if sunny { demand() } else { demand() / 2 };
    match decide @ now Stock(()) {
        Small => min(sales, guess(120.USD, "a small table")) - fact(40.USD, "wholesaler"),
        Large => min(sales, guess(500.USD, "a large table")) - fact(150.USD, "wholesaler")
    }
}
report each = by_scenario(Crowd, by_policy(Stock, profit()));
report worst = compare_actions(Maximin, Stock, profit());
report regret = compare_actions(MinimaxRegret, Stock, profit());
```

Asking for one average over the crowd is an error, E-SCENARIO.

## Two rules that need no odds

By hand, the average profit in each case:

| | Thin | Full |
|---|---|---|
| Small | 35 | 80 |
| Large | -75 | 150 |

`Maximin` picks the choice whose worst case is best. Small's worst is 35 and Large's is -75.

`MinimaxRegret` asks how much you could be kicking yourself. Regret is the gap to the best
choice for the case that happened. Small gives up 70 on a full day. Large gives up 110 on a
thin one. Small has the smaller largest regret.

```text
$ omen run market.omn --as-of 2030-01-01
omen run  as of 2030-01-01  seed 0  10,000 worlds  model 7d4dadd3

market.worst
  Best: Small, its worst case beats that of Large by 110 USD
  No flip found within ×0.5 to ×2

market.regret
  Best: Small, its largest regret is 40.18 USD less than that of Large
  Flips to Large if demand (a festival day) goes above about 450 USD
```

Both rules choose one plan before knowing the case. `CVaR(α)` is a third cautious rule, and
needs no scenarios: it averages only the worst α share of worlds, so `CVaR` of a tenth is
the average of the worst tenth.

## A range of odds

Sometimes you can bound the odds without fixing them. `credal` names such a set.
`EAdmissible` keeps every choice that is best for at least one weighting. With no set named,
it allows any weighting.

<!-- omen-test: test -->
```omn
enum Season { Mild, Harsh }
enum Buy { Salt, NoSalt }
policy Stockpile(view: Unit) -> Buy { NoSalt }

fn saving() -> Rat {
    let harsh = scenario(Season) == Harsh;
    let salt = decide @ now Stockpile(()) == Salt;
    if salt {
        if harsh { preference(6, "paths stay open") } else { -preference(2, "salt cakes") }
    } else {
        0
    }
}
credal Outlook(Season) because "two local almanacs disagree" { Harsh >= 1 / 10, Harsh <= 2 / 10 }

report any_weights = compare_actions(EAdmissible, Stockpile, saving());
report almanacs = compare_actions(EAdmissible(Outlook), Stockpile, saving());

check exact open { best(compare_actions(EAdmissible, Stockpile, saving())) == [Salt, NoSalt] }
// Salt is worth 8 * p - 2 at weight p on Harsh: below zero for every p up to 2 / 10.
check exact narrowed {
    best(compare_actions(EAdmissible(Outlook), Stockpile, saving())) == [NoSalt]
}
```

The answer can be several choices. That means the bounds you gave do not settle it. If you
do have one set of odds, say so with `assume_prior(S, weights, x)` and a sourced `simplex`.

## When the decision theory matters

`compare_actions` asks what happens if you act differently. That is enough while nothing in
the model predicts you. When something reads your policy with `shadow`, three answers part
ways, and you choose one with `under(Theory, Rule, Policy, x)`.

- **CDT** (causal): your choice changes only your own act. The prediction stays as it was.
- **EDT** (evidential): your choice is also news about what kind of chooser you are, so it
  shifts what you expect of everything correlated with it.
- **FDT** (functional): you are choosing the rule, so every copy and every predictor of that
  rule changes with you.

Here two players run the same strategy. CDT says defect. FDT says cooperate.

<!-- omen-test: file tests/decision-theory/03_twin_prisoners_dilemma.omn -->
```omn
enum Move { Cooperate, Defect }
policy Play(view: Unit) -> Move {
    if sample("strategy", Bernoulli(guess(0.5, "symmetric baseline")), latent) {
        Cooperate
    } else {
        Defect
    }
}
facts "prisoner's dilemma payoffs, revision 1" {
    let mutual = 3;
    let temptation = 5;
    let sucker = 0;
    let punishment = 1;
}
fn score() -> Rat {
    let other = shadow(Play, ());
    let me = decide @ now Play(());
    match (other, me) {
        (Cooperate, Cooperate) => mutual,
        (Cooperate, Defect) => temptation,
        (Defect, Cooperate) => sucker,
        (Defect, Defect) => punishment
    }
}
// Cooperate vs defect. CDT 1.5 vs 3. FDT 3 vs 1.
check exact causal { best(under(CDT, EU, Play, score())) == [Defect] }
check exact functional { best(under(FDT, EU, Play, score())) == [Cooperate] }

report causal = under(CDT, EU, Play, score());
report functional = under(FDT, EU, Play, score());
```

More cases live in [tests/decision-theory](../../tests/decision-theory/): a
[predictor with two boxes](../../tests/decision-theory/01_newcomb.omn), a
[common cause](../../tests/decision-theory/02_smoking_lesion.omn),
[unknown urn odds](../../tests/decision-theory/04_ellsberg_knightian.omn) and
[threats and transparent boxes](../../tests/decision-theory/08_imp_and_transparent_newcomb.omn).
The exact definitions are in the
[semantics](../spec/STOCHASTIC_SEMANTICS.md#interventions-and-optimization-v0-core). The
theory is an input to your conclusion, so say who chose it.
