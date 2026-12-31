# When you have no odds

## Three ways of representing uncertainty

Omen separates three kinds of "I don't know" that spreadsheets tend to lump together:

| Construct | What it means | Has a probability? |
|---|---|---|
| `sample(key, law, date)` | Future luck or noise that hasn't played out yet (or couldn't be learned ahead of time). | Yes |
| `believe(key, law)` | An unknown fact that is already settled in the world. | Yes |
| `scenario(Enum)` | Competing regimes or possibilities you refuse to assign probabilities to. | No |

The practical difference between `believe` and `sample` shows up in reports: Omen computes value of
information (EVPI) for `believe` draws -- telling you what learning that fact beforehand would be
worth -- whereas plain `sample` draws are treated as irreducible luck.

Because `scenario` carries no weights, Omen refuses to average across its variants. Instead, you
either keep a separate result per scenario or use a robust decision rule:

<!-- omen-test: name market.omn | test -->
```rust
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

If you try to compute a single `expected(profit())` without addressing `Crowd`, the checker stops
you with `E-SCENARIO`.

## Two rules that need no probabilities

Worked out by hand, the expected profit for each plan in each crowd regime looks like this:

| | Thin | Full |
|---|---|---|
| Small | 35 | 80 |
| Large | -75 | 150 |

- **`Maximin`** maximizes your worst-case scenario. Here `Small`'s worst case is $35, while
  `Large`'s is -$75, so `Maximin` picks `Small`.
- **`MinimaxRegret`** minimizes how much you could end up kicking yourself after the fact. Regret
  is the gap between what you got and the best choice for whichever scenario actually occurred:
  `Small` gives up $70 on a full day (150 - 80), while `Large` gives up $110 on a thin day
  (35 - (-75)). `Small` has the smaller worst-case regret, so it wins here too.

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

Both rules commit to a single plan before learning which scenario holds. (A third cautious rule,
`CVaR(α)`, works even without scenarios: it averages only the worst `α` fraction of simulated
worlds, so `CVaR(0.1)` evaluates the average of the worst tenth.)

## Partially known odds with `credal` sets

Sometimes you can't justify a single point probability, yet you aren't completely clueless either --
for instance, two almanacs disagree, placing the chance of a harsh winter somewhere between 10% and
20%. You can express those bounds directly with `credal`, and rank with `EAdmissible`:

<!-- omen-test: test -->
```rust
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

`EAdmissible` keeps every choice that is optimal for at least one weighting inside the set (or any
weighting at all if no credal set is named). Getting multiple choices back isn't a failure -- it
honestly tells you that your probability bounds aren't tight enough to settle the decision yet. On
the other hand, if you *do* want to commit to one explicit weighting over a scenario, use
`assume_prior(S, weights, x)` with a sourced `simplex`.

## When the decision theory itself matters

Most everyday models can just call `compare_actions`, which asks what happens when you change your
own action while holding the rest of the world fixed. That stops being enough the moment something
else in the model *predicts* your policy via `shadow`. In those cases, three standard decision
theories disagree, and Omen makes you pick one explicitly with `under(Theory, Rule, Policy, x)`:

- **CDT (causal):** Your choice only changes your own act; any upstream prediction stays fixed at
  whatever the policy naturally would have done.
- **EDT (evidential):** Your choice is treated as evidence about what kind of agent you are,
  conditioning everything correlated with your action on the choice you make.
- **FDT (functional):** You are choosing the decision procedure itself, so every linked copy and
  predictor of that procedure changes along with you.

In a twin prisoner's dilemma, where another player runs the exact same strategy via `shadow(Play, ())`,
CDT defects while FDT cooperates:

<!-- omen-test: file tests/decision-theory/03_twin_prisoners_dilemma.omn -->
```rust
enum Move { Cooperate, Defect }
policy Play(view: Unit) -> Move {
    if sample("strategy", Bernoulli(guess(0.5, "how often players cooperate")), latent) {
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

You can inspect more classic cases in [tests/decision-theory](../../tests/decision-theory/),
including [Newcomb's problem](../../tests/decision-theory/01_newcomb.omn), the
[smoking lesion](../../tests/decision-theory/02_smoking_lesion.omn),
[Ellsberg's urn](../../tests/decision-theory/04_ellsberg_knightian.omn), and
[transparent Newcomb](../../tests/decision-theory/08_imp_and_transparent_newcomb.omn). The formal
intervention rules live in
[stochastic semantics](../spec/STOCHASTIC_SEMANTICS.md#interventions-and-optimization). Since the
choice of decision theory is itself a substantive assumption, treat it as an explicit input to any
recommendation.
