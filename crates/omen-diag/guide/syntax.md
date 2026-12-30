# syntax

UTF-8 files. ASCII case-sensitive names. `//` comments to end of line (no other kind).
Uppercase starts a type, constructor or policy. Comma lists allow a trailing comma.

## Items

```omn-fragment
import "lib/other.omn" as other;      // relative to this file; sees only pub items
data Trials: List<Bool>;              // host hook; `pub data` to share it
provide Trials = [true, false];       // fixture for a hook
require now <= date("2030-01-01");    // guard on the run date
let rate: Prob = guess(0.5, "why");   // pure module constant; type optional
facts "citation" { let fee = 35.USD; }        // also guesses "why", preferences "why"
type Name<A> = Type where predicate;  // <..> and where are optional; `self` in where
struct Point { x: Int, y: Int }
unit Seat;                            // unit kWh = 1000 * Wh;  unit Fare = USD / Seat;
linear struct Lot { seats: Seat }     // or: affine struct
enum Shape { Dot, Box(Int, Int) }     // variants share the module namespace
fn f(a: Int) -> Int / {Fact} introduces {Fact} needs { Sample } { a }
stochastic fn w(day: Date) -> Real { ar1("w", day, day, 0) }
policy P(view: Unit) -> Shape { Dot } // exactly one parameter
sensor s(x: Bool) -> Bool because "why" { Bernoulli(if x { 1 } else { 0 }) }
credal C(Shape) because "why" { Dot >= 1 / 2 }   // bounds on scenario weights
report name = expr;
xray name;                            // names a report
check exact id { expr }               // modes: exact always possible estimate
reject "E-LINEAR" { expr }
```

`pub` may prefix data, let, type, unit, struct, enum, fn, policy, sensor, credal and a group's `let`.
The contract `/ {Fact}`, `introduces` and `needs` are optional, in that order.
Ends with `;`: import, data, let, type, unit, require, provide, report, xray, each group `let`.
No `;`: struct, enum, fn, policy, sensor, credal, group, check, reject.

## Types

`Name`, `mod.Name`, `Name<T, 3, 1/Year>`, unit products and quotients (`USD/Seat`),
optional epoch `@ atom` and source contract `/ {Fact}`, in that order:
`Bool @ hidden`, `Prob / {Fact}`. `hidden` is only for types.

## Blocks and patterns

A block is zero or more `let pat [: Type] = expr;` then exactly one final expression with
no `;`. Patterns: `name`, `_`, `Ctor`, `Ctor(p, q)`, `Record { field, field }`, `()`,
`(p)`, `(p,)`, `(p, q)`. `(a)` only groups; `(a,)` is a one-field tuple.
`let` patterns must be irrefutable.

```omn
fn total(items: List<Int>) -> Int {
    let (first, (second,)) = (1, (2,));
    let count = fold(items, 0, |n, _| n + 1);
    first + second + count
}
```

## Expressions

```omn-fragment
12   0.5   "text"   true   false   ()      // Int, decimal, String, Bool, Unit
1000000.USD   14.Days   5.energy.MWh       // contiguous unit suffix, with its module
(a)   (a, b)   [a, b]   Point { x: 1, y: 2 }
Point { ..p, y: 3 }                       // copy p, replace y; not for linear structs
a.field   f(a, b)   xs[i]   -a   !a   { let x = 1; x }
|x| x + 1        |acc, _| { acc + 1 }
if c { a } else { b }
if c { a } else if d { b } else { e }     // same as else { if d { .. } }
match s { Dot => 0, Box(w, h) => w * h }
decide @ now P(())      decide @ (expr) P(view)
update prior from Trials using Bernoulli
update prior from Readings using Normal(r)   // r is the known variance
belief(x | @t)
```

A lambda body that starts with `{` ends at its `}`: write `|x| { a + 1 }`, not
`|x| { a } + 1`. `_` in a parameter list binds nothing.

`xs[i]` counts from 0 and needs a proof that `i` is inside: a literal or bounded `Int` against
a list of known length, or a draw from `UniformIndex(xs)` or `WeightedIndex(xs, w)` for that
same `xs`. Otherwise it is E-REFINEMENT. `get(xs, i)` returns an `Option` instead.

Precedence, tightest first: postfix `()` `[]` `.f`; prefix `!` `-`; `*` `/`; `+` `-`;
comparisons `< <= > >= == !=`; `&&`; `||`. Arithmetic associates left. `&&` `||` are lazy.
Matches must be exhaustive and disjoint. All branches return a value.

## Not in the language

- `else` is never optional, also at the end of an `else if` chain.
- No loops, recursion, `return`, assignment or mutation. Use `fold`, `scan` or `map`.
- No exponents (`1e6`), no `%`, no negative literals (use unary `-`).
- Decimals need digits on both sides: `0.5` and `5.0`, never `.5` or `5.`.
- `?` is a hole: legal to write, never legal to run. `omen check` says what belongs there.
- Comparisons do not chain: write `a < b && b < c`.
- No literal patterns, no lambdas without parameters.
- No space inside a suffixed number: `14.Days`.
