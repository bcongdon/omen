# ADR 0010: Lists as data, and trajectories

**Decision for M4A · 2026-12-30.**

Practical models hold a table of past years and a state that moves month by month. Both were awkward: a row could be reached only by a fold over the whole table, and a state only by restating every field.

## Record update

`T { ..base, f: x }` is sugar. HIR binds `base` once, takes it apart with a full record pattern and builds a new `T`, so the untouched fields keep their own sources, dates and control and no pass needs a new rule. A linear or affine `T` is E-LINEAR: copying the other fields would copy the resource.

## Positions

`xs[i]` has type `T` and needs a proof. `get(xs, i)` has type `Option<T>` and needs none. There are two proofs:

1. Intervals. The known interval of `i` lies inside the known length. Lengths are known for literals, constants, `concat` of them and `months` between constant dates.
2. Names. `i` was drawn from `UniformIndex(xs)` or `WeightedIndex(xs, w)` for the same name. This also covers data hooks, whose length only the host knows.

`sample` now carries the interval of its law, so `UniformInt(0, 2)` proves an index into three rows.

The checker reasons from written values. A host may override a marked number or supply other data, so the machine checks the bound again and stops with E-NUMERIC. A wrong row is never returned.

Both laws are ordinary ones over integers: `UniformIndex` is `UniformInt(0, n-1)` and `WeightedIndex` is a `Categorical` over positions. Their draws, exact enumeration and leaf cap are unchanged. The law's grade holds the length and the weights, not the contents, because the contents do not affect which position is drawn. The item read joins the grades of the items with those of the index and the length.

`Categorical` keeps its literal list of distinct outcomes. Accepting a table there would merge equal rows without saying so.

## Windows

`bootstrap_window(key, xs, count, event)` is sugar for one draw from `WindowStart(xs, count)` and a `window` at that start. There is one new law and no new effect, so keys, coupling, exact enumeration and the leaf cap work as before. The draw is one uniform integer: resampling a block costs a slice, not a scan.

The law holds the list itself. Its descriptor therefore covers the items, their order and the count, and the release is part of the draw already. A second use of the key with any of these changed is E-KEY. Policies and scenarios that ask for the same block get the same block.

Rows stay whole, so every field keeps the grade it had and gains those of the start, the count and the length. A Guess inside a history stays one, with its own source and its own sweep.

Alternatives: a moving-block bootstrap over a whole horizon in one call would hide the keys that let two policies share a path. Returning only the start would work, but every caller would repeat the slice.

## Scan and map

`scan(xs, z, step)` is `fold` that keeps every state after `z`. `map(xs, f)` has no state. Both reuse the rules of `fold` for sources, dates and control, so a result carries every source of the step it came from. Neither takes resources or returns them, because a list of states would hold one resource many times. Both keep the known length, so `scan(xs, …)[2]` is proved wherever `xs[2]` is. `scan` leaves `z` out: there is then one state per item, and a dated schedule gives dated states.

`map` was not needed for the states themselves. It is needed to report them, since a tuple type cannot be written in a signature and the state is usually a record.

Their two operations come last in the bytecode enum. The position of an operation is part of every model digest and replay token, so new ones are always appended.

## Trajectories

A report of `List<(Date, T)>` or `List<(Int, T)>`, where `T` is a number or `By<H,T>`, becomes an entry of `trajectories` instead of an outcome. No new form or annotation is needed: before this, such a report had an outcome with nothing in it.

- Each step summarizes all worlds by weight, as outcomes do. A quantile that falls among pending worlds is null, and so is the mean while any world is pending.
- `paths` holds worlds 0 to 24 whole, leaving out those with weight zero. World `n` is the same world in every scenario, policy and report of a run, because draws are addressed by world and key. It does not change with the number of worlds.
- Every world must have the same increasing times. Otherwise the report has a blank outcome and W-INCONCLUSIVE says why. Filling gaps or sorting would invent values.
- A path without draws has the same number at every quantile and no sample worlds.
- A report keeps at most 50 million numbers. More is E-BUDGET.

`policy` is null for now. A report sees the policy as written, so a chart of each action is one report per action, as in `map(path(Balanced), …)`. Those share worlds, so the lines are comparable. A handler that tabulates one outcome per candidate action would fill `policy`; it is left for its own decision.

## A constructor needs its enum's payload

The dependency graph had no edge from an enum to its constructors. A function written above the enum was checked while they were still unknown, so `Refuse(p)` passed for a constructor without fields and a linear payload could be copied. An enum now depends on its constructors. Programs that relied on this were wrong and now fail with E-TYPE or E-LINEAR.
