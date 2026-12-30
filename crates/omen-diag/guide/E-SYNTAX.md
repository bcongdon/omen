# E-SYNTAX: the text does not parse

A token, pattern or construct does not match the grammar. The message lists what was
expected and the smallest enclosing item. Fix the first one and check again.

```omn-fragment
fn grade(n: Int) -> Int {
    if n > 2 { 2 } else if n > 1 { 1 };
}
```

Two errors: the chain has no final `else`, and the final expression of a block takes no `;`.

```omn
fn grade(n: Int) -> Int {
    if n > 2 {
        2
    } else if n > 1 {
        1
    } else {
        0
    }
}
```

Other usual causes:

- `if` without `else`.
- `.5` or `5.` instead of `0.5` or `5.0`; exponents such as `1e6`.
- `a < b < c`. Write `a < b && b < c`.
- `14 .Days` or `14. Days`. The suffix is contiguous.
- A missing `;` after `let`, `report`, `data`, `provide`, `type`, `xray` or `import`.
- A `;` after `fn`, `enum`, `struct`, `policy`, `check` or `reject`.

See `omen guide syntax`.
