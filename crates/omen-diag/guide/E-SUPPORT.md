# E-SUPPORT: nothing to condition on

All weights are zero after `observe`, or EDT must condition on an action the baseline
never takes in some view. Exact mode can prove evidence impossible. A sampled all-zero
run only means this run found no support.

```omn-fragment
enum Move { Stay, Go }
policy Choose(view: Unit) -> Move { Stay }
fn payoff() -> Rat { if decide @ now Choose(()) == Go { 1 } else { 0 } }
report r = under(EDT, EU, Choose, payoff());
```

The baseline never goes, so there is no evidence about `Go`. It is unidentified, not
worth zero. If people really do both, say so in the baseline:

```omn
enum Move { Stay, Go }
policy Choose(view: Unit) -> Move {
    if sample("habit", Bernoulli(guess(0.2, "share who go")), latent) { Go } else { Stay }
}
fn payoff() -> Rat {
    if decide @ now Choose(()) == Go { 1 } else { 0 }
}
report r = under(EDT, EU, Choose, payoff());
```

For `observe`, check the condition and likelihood units, then try more worlds.

Traps:

- Switching to CDT or FDT answers a different question.
- A tiny invented baseline probability makes the number appear; it rests on that guess.
- Weakening or removing `observe` discards evidence.
