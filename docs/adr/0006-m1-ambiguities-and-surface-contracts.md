# ADR 0006 — M1 ambiguities and surface contracts

**Decision for M2 · 2026-12-29.** These rules amend the [grammar](../spec/GRAMMAR.md), [core](../spec/CORE_CALCULUS.md), [stochastic semantics](../spec/STOCHASTIC_SEMANTICS.md) and [host ABI](../spec/HOST_ABI.md). Examples below are target forms. Keep parsing, name resolution, typing and execution in their respective phases.

## 1. Project root and stochastic identity

Use the nearest ancestor directory containing a regular `omen.toml`, starting at the entry file’s directory. Without a marker, use the entry directory. M2 uses the file only as a marker. An empty file suffices. No dependency resolution or configuration keys. The working directory matters only for locating the CLI argument. Adding a marker may intentionally change existing module IDs. For multiple entries sharing draws, place one marker above all of them.

The CLI resolves the real entry location first and passes a project-relative entry and source map to the shared compiler. WASM callers supply the same rooted map directly. The virtual root is the map root. Neither HIR nor WASM searches a filesystem. Canonical entry and map keys use relative, case-sensitive UTF-8 paths with forward slashes and a final `.omn`. Reject absolute, drive-qualified, empty, dot or parent components in wire keys. Resolve **source import strings** relative to the importing file. Normalize `.` and `..` before lookup, rejecting traversal above the root even if a later component would re-enter it. Native loading must reject symlink escapes and alternate spellings of the same module. A nested marker does not rebase imports mid-compilation.

Deduplicate by normalized path. Keep the dotted project-relative stem for public module, hook and declaration names. Reject ambiguous dotted stems. Encode the RNG namespace string as the canonical path **including** `.omn` for ordinary code and append `::functionName` for a stochastic function. Forbid colons in paths. Thus `a.omn::b` differs from `a/b.omn`. Preserve the declared key, stage, world and counter rules. Never include the entry, alias, checkout path or working directory in the namespace. Pin this encoding in the RNG bundle and reject incompatible replay.

**Canary.** With a marker above `runs/a.omn` and `other/b.omn`, both may import `../lib/sea.omn`. Both resolve hook `lib.sea.Log` and stochastic namespace `lib/sea.omn::swell`. Require identical keyed draws from native and virtual maps. Without the marker the CLI rejects both escaping imports.

## 2. Private hooks and transitive effects

Keep `data` private by default. `pub data` permits qualified source reads and fixture binding by importers. Visibility governs Omen names. The host still sees the exact hook ID and schema needed to supply every reachable dependency. A fixture never erases a function’s row.

An omitted `needs` infers every transitive label. An explicit row remains an upper bound, including private hooks. Add one row-only abbreviation for the awkward case:

~~~omn
import "offshore_commissioning.omn" as build;
fn completion(h: Date) -> By<Date, Date>
    needs { DataOf<build.complete>, Sample, Believe } {
    build.complete(h)
}
~~~

Resolve `DataOf<f>` to a visible, directly called function symbol. Expand it after callee inference to precisely the Data labels of its inferred body row, including transitive private hooks. Deduplicate by canonical hook ID. It grants no access to the private names, adds no other labels and disappears before MIR. Reject cycles or an unresolved projection. Expose expanded IDs and dependency spans in diagnostics and cache dependencies. A changed callee row invalidates callers. Authors requiring a frozen list can use explicit `Data<H>` for visible hooks.

Here `Data<build.Outages>` and a direct read both fail E-NAME if Outages is private. Omitting DataOf from the explicit bound fails E-EFFECT. Omitting the entire clause succeeds. Adding a new non-data effect below `complete` must still fail the displayed bound.

## 3. Units

