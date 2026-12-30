# E-LINEAR: a resource is used twice or lost

A `linear` value is used exactly once on every path; an `affine` value at most once. Also
raised for branches that leave different live resources, a lambda capturing a resource,
or replaying or checkpointing while one is live.

```omn-fragment
unit Share;
linear struct Lot { shares: Share }
fn sell(l: Lot) -> USD {
    let Lot { shares } = l;
    shares * fact(2.USD / 1.Share, "contract")
}
fn twice() -> USD {
    let l = Lot { shares: 1.Share };
    sell(l) + sell(l)
}
```

Consume it once:
```omn
unit Share;
linear struct Lot { shares: Share }
fn sell(l: Lot) -> USD {
    let Lot { shares } = l;
    shares * fact(2.USD / 1.Share, "contract")
}
fn once() -> USD { sell(Lot { shares: 1.Share }) }
```

Reading a plain field does not use the value up, so read before you consume:

```omn
unit Share;
linear struct Lot { shares: Share, basis: USD }
fn gain(lot: Lot) -> USD {
    let cost = peek(lot).basis;
    let Lot { shares, basis } = lot;
    shares * fact(2.USD / 1.Share, "contract") - cost
}
```

Reading `lot.basis` or `peek(lot)` after the move is E-LINEAR. Ignoring a linear item with
a `_` lambda parameter is too.

Build resources inside the function that the handler replays, consume in every branch,
and take them apart by pattern. `_` may discard an affine value only.

Traps:
- Constructing a second lot silences the error and creates shares from nothing.
- Dropping `linear` removes the check, not the double sale.
- Linearity proves use-once per path, not that your ledger balances.
