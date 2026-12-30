# Omen surface language [v0-core]

Proposed edition 0. Files are UTF-8. Names are case-sensitive ASCII identifiers, decimal numbers have no sign token, strings use JSON escapes, and `//` ends at newline. Whitespace separates tokens. Keywords are reserved in their syntactic position. Uppercase starts a type, constructor or policy. Names resolve lexically. Braces after an uppercase path followed by a field and colon, or by `..`, start a record literal. In the grammar, quoted text is literal, brackets denote optional syntax and braces denote repetition. Comma lists allow a trailing comma. `args` means zero or more comma-separated expressions.

## Files and types [v0-core]

~~~ebnf
file    = { item } ;
item    = "import" string "as" id ";" | ["pub"] decl | group
        | "require" expr ";"
        | "provide" path "=" expr ";" | "report" id "=" expr ";" | "xray" id ";"
        | "check" mode id block | "reject" string block ;
decl    = "data" id ":" type ";" | "let" id [":" type] "=" expr ";"
        | "type" id ["<" ids ">"] "=" type ["where" expr] ";"
        | "unit" id ["=" unit] ";"
        | ["linear" | "affine"] "struct" id "{" fields "}"
        | "enum" id "{" variant {"," variant} "}"
        | ["stochastic"] "fn" id "(" fields ")" "->" type [intro] [needs] block
        | "policy" id "(" id ":" type ")" "->" type block
        | "sensor" id "(" id ":" type ")" "->" type "because" string block
        | "credal" id "(" path {"," path} [","] ")" "because" string "{" expr {"," expr} [","] "}" ;
unit    = ufactor {("*"|"/") ufactor} ;
ufactor = path | number | "(" unit ")" ;
group   = ("facts" | "guesses" | "preferences") string "{" member {member} "}" ;
member  = ["pub"] "let" id [":" type] "=" expr ";" ;
variant = id ["(" types ")"] ;
fields  = [id ":" type {"," id ":" type}] ;
type    = path ["<" types ">"] {("*"|"/" !"{") path} ["@" atom] ["/" "{" ids "}"] ;
intro   = "introduces" "{" [ids] "}" ;
needs   = "needs" "{" [types] "}" ;
mode    = "exact" | "always" | "possible" | "estimate" ;
~~~

`ids` and `types` are nonempty comma lists of identifiers and types respectively. In generic arguments allow natural number indices and reciprocal units such as `1/Year` too. `!` before a quoted token in a production means negative lookahead. Consume a maximal dotted name as one path before postfix parsing. Resolution separates module qualifiers and fields. Postfix dots handle fields following a call or grouped expression. Imports resolve relative to the importing module, must form a DAG and expose only public declarations. Load transitive data and fixture defaults once. Only entry file reports, checks and X-rays run. Module lets are pure unrestricted constants. Enum constructors share the module namespace.

## Expressions [v0-core]

~~~ebnf
block   = "{" {"let" pat [":" type] "=" expr ";"} expr "}" ;
pat     = id | "_" | Upper ["(" pat {"," pat} ")" | "{" ids "}"]
        | "(" ")" | "(" pat ")" | "(" pat "," [pat {"," pat} [","]] ")" ;
expr    = prefix {op prefix} ;
prefix  = ("!" | "-") prefix | atom {"(" args ")" | "[" expr "]" | "." id} ;
atom    = path | number ["." id ["." id]] | string | "true" | "false" | "()" | "?"
        | "(" expr ["," args] ")" | "[" args "]" | Upper "{" entries "}"
        | block | "|" params "|" (block | exprNoBlock)
        | "if" expr block "else" (block | ifExpr)
        | "match" expr "{" arm {"," arm} "}"
        | "decide" "@" (path | "(" expr ")") path "(" expr ")"
        | "update" path "from" path "using" path ["(" expr ")"]
        | "belief" "(" expr "|" "@" expr ")" ;
