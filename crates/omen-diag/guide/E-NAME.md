# E-NAME: unknown, duplicate or inaccessible name

A name is undeclared, ambiguous, declared twice, or private to another module. Import
cycles and imports that escape the project are also E-NAME. The diagnostic lists
qualified candidates.

```omn-fragment
fn rain() -> Bool { sample("rain", Bernouli(guess(0.3, "rate")), now) }
report r = probability(rian());
```

`Bernouli` and `rian` do not exist.

```omn
fn rain() -> Bool { sample("rain", Bernoulli(guess(0.3, "rate")), now) }
report r = probability(rain());
```

Also check:

- Enum constructors live in the module namespace, so two enums cannot both declare `Low`.
- An imported name needs its alias (`lib.thing`) and `pub` at its declaration.
- Imports are relative to the importing file and must form a DAG.
- Prelude names are listed in `omen guide std`. A local or declaration may reuse one.
- There is no `e`; Euler's number is `EULER`.
- `data` is private unless `pub data`. `needs { DataOf<other.f> }` covers hooks you
  cannot name.
- Report and check names are unique within their kind. `xray` names a report.

Trap: a candidate with a similar spelling may be a different quantity. Confirm what it
means before substituting it.
