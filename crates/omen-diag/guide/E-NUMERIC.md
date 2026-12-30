# E-NUMERIC: overflow, division by zero or a nonfinite result

Also raised when a numerical iteration fails. The diagnostic names the operation. One
such world invalidates the whole estimate; worlds are never dropped.

```omn-fragment
unit Share;
fn per_share(total: USD, n: Share) -> USD/Share { total / n }
report unit_price = per_share(fact(10.USD, "invoice"), 0.Share);
```

Decide what the empty case means and make it visible in the type:

```omn
unit Share;
fn per_share(total: USD, n: Share) -> Option<USD/Share> {
    if n == 0.Share { None } else { Some(total / n) }
}
report unit_price = per_share(fact(10.USD, "invoice"), 0.Share);
```

Int is signed 64-bit and does not wrap. Check heavy-tailed or very large inputs for
overflow.

Traps:

- Adding a small constant to the denominator produces an enormous, meaningless ratio.
- Returning 0 for the undefined case pulls averages toward zero.