*Superseded by [ADR 0011](0011-user-and-scaled-units.md): units can be declared, and `Share` left the prelude.* Keep a closed Edition 0 prelude. Base units are `USD`, `Share`, `Days`, `Weeks`, `Month` and `Year`. `Duration` aliases Days. `Rate<D>` aliases the indicated quantity, so `Rate<1/Year>` is reciprocal Year. Preserve `PreTax<USD>`, `AfterTax<USD>` and `RealUSD<Y>` as distinct nominal atoms with a literal calendar-year index Y. Reject unsupported bases and implicit erasure. Use the same registry for suffixes, types, wire units and the guide. Defer user-defined `unit` and `nominal` declarations to v1. Calendar months and years have no fixed day count.

## 4–6. Patterns and lambda boundaries

| Item | Binding rule |
|---|---|
| 4. Tuple patterns | Add `pat = … \| "(" ")" \| "(" pat ")" \| "(" pat "," [pat {"," pat} [","]] ")"`. Empty parentheses match Unit, `(a)` groups, `(a,)` is a singleton tuple and `(a,b)` destructures two fields. Recurse in let and match. Enforce arity, unique binders, irrefutable lets and linear consumption. Preserve the singleton comma in formatting. |
| 5. Wildcards | Lambda parameters are one or more comma-separated names or `_`, with an optional trailing comma. Each underscore occupies a distinct typed slot and binds nothing. Allow `\|acc, _\| acc` in fold. Ignoring a linear item fails E-LINEAR. Defer general pattern parameters. |
| 6. Lambda body | Retain M1’s block boundary. `\|x\| { a } + 1` parses as `(\|x\| { a }) + 1` and fails ordinary addition typing. Write `\|x\| { a + 1 }` to add inside. A non-block body extends to its enclosing delimiter. Require parse–format–parse identity. |

## 7. Root identity

Keep separate source namespaces. Emit `report:<module>.<name>` and `check:<module>.<name>` in HIR stable IDs, reports, diagnostic context, site prefixes, replay and graph references to query roots. For entry `trade.omn`, `report foo` and `check exact foo` yield `report:trade.foo` and `check:trade.foo`. Reject duplicates within a kind. Keep `xray foo;` and CLI `--root foo` as entry-report lookup. Also accept its fully qualified report ID on the CLI. Use `reject:<module>.<zero-based reject ordinal>` for anonymous rejection tests. The model digest protects ordinal replay. Root identity never enters RNG addresses.

## 8. Expected rejections

Parse the complete file first. `reject` can assert one registered primary error raised by HIR, types or MIR on its isolated fragment. Ordinary diagnostics outside the fragment still count. Disallow E-SYNTAX, warnings and request, execution or inference failures as targets. Report E-CHECK on a well-formed block naming an ineligible target. Malformed source always yields normal parser diagnostics. Use separate invalid-source golden files for E-SYNTAX. No execution or syntax recovery constitutes a passing rejection.

## 9. Concrete surface contracts

