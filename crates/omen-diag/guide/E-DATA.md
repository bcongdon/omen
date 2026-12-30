# E-DATA: an input is missing or invalid

No binding for a hook, a wrong wire value, two providers at one priority, an unused host
ID, a snapshot dated after as-of, a `Series` record with bad version data, or a failed
`require` guard. The message has the field path.

```omn
data Trials: List<Bool>;
report n = fold(Trials, 0, |count, t| count + 1);
```

A run needs a binding. Add a fixture, or pass `--data` with an entry for this hook:

```omn
data Trials: List<Bool>;
provide Trials = [true, false, true];
report n = fold(Trials, 0, |count, t| count + 1);
```

For snapshot errors compare the entry with `omen guide host`: exact field names, the
canonical `schema` string, no coercions (`"true"` is not a Bool), enum values as `tag`
and `args`, quantities as `amount` and `unit`.

A table problem names file, row and column, with the header as row 1. Fix the cell: numbers
are plain (`1200`, `0.05`, not `$1,200` or `5%`), columns are the field names, and a file that
names no hook needs `--data Hook=path.csv`.

A guard failure means the model's premise about the run date is false:

```omn
require now <= date("2030-01-01");
data Trials: List<Bool>;
provide Trials = [true, false, true];
report n = fold(Trials, 0, |count, t| count + 1);
```

Running this with a later `--as-of` fails before any fitting. Change the model's dates on
purpose, not the guard alone.

Traps:

- A `provide` fixture is made-up data. Do not report its results as measurements.
- Backdating `synced_at` or editing `schema` to get past a check falsifies the record.
- Deleting a rejected row changes the fitted result. Fix it at the source.
