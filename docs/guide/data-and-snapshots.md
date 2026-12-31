# Data and snapshots

A model has no access to files, the network or a clock. It declares what it needs with
`data`, and you hand the records in when you run it.

## Hooks and fixtures

<!-- omen-test: name turnout.omn | test -->
```omn
// How many turn up to a weekly repair cafe? Invented.
struct Evening { day: Date, visitors: Int }
data Log: List<Evening>;
provide Log = [
    Evening { day: date("2029-11-07"), visitors: 9 },
    Evening { day: date("2029-11-14"), visitors: 12 }
];
fn typical() -> Real { fold(Log, 0, |total, e| total + e.visitors) / len(Log) }
report average = typical();
```

`data` is the hook. `provide` is a fixture: stand-in records kept in the source, so the model
checks and tests on its own. Anything you pass with `--data` replaces the fixture. Do not
quote results from a fixture as if they were measured.

A hook is named by its module and its name, here `turnout.Log`.

## CSV and TSV

A table needs a header row, with one column per field.

<!-- omen-test: name log.csv -->
```csv
day,visitors
2029-11-07,9
2029-11-14,12
2029-11-21,15
2029-11-28,16
```

```text
$ omen run turnout.omn --as-of 2030-01-01 --data log.csv
omen run  as of 2030-01-01  seed 0  10,000 worlds  model 1b378f4f

turnout.average: mean 13
...
sources
  Fact  turnout.Log  data hook turnout.Log  (urn:omen:file:log.csv)
```

The file name `log.csv` picked the hook `Log`. When the names differ, say which hook you
mean with `Hook=path`:

<!-- omen-test: name december.tsv -->
```tsv
day	visitors
2029-12-05	20
2029-12-12	24
```

```text
$ omen run turnout.omn --as-of 2030-01-01 --data Log=december.tsv
omen run  as of 2030-01-01  seed 0  10,000 worlds  model 1b378f4f

turnout.average: mean 22
```

Each `--data` supplies a whole hook. Two files for one hook are E-DATA, so join them first.
A bad cell is E-DATA too, with the file, row and column. Numbers are plain: `1200`, not
`$1,200`. A table counts as a `Fact` and is never stale.

## JSON snapshots

Use JSON when you need to say where records came from, how they were obtained and how long
they stay fresh.

<!-- omen-test: name cafe.omn -->
```omn
data Visitors: List<Int>;
provide Visitors = [9, 12];
report busiest = fold(Visitors, 0, |best, n| max(best, n));
```

<!-- omen-test: name visitors.json -->
```json
[
  {
    "hook": "cafe.Visitors",
    "schema": "List<Int>",
    "standing": "Fact",
    "source_uri": "urn:example:sign-in-sheet",
    "synced_at": "2029-12-01T00:00:00Z",
    "max_age_days": 7,
    "n": null,
    "value": [14, 17, 11]
  }
]
```

```text
$ omen run cafe.omn --as-of 2030-01-01 --data visitors.json
omen run  as of 2030-01-01  seed 0  10,000 worlds  model 8ab8356b

cafe.busiest: mean 17
...
sources
  Fact  cafe.Visitors
      data hook cafe.Visitors  (urn:example:sign-in-sheet, synced 2029-12-01T00:00:00Z, STALE)
```

The entry is a month old and its limit is 7 days. The run goes on, marks the source STALE and
prints W-STALE-FACT on standard error. Fetch a new snapshot. Editing `synced_at` only hides
the age.

The fields and value encodings are listed by `omen guide host` and in the
[host ABI](../spec/HOST_ABI.md). `standing` is `Fact`, or `Calibrated` with the sample size
`n`. A `source_uri` is a label and is never fetched.

## Extra hooks

An entry for a hook the model does not read is an error, since it usually means a typo. If
one snapshot file serves several models, pass `--allow-unused-data`.

## Records that get revised

Published figures are often corrected later. A `Series<T>` keeps every version of each
record, and `as_of_cut` returns what was visible on a date. A model that replays an old
decision then cannot use a correction that arrived afterwards.

<!-- omen-test: test -->
```omn
require date("2030-01-01") <= now;

data Readings: Series<USD>;
provide Readings = [
    ("jan", date("2029-10-01"), date("2029-10-05"), 0, Some(40.USD)),
    ("jan", date("2029-10-01"), date("2029-12-01"), 1, Some(46.USD)),
    ("feb", date("2029-11-01"), date("2029-11-05"), 0, Some(52.USD))
];
facts "the made-up rows above, added by hand" {
    let as_revised = 98.USD;
}

fn total(cut: Date) -> USD { fold(as_of_cut(Readings, cut), 0.USD, |sum, row| sum + row.value) }
report then = total(date("2029-11-15"));
report today = total(date("2030-01-01"));

check exact first { assert_eq(total(date("2029-11-15")), 92.USD) }
check exact revised { total(date("2030-01-01")) == as_revised }
```

A row is `(id, event date, date it became available, revision, value)`, with `None` as the
value for a deletion.

`require` states what the model assumes about the run date. Running it with an earlier
`--as-of` fails with E-DATA.
