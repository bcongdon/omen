# host

A model has no ambient I/O, clock or randomness. Inputs come from `data` hooks.

```omn
data Outages: List<Bool>;
provide Outages = [false, true, false];
report seen = fold(Outages, 0, |n, x| if x { n + 1 } else { n });
```

The project root is the nearest directory at or above the entry file that holds an
`omen.toml` (an empty file will do), else the entry's directory. Imports cannot leave it.

`provide` is an in-source fixture. A host snapshot entry replaces it by qualified hook ID:
module path with `/` as `.`, then the name (`offshore_commissioning.Outages`).

`--data PATH` is a JSON array of entries with exactly these fields:

```json
{"hook":"offshore_commissioning.Outages","schema":"List<Bool>","standing":"Fact",
 "source_uri":"urn:fixture:harbor","synced_at":"2029-12-31T00:00:00Z",
 "max_age_days":7,"n":null,"value":[false,true,false]}
```

- A `Series<T>` value is an array of records `id`, `event`, `available`, `revision`,
  `value` (null for a deletion, else `{"some":x}`), with every old version kept.
- `standing` Fact needs `n` null. Calibrated needs a positive integer `n`.
- `source_uri` is absolute with no credentials and is never fetched.
- `synced_at` is UTC RFC 3339, compared with as-of at 00:00 UTC. Future is rejected.
- Values: ISO date strings; arrays for List/Vec; key-value pairs in order for Map;
  exact-field objects for records; null or `{"some":x}` for Option; `tag` and `args`
  for enums; `amount` and `unit` for quantities. No coercion, no unknown fields.
- Errors: unused host ID, duplicate, missing binding, schema mismatch (E-DATA).
- `--allow-unused-data` (`allowUnusedData`) on run, test and xray ignores entries for hooks
  nothing here reads. The data digest covers only the entries used.

- `--no-sweeps` (`noSweeps`) on run and weighted xray skips sensitivity trials. The default runs them.
- `--cache` or `--cache-dir DIR` on run, test and xray keeps results between runs in a
  private SQLite file (`~/.cache/omen` or DIR). Answers are the same bytes, sooner after
  an edit. Off by default. Native command line only.
- `--backend scalar|soa|jit` on run, test and xray picks what runs the worlds: one at a
  time, 64 at a time (default), or with machine code if the build has it (`--jit`).
  Answers are the same bytes. Native command line only.

## ABI omen/0

Request: `abi` "omen/0", `op`, `entry` (relative file, null for guide), `files` (path to
source text), `options` (camelCase flag names; `seed` is a decimal string), `data`.
Response: `abi`, `op`, `exit`, `diagnostics`, `report`, `graph`, `text`; unused are null.

```text
exit 0  success
exit 1  model, test or format mismatch
exit 2  request, data or replay failure
exit 3  internal error
```

WASM exports `alloc(len)->ptr`, `invoke(ptr,len)->u64` (ptr in the high 32 bits, length in
the low), `free(ptr,len)`. Requests are limited to 16 MiB. One instance per worker.
No absolute paths or `..` in `files`. `fmt` returns source and never writes implicitly.
