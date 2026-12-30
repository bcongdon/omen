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

Traps:

- A `_` arm silences this and also silently absorbs variants added later.
- Choosing a result just to satisfy the checker is a modeling decision. Confirm it.
- Int widens to Real where needed and `/` returns Real. There is no narrowing back.