The signatures use schematic T and N. Implement the following built-in forms in M2. Preserve source unions, effects, [epochs](0004-bitemporal-epochs-and-measurements.md) and [numeric domains](0003-policy-linkage-conditional-act-and-search.md#numeric-domains) through every operation.

| Form | Contract |
|---|---|
| `calibrated(value: T, n: Int, src: String) -> T` | Unrestricted value of T, positive compile-time Int count and nonblank literal source string. The result has the same type T as value. Count is metadata. Add a Calibrated ID and retain existing dependencies. Permit unmarked ground input literals under the marker. Actual log fitting uses update. |
| `simplex([p0, …]) -> Simplex<N>` | Infer positive N from a fixed literal list of Prob values. Require exact unit sum in Rat. For Real use the documented 1e−12 tolerance and recorded normalization. Fail invalid constants with E-REFINEMENT. No unchecked cast. |
| `Categorical([x0, …], w) -> Dist<T>` | Nonempty fixed-length list of unrestricted, comparable, distinct outcomes of T and matching Simplex<N>. Preserve list order and skip zero masses. The constructor is pure. Draw through `sample(key, law, event)`. Exact mode requires finite exact support and rational weights. |
| `assume_prior(S, w, e)` | S is a nullary-variant scenario enum. Require a Simplex with an explicit Fact, Calibrated or Guess source for every weight in declaration order. Marking the whole vector qualifies. Suspend e, bind that axis once per world to a shared keyed **Believe** draw and remove only its Scenario label. Allocate the key from the nominal axis ID in a reserved prior namespace. Keep the chosen state hidden from policy views. Leave all other axes outstanding. Distinct prior sites for the same axis in one binding scope are invalid. |
| `update p from log using Normal(r)` | p and log remain paths, including a named vintage cut. Extend the likelihood production to accept one parenthesized variance expression for Normal only. In M2 require a known, pure, positive Real variance, a Normal prior and List<Real> observations available at the fit cut. No implicit standard deviation or default variance. Return Dist<Real>. Keep bare Bernoulli and Poisson for the other conjugate pairs. |
| `days(w: Weeks) -> Days` (any unit of time since ADR 0011), `weeks(d: Days) -> Weeks` | Multiply or divide by seven in the selected numeric domain. Fractions are valid quantities. Date arithmetic requires integral Days. |
| `after_tax(gross: PreTax<USD>, rate: Prob) -> AfterTax<USD>` | Return gross × (1 − rate) with the new basis. This is an explicit effective-rate calculation. Derive the rate separately for a progressive schedule. No generic retag, reverse conversion or implicit inflation adjustment. |
| `require now <= date("2030-03-01");` | Module-level entry guard. M2 accepts `require expr;` with `&&` and `<`, `<=`, `==`, `>=`, `>` over now and closed date constants. Collect reachable module requirements once and expose them as checked premises. Validate before fitting or simulation against the pinned run date. A failed guard gives E-DATA. No unchecked assume, hidden inputs or rejection sampling. |
| `type Fraction = Real where 0 <= self && self <= 1;` | Bind self lexically to the proposed base value only in the pure Boolean predicate. Reject shadowing there. Apply normal refinement proof and checked-constructor rules. No implicit self elsewhere. |

~~~omn
enum Mix { Low, High }
let weights = guess(simplex([1 / 3, 2 / 3]), "illustrative prior");
fn high() -> Bool { scenario(Mix) == High }
report prior_mass = probability(assume_prior(Mix, weights, high()));
~~~

The expected mass is 2/3 in exact arithmetic. A bare simplex is sufficient for validation but supplies no prior provenance. For a finite ordinary draw, `sample("mix", Categorical([Low, High], weights), now)` explicitly models a public event. Keep it distinct from a hidden epistemic prior.

**Deferred to M3.** Gaussian `copula` and moving-block `bootstrap` remain algorithm descriptions in [stochastic semantics](../spec/STOCHASTIC_SEMANTICS.md#processes-v0-core). No M2 built-ins or implicit host fallbacks. Keep `ar1` as the Edition 0 process primitive. Both arrived with [ADR 0012](0012-correlated-inputs.md).

## 10. Mathematical constants

Keep `pi` and expose Euler’s number as `EULER`. Both are Math-grade Real values and unavailable in Rat-only evaluation. Remove bare `e` from the prelude. Unbound `e` is E-NAME, while a local `e` resolves normally. No new elementary-function API is required.

## M2 verification

Synchronize the prelude, guide and formatter fixtures. Run the namespace, effect, tuple, wildcard, precedence and root canaries above on native and WASM. Add exact prior and invalid-simplex tests, a guard failure before provider fitting, plus Normal(variance) and unit conversion checks. For the Normal canary, prior mean 0 and variance 1 with one observation 2 of variance 1 must give posterior mean 1 and variance 1/2. Require all nine models to resolve after the migrations in ADRs 0002–0005. No compiler behavior changes merely by landing this record.
