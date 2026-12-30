# ADR 0009: Holes and checked suggestions

**Decision for M3.5 · 2026-12-30.**

## Holes

`?` is an expression. Each occurrence is separate. The checker gives it whatever type its place asks for, carries on, and reports one E-TYPE per hole with `context.kind = "hole"`. A program with a hole never runs.

The report states what the place requires: type and unit, the dates by which the value must have happened and be public, allowed source kinds, allowed effects, and any linear value that nothing else uses up.

Deadlines are not read off the syntax around the hole. The hole gets two unknown dates, and the ordinary timing pass collects every date they are compared with. So a hole bound with `let`, passed to a function or carried through a fold still reports the decision it reaches. Dates come from all calls, so one hole can have several.

An error elsewhere in the types stops the timing pass. The hole then says its dates are unknown.

## Suggestions

Holes and E-CLAIRVOYANCE errors share one query. It collects locals, constants, data hooks and functions of a fitting type, writes each into the source, and runs the whole checker again. A name is offered only if the error goes away and no new error or warning appears. This is slower than a filter on types and dates, and it cannot disagree with the checker.

Limits: 24 names per place, 5 offered, 64 full checks per program. Only failing programs pay.

A suggestion never writes `oracle`, `measure`, a prior or a draw. A function that draws is offered only when it takes no arguments, since new arguments could make a new draw. An expression that contains a draw or a decision is never replaced. No suggestion is marked safe: passing the checker says a name is legal, not that it is what the author means.

## Alternatives

Reporting only the expected type leaves the timing question, which is the one authors get wrong. Synthesizing larger expressions would offer models nobody asked for.