ifExpr  = "if" expr block "else" (block | ifExpr) ;
params  = (id | "_") {"," (id | "_")} [","] ;
entries = [".." expr ","] id ":" expr {"," id ":" expr} ;
arm     = pat "=>" expr ;
~~~

`?` is a hole: an expression still to be written. Each one is an E-TYPE error that says what its place needs. See [ADR 0009](../adr/0009-holes-and-checked-suggestions.md).

`exprNoBlock` starts with any atom except a bare block, or a unary operator. A lambda body that starts with a block ends at that block, so `|x| { a } + 1` adds to the lambda, not inside it. Any other body extends to the enclosing delimiter. Parse contiguous numeric suffixes as units. Decimal points require digits on both sides. From tightest to loosest, postfix, prefix, multiplicative `* /`, additive `+ -`, non-chaining comparisons `< <= > >= == !=`, lazy `&&`, lazy `||`. Binary arithmetic associates left. `T { ..base, f: x }` evaluates `base` once, then the written fields in order, and copies every other field of `T`. The base comes first, at least one field follows, and no field repeats. A copied field keeps its own sources, dates and control. A linear or affine `T` is E-LINEAR, since copying its fields would copy the resource. Only irrefutable let patterns. Matches are exhaustive and disjoint. All branches return a value. `else if` means `else { if .. }`, and the canonical form of an `else` block that is one `if` and holds no comment of its own is the chained one.

Empty parentheses in a pattern match Unit, `(a)` groups, `(a,)` is a singleton tuple and `(a,b)` destructures two fields. Patterns recurse in `let` and `match`, check arity, bind each name once and consume linear parts. Each `_` lambda parameter takes its own typed slot and binds nothing. Ignoring a linear item that way is E-LINEAR. The parenthesized expression after a likelihood is the known variance, for `Normal` only.

## Module items [v0-core]

