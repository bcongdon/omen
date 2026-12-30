# keys

A draw is a pure function of (seed, stage, world, namespace, key). Visit order, policy,
theory and scenario are not part of the address. So two branches or two compared policies
that use the same key get the same underlying noise.

Bundle `omen/rng/1` uses a separate AR(1) innovation stream per world, namespace, key and start day. Persistence changes reuse the innovations. Old process paths require the old engine.

## Rules

- A key is a string, Int, Date, payload-free enum value, or a tuple of these. No floats.
- Namespace is the module's file path from the project root, including `.omn`. In a
  `stochastic fn` it is `path.omn::name`. The entry file, import alias and working
  directory do not matter.
- `sample` and `believe` are separate stages.
- `guess(uniform(...))` and `guess(lognormal90(...))` constants are keyed by their name.
- One address must always have the same law and release. Otherwise E-KEY, even across
  compared alternatives.
- Independent repetitions need a stable occurrence ID: `("ops", day)`.
- To share a draw across modules, import the function that makes it.

## Share a population: one draw, different thresholds

```omn
fn accepts(p: Prob) -> Bool { sample("customer", Uniform01(), now) < p }
let low = guess(0.25, "baseline");
let high = guess(0.75, "offer");
check possible switcher { accepts(high) && !accepts(low) }
check always dominance { !accepts(low) || accepts(high) }
```

The same customer is compared at both thresholds, so nobody accepts low and rejects high.
Drawing `Bernoulli(low)` and `Bernoulli(high)` at one key is E-KEY. Two different keys
compiles but models two unrelated customers.

## Independent events: index the key

```omn
stochastic fn jam(day: Date) -> Bool {
    sample(("jam", day), Bernoulli(guess(0.1, "placeholder rate")), day)
}
report both = probability(jam(date("2030-01-07")) && jam(date("2030-01-08")));
```

A bare check over per-world values runs in one joint world, so repeated keys inside one
predicate are coupled. A shared key is a modeling claim: it says the same uncertainty
drives both uses. Check that the claim matches your causal story.
