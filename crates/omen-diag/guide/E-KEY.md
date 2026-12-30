# E-KEY: one random address is used inconsistently

A key is missing or unstable, or the same address is used with different distributions or
release dates. This also applies across compared alternatives. The diagnostic shows both
law sites and a redacted address digest.

```omn-fragment
let low = guess(0.25, "old price");
let high = guess(0.75, "new price");
fn switches() -> Bool {
    let before = sample("buyer", Bernoulli(low), now);
    let after = sample("buyer", Bernoulli(high), now);
    after && !before
}
```

To compare the same buyer, draw once and apply both thresholds:
```omn
let low = guess(0.25, "old price");
let high = guess(0.75, "new price");
fn switches() -> Bool {
    let u = sample("buyer", Uniform01(), now);
    u < high && !(u < low)
}
```

If the two really are unrelated events, use two stable keys. Index repeats by occurrence:
`("visit", day)`. Keys cannot contain floats.

Traps:
- Renaming one key is the easy fix and usually the wrong one: it makes the draws
  independent and changes every paired difference.
- A key built from an unstable counter changes meaning when the model is edited.
See `omen guide keys`.