- A group declares named constants under one nonblank citation or rationale. Each name gets its own source ID and the whole value is marked, including 0, 1 and 2. Initializers are literal data, unit quantities, arithmetic and structural constructors: no blocks, calls to user functions, data reads, effects, captures or nested markings.
- `unit Seat;` declares a base unit, `unit kWh = 1000 * Wh;` a scaled one and `unit Speed = Meter / Hours;` a name for a product. Unit names may start in lowercase. The numbers on the right are positive exact literals without a suffix, and nothing else is allowed there (E-UNIT, or E-CYCLE for a definition that reaches itself). See [ADR 0011](../adr/0011-user-and-scaled-units.md).
- `introduces {Kind, …}` bounds the sources a function body adds. It follows the return type and its optional total contract `/ {Kind, …}`. An empty list forbids new non-Math sources. See [core](CORE_CALCULUS.md#units-refinements-and-standing-v0-core).
- A sensor block computes the law `Dist<ret>` of the observation from its hidden input. It must be pure. It is called only as `measure(sensor_name, key, hidden_value, release_date)`.
- A `credal` item names a set of weights over the joint cells of its axes, for `EAdmissible(C)`. Axes are distinct enums with nullary variants. Each bound is one `<=`, `>=` or `==` between expressions that are affine in the cell weights: `+ - * /` over number literals and cells, where one side of a product and every divisor is a number. A cell is a variant with one axis, or a tuple of variants in axis order. Strict bounds are rejected. Weights are also nonnegative and sum to one, and some weighting must satisfy everything (else E-REFINEMENT). The set has one Guess source carrying its rationale. It may be `pub`.
- `require expr;` guards the run date. It accepts `&&` and `<`, `<=`, `==`, `>=`, `>` over `now` and closed date constants. All reachable guards are checked before fitting or simulation and a failure is E-DATA.
- `type Fraction = Real where 0 <= self && self <= 1;` binds `self` only inside the predicate, which may not shadow it.

## Prelude and inference [v0-core]

- Bidirectional checking propagates an expected type into literals, both arms, records, list items and lambda arguments. Int is signed 64-bit. Rat is finite exact rational, Real is binary64 ([numeric domains](STOCHASTIC_SEMANTICS.md#numeric-domains-v0-core)). Integral literals default to Int, decimals to the enclosing numeric domain. Widen Int as needed, division never returns Int. No unit inference from a bare nonzero numeral. Infer type arguments from calls, then infer minimal rows, dependencies, introductions and availability from bodies. Reject unsolved holes. No general recursion.
- `date("YYYY-MM-DD")` uses the proleptic Gregorian calendar. Date subtraction yields integral Days and date arithmetic needs integral Days. `convert(x, U)` gives `x` in the matching unit or unit product `U`, exactly. `days(x)` and `weeks(x)` are `convert(x, Days)` and `convert(x, Weeks)`. `weekdays(a,b,days)` returns matching dates in inclusive ascending order, empty for reversed bounds. `now` is the fixed run date. `hidden` appears only in type annotations such as `Bool @ hidden`. A draw takes a date, `hidden_at(date)` or `latent`. `pi` and `EULER` are Math-grade Real values, unavailable in Rat-only evaluation. There is no `e`.
- Options use Some or None. `by(h, option)` yields Reached(x) iff Some(x) and x ≤ h, else Pending. `reached` tests that tag. `fold(xs,z,|acc,item| body)` is strict and left to right. `scan(xs,z,|acc,item| body) -> List<A>` is the same walk but keeps every state after `z`, so it is as long as `xs`. `map(xs,|item| body) -> List<B>` has no state. Each takes a lambda written in place, refuses lists of resources and results that are resources, and keeps the known length of `xs`. As in `fold`, each result carries the sources of every item, the start and the guard. `max` and `min` compare matching units, in that of the first, or two dates, and `abs` keeps the type. `floor`, `ceil` and `round` (ties away from zero) give `Int` for a plain number and keep any unit, exact values staying exact. `sum` of an empty list is zero. `len`, `concat`, `get` and `xs[i]` refuse lists of resources. `get(xs,i) -> Option<T>` counts from 0 and gives None outside the list. `xs[i] -> T` is strict: the checker must prove `0 <= i < len(xs)`, from the known interval of `i` against a known length, or because `i` was drawn from `UniformIndex(xs)` or `WeightedIndex(xs, w)` for the same name `xs`. Otherwise it is E-REFINEMENT. The proof uses written values, so an override or data that breaks it at run time is E-NUMERIC, never another row. A literal position needs no source. `year`, `month` and `day` are Gregorian parts of a date, `weekday` gives a `Weekday`, and `months(a,b)` lists each first of a month from `a` to `b` inclusive. `exp`, `ln`, `normal_cdf`, `normal_icdf` take plain numbers and give `Real`. `sqrt` gives `Real` and needs every unit exponent even. `pow(x,y)` takes plain numbers and stays in the domain of `x` when `y` is an integer literal, possibly negated, and is `Real` otherwise. The written exponent of a computed base needs no source. Arguments outside a domain are E-NUMERIC, before running where the known interval proves it. `variance` (unit squared, exact when its input is) and `stddev` (`Real`) are weighted population moments over worlds under the rules of `expected`. Transcendental results are computed by the engine itself and match bit for bit across targets. Declarations, parameters, fields and locals may reuse prelude names and hide them. `after_tax(PreTax<U>, Prob) -> AfterTax<U>`, for `USD` or a declared unit without a factor, returns gross × (1 − rate). There is no reverse conversion.
- `simplex([p, …]) -> Simplex<N>` checks a literal list of probabilities for an exact unit sum (1e−12 for Real). `Categorical([x, …], w) -> Dist<T>` takes distinct comparable outcomes and a matching simplex. `UniformIndex(xs)` and `WeightedIndex(xs, w)` are laws over the positions `0..len(xs)` of a list, named or not, where `w` has one weight per item. Two equal rows are two positions, while `Categorical` outcomes stay distinct. `WindowStart(xs, count)` is uniform over the `len(xs) - count + 1` places where `count` consecutive items may begin, and needs `0 < count <= len(xs)`. Its descriptor holds the items, their order and the count, so one key never serves two histories. `GaussianCopula((dist, …), [[1, r], [r, 1]]) -> Dist<(T, …)>` links laws of single values by the correlations of their normal scores, with one matrix row per law ([semantics](STOCHASTIC_SEMANTICS.md#processes-v0-core)). `let (a, b) = sample(…)` takes the tuple apart. An empty list or a mismatched length is E-REFINEMENT or E-TYPE where the length is known and E-NUMERIC otherwise. `calibrated(value, n, src)` marks a value with a positive literal count and a source string. `uniform(l,h)` and `lognormal90(l,h)` name uncertainty, as in `guess(uniform(l,h), "why")` ([semantics](STOCHASTIC_SEMANTICS.md#marked-uncertainty-and-priors-v0-core)).
- `window(xs,start,count) -> List<T>` takes consecutive items in order and checks its bounds. `bootstrap_window(key,xs,count,event)` is `{ let rows = xs; let n = count; window(rows, sample(key, WindowStart(rows, n), event), n) }`: one draw, whole rows. `bootstrap_blocks(key,xs,block,count,event) -> List<T>` joins such windows of `block` items, drawn at `(key, 0)`, `(key, 1)` and so on, and keeps the first `count` items. It needs `0 < block <= count` and `block <= len(xs)`, and both counts have known sources like any number. A `Series` must be cut with `as_of_cut` first. `sample(key,dist,event)`, `believe(key,dist)`, `ar1(key,start,day,rho)`, `scenario(Enum)`, `observe(weight)`, `shadow(Policy,view)` and `measure(sensor,key,value,release)` are typed operations. `peek(place)` reads the unrestricted fields of a linear value without consuming it. `as_of_cut(series,t)` is the only read of a `Series<T>` and gives `List<Record<T>>` with fields `id: String`, `event: Date`, `available: Date` and `value: T`. `update` accepts `List<T>` or `List<Record<T>>`. Policies specify the baseline generative law. Decision arguments specify accessible information. See [core](CORE_CALCULUS.md) for grades and contracts.
- Handler calls take unevaluated model arguments. `expected(e)`, `probability(e)`, `never(e)`, `by_scenario(S,e)`, `assume_prior(S,weights,e)`, `under(theory,rule,Policy,e)`, `compare_actions(rule,Policy,e)`, `by_policy(Policy,e)`, `natural(Policy,e)` and `oracle(e)` have the scopes in [stochastic semantics](STOCHASTIC_SEMANTICS.md). `Grid(Policy,[param, …],candidate)` may stand as the policy argument of `under`, `compare_actions` or `by_policy`. `compare_actions(rule,Policy,e)` is `under(CDT,rule,Policy,e)` with one more static rule: `e` has no free `Link<Policy>`, otherwise E-POLICY. `mean(dist)` is analytic. `best` returns a list, `value` a score. Report, check and reject are independent roots. A report may give a raw outcome or a handled result. One of type `List<(Date, T)>` or `List<(Int, T)>`, with `T` a number or `By<H,T>`, is a [trajectory](HOST_ABI.md#trajectories-v0-core). `by_policy(Policy,e)` is a table of such results by candidate and stands alone in a report or inside `by_scenario`. The xray declaration names a report. See [diagnostics](DIAGNOSTICS.md) for test operators.

## Query extension [v1-solver]

Add atom `witness where block` and calls `frontier(grid, |x| prefer(a(x), b(x)))` and `solve(grid, |x| constraint(x))`. Grids are explicit ordered lists. Use ordinary lambdas for constraints. No implicit logic variables.
