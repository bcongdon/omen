# E-TYPE: incompatible types or incomplete match

Wrong base type, non-exhaustive match, a type that cannot be inferred, or an operator
applied to unsupported operands. The diagnostic shows inferred and expected signatures.

```omn-fragment
enum Sky { Clear, Cloudy, Storm }
fn flies(s: Sky) -> Bool {
    match s {
        Clear => true,
        Storm => false
    }
}
```

`Cloudy` has no arm. State what happens in that case:

```omn
enum Sky { Clear, Cloudy, Storm }
fn flies(s: Sky) -> Bool {
    match s {
        Clear => true,
        Cloudy => true,
        Storm => false
    }
}
```

## Holes

Write `?` where you do not know the expression yet. The error says what belongs there:
its type and unit, the date by which it must be public, the sources and effects allowed,
and any resource it must use up.

```omn-fragment
enum Trade { Buy, Pass }
policy Enter(good: Bool) -> Trade { if good { Buy } else { Pass } }
fn survey() -> Bool { sample("survey", Bernoulli(guess(0.5, "even")), now) }
fn go() -> Trade { decide @ now Enter(?) }
```

```text
This hole needs `Bool`, public by now.
Help: It could be `survey()`, which fits and adds no error.
```

Each name offered was written in and the whole program checked again. That shows it is
legal, not that it is what you mean. JSON has the same facts in `context` (`kind` is
`hole`, then `expected`, `unit`, `public`, `happened`, `sources`, `effects`, `held`,
`candidates`) and one edit per name in `fixes`.

Traps:

- A `_` arm silences this and also silently absorbs variants added later.
- Choosing a result just to satisfy the checker is a modeling decision. Confirm it.
- Int widens to Real where needed and `/` returns Real. `floor`, `ceil` and `round` give an Int back.
