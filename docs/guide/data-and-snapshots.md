# Data and snapshots

An Omen model has zero ambient authority: it cannot open files, hit the network, or read the system
clock. Instead, the model declares the typed inputs it expects using `data`, and you pass the
actual records in when you run it.

## Hooks and in-source fixtures

<!-- omen-test: name turnout.omn | test -->
```rust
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

Here `data Log: List<Evening>;` declares the hook (identified globally by module and name, so
`turnout.Log`), while `provide Log = ...;` supplies an in-source fixture so the file can be checked
and tested standalone. Anything you pass via `--data` overrides the fixture completely. To be
clear, fixtures are just synthetic stand-ins for development and tests -- don't quote results from a
`provide` block as real observations.

## CSV and TSV tables

Plain tables need a header row with one column per struct field:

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

Because the filename `log.csv` matches the hook `Log`, Omen binds it automatically. When the
filename doesn't match (or when a model has multiple hooks), prefix the path with `Hook=`:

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

Each `--data` flag supplies one complete hook -- passing two files for the same hook is an
`E-DATA` error, so concatenate them beforehand if needed. Malformed cells also fail with `E-DATA`
pointing at the exact file, row, and column. Keep numbers plain (`1200`, not `$1,200`). CSV and
TSV inputs are treated as `Fact` standing with no expiry timestamp, so they never go stale.

## JSON snapshots

When you want to track where a dataset came from, whether it's a `Fact` or `Calibrated` estimate,
and how old it's allowed to get, pass a JSON snapshot instead:

<!-- omen-test: name cafe.omn -->
```rust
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

Because the snapshot is a month old and `max_age_days` is 7, Omen still completes the run, flags the
source as `STALE` in the ledger, and prints `W-STALE-FACT` on stderr. (Resist the urge to hand-edit
`synced_at` to silence the warning -- refresh the actual data.)

You can look up the exact JSON fields and value encodings offline with `omen guide host` or in the
[host ABI](../spec/HOST_ABI.md). `standing` can be `Fact` (with `n: null`) or `Calibrated` (with
the sample size `n`), and `source_uri` is strictly a label: Omen never fetches URLs.

## Extra hooks in shared snapshots

By default, passing a snapshot entry for a hook that the model never reads fails with `E-DATA` (it
usually catches typos). If you maintain one shared snapshot file for several models, pass
`--allow-unused-data` to skip entries the current model doesn't reference.

## Vintage series (records that get revised)

Real-world datasets get corrected after publication. If you want to backtest or replay a past
decision honestly, you can't let a model see a December revision when pretending to stand in
November. `Series<T>` stores every revision of each record alongside both its event date and the
date it first became available, and `as_of_cut` slices the series to what was actually visible on a
given date:

<!-- omen-test: test -->
```rust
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

In a `provide` fixture, each tuple is `(id, event_date, available_date, revision, value)`, where
`None` marks a deletion. Notice the `require` line at the top: it guards the `--as-of` date so the
model can prove `2030-01-01 <= now` statically (running with an earlier `--as-of` fails up front
with `E-DATA`).
