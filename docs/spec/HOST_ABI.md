# Host ABI and compiler boundaries [v0-core]

Edition 0. The language has no ambient authority. Native and wasm32-unknown-unknown use the same parser, checker, inference code, bytecode evaluator and wire objects. All operations take immutable bytes and explicit configuration. No clock, file, network, host callbacks, registries or entropy are visible inside a world.

## Project root and module paths [v0-core]

The project root is the nearest ancestor of the entry file's directory, that directory included, containing a regular file `omen.toml`. Without one it is the entry directory. The file is only a marker and may be empty. The CLI resolves the real entry location first and passes a project-relative entry and source map to the compiler. WASM callers supply the rooted map directly, and neither HIR nor WASM searches a filesystem. Keys are relative, case-sensitive UTF-8 paths with forward slashes ending in `.omn`, without absolute, drive-qualified, empty, `.` or `..` parts or colons. Import strings resolve from the importing file, and traversal above the root is rejected even if a later part would re-enter it. Native loading rejects symlink escapes and alternate spellings of one module. A nested marker does not rebase imports. Modules are deduplicated by normalized path, and ambiguous dotted stems are rejected. Entries that share draws need one marker above all of them.

## Hooks and fixtures [v0-core]

A declaration `data H: T;` generates a fully qualified hook and a schema fingerprint. A read adds Data<H> to the inferred needs row and sees the data as of now. Hooks are private unless declared `pub data`, but the host sees the exact ID and schema of every reachable hook. A root `provide H = literal;` is a deterministic in-source fixture. Host bindings replace fixtures by exact qualified ID when supplied. Tests always use fixtures unless given an explicit snapshot. Report each selected provider. Reject duplicates at the same priority, unused host IDs, absent required bindings and schema mismatches. No fetching from source_uri.

`--allow-unused-data` (wire option `allowUnusedData`, a Boolean, on run, test and xray) ignores entries for hooks that no selected root reads, including hooks the program does not declare, so that one snapshot file can serve several entry files. An ignored entry must still be an object with exactly the entry fields and a string `hook`, and no hook may be named twice; its other fields are not read and it raises no staleness warning. Everything else about the remaining entries is validated as before. `dataDigest` covers the providers actually used, so it is the same with or without ignored entries, and a replay token does not record the option.

For a request with asOf 2030-01-01 the following is a snapshot entry. The source URI identifies a synthetic log.

~~~json
{
 "hook":"offshore_commissioning.Outages","schema":"List<Bool>","standing":"Fact",
 "source_uri":"urn:fixture:harbor","synced_at":"2029-12-31T00:00:00Z",
 "max_age_days":7,"n":null,"value":[false,true,false,false,true,false]
}
~~~

- Exact fields as above. Schema is the canonical expanded type string, with nominal paths, ordered fields, refinements and unit exponents, compared bytewise. A declared unit is written by its own name, such as `USD/Seat`, and by its stable ID, `USD/plans.Seat`, when another loaded unit or the prelude has the same name. Its BLAKE3 digest is the fingerprint. Hook ID is project-relative module stem with slash replaced by dot, then declaration name. Reject ambiguous module stems. Require absolute source URI without credentials, explicit UTC RFC 3339 timestamp and nonnegative integer age limit or null. Fact requires n=null. Calibrated requires positive integer n and provenance of the fit. Hook schemas must be unrestricted first-order values. A provider cannot label itself Math.
- A `Series<T>` entry's value is an array of version records with exact fields `id` (string), `event` (date), `available` (date the version was first available), `revision` (integer) and `value` (null for a deletion, otherwise `{"some":x}`). Require event ≤ available. Reject ambiguous revision order, inconsistent IDs or missing vintage metadata with E-DATA. The provider keeps old versions: a latest-only snapshot cannot reconstruct the past. The same fields in a `provide` fixture are written as a list of tuples `(id, event, available, revision, Some(value))`, with `None` last for a deletion. Models read a series only through `as_of_cut`. The whole-snapshot digest stays in the replay envelope and is never visible to model code.
- Decode UTF-8 JSON or deterministic CBOR with text keys, no duplicate keys, indefinite encodings, tags or nonfinite numbers. Both map to the JSON data model. Booleans and strings are strict. Use safe integral numbers for Int, finite numbers for Real, ISO dates, arrays for List/Vec, ordered key-value pairs for Map, exact-field objects for records, null or a single some field for Option, objects with tag and args for enums, and objects with amount and unit for quantities, as in `{"amount":2.5,"unit":"USD/Seat"}`. The unit is the one in the schema: an amount in another scale of the same dimension is not converted. Reject unknown fields, malformed dates, duplicate map keys, dimension or refinement errors with E-DATA and a JSON Pointer. No coercions.
- **Tables.** An item of `data` is an entry, or a table with exactly `hook` (string or null), `format` (`csv` or `tsv`), `file` (a name without `/` or `\`) and `text`. The engine parses and types it, so hosts agree byte for byte. A table is a `Fact` with `n` null and `source_uri` `urn:omen:file:` plus the percent-encoded name. It states no time: the report's `syncedAt` is null, it has no age limit and never goes stale, and hosts read no file times. `dataDigest` covers the typed values as for an entry. `Calibrated` standing and freshness need a JSON entry.
  - *Hook.* A string `hook` is a qualified ID, or a declaration name that exactly one hook has. With null the engine takes the file name without its extension: (1) a qualified ID or unique declaration name; (2) the same ignoring case, `_` and `-`, if unique; (3) the only hook the selected roots read. Otherwise E-DATA, listing the hooks. `allowUnusedData` passes over a table whose hook is named or matched but not read, without parsing it. A table with no hook is always an error, and two providers for one hook stay one.
  - *Text.* RFC 4180 quoting, with a tab delimiter for TSV; CRLF or LF; a BOM and a final line break are optional. Cells are not trimmed. Unterminated or stray quotes, text after a closing quote and ragged rows are errors. The first row is a header.
  - *Columns.* `List` or `Vec` of records: the field names in any order, nested fields dotted (`cost.low`), no missing, unknown or repeated ones. `List` or `Vec` of scalars, `Simplex` and a single scalar hook: one column of any name, which must not itself read as a value (except text). A record hook or scalar hook takes exactly one data row. `Map`: `key` and `value`, or `value.field`. `Series`: `id`, `event`, `available`, `revision`, `value` or `value.field`, and optionally `deleted`, a Boolean whose true rows have empty value cells. Lists inside rows, tuples and enums with payloads have no table form.
  - *Cells.* Numbers as JSON writes them, exact for `Int` (within 2^53) and `Rat`, rounding as JSON does for `Real`; `true`, `false`, `TRUE`, `FALSE`; ISO dates; `String` verbatim; an enum variant by name; empty for `None` of an `Option`. A quantity is a plain number in the schema's unit, and its header may state it as `price [USD/Seat]`, which must match exactly. Refinements apply as for JSON.
  - *Errors.* E-DATA with `file`, and `row` and `column` where there is one, in the context. Rows count as a spreadsheet shows them: the header is row 1, and a quoted line break starts none.
- Compare synced_at to asOf at 00:00:00 UTC. Reject future snapshots. Warn if elapsed seconds exceed max_age_days × 86400. Time-indexed evidence also requires a validated record cutoff. Snapshot labels attest availability, never truth. Fixtures use a synthetic urn:fixture ID, asOf and no expiry. Freeze validated bindings once, hash sorted canonical decoded records, propagate standing and freshness, then start fitting. Host reads are outside the replay loop. Publishing or registering predictions is a separate host action.

## Invocation [v0-core]

~~~text
omen check ENTRY [--format human|json]
omen run ENTRY --as-of DATE [--data [Hook=]PATH]... [--seed U64] [--worlds N] [--allow-unused-data] [--no-sweeps]
         [CACHE] [BACKEND]
omen test ENTRY [--as-of DATE] [--data [Hook=]PATH]... [--seed U64] [--worlds N] [--replay TOKEN]
          [--allow-unused-data] [CACHE] [BACKEND]
omen xray ENTRY [--root NAME] [--as-of DATE --worlds N [--no-sweeps]] [--allow-unused-data]
          [CACHE] [BACKEND]
omen guide [TOPIC|CODE] [--format human|json]
omen fmt ENTRY [--check]

CACHE is one of --cache, --cache-dir DIR, --no-cache
BACKEND is one of --backend scalar|soa|jit, --jit
~~~

All accept --format. Run and weighted X-ray require a date. Tests default to 2030-01-01, seed 0, 10000 worlds. Run has the same seed and count defaults. Static X-ray omits simulation and dynamic fields are null. Weighted X-ray also accepts data and seed. Test verifies all checks even when report roots are absent. Check validates schemas and guard obligations without requiring live values. Fmt returns canonical source, --check compares bytes. No implicit writes: only `--cache` (`~/.cache/omen/store.sqlite`) or `--cache-dir DIR` (`DIR/store.sqlite`) keeps results between runs, and `--no-cache` says the default. A store never changes a response. One that cannot be trusted is not used, and the command line says so on stderr. `--backend` chooses what runs the worlds of a simulation: `scalar` one at a time, which defines every result, `soa` 64 at a time (the default), or `jit`, which compiles numeric code in a build with the `jit` feature (`cargo build --release -p omen-cli --features jit`, Rust 1.98). `--jit` means `--backend jit`. A backend never changes a response, and one that the build lacks gives way to `soa` with a line on stderr. These are native flags without a wire option. Guide without topic gives one screen of commands and a tiny model. Cards include syntax, std, effects, keys, time, policies, testing, host and every registered code. Bundle locally, including WASM.

The WASM adapter exports `alloc(len:u32)->ptr:u32`, `invoke(ptr:u32,len:u32)->u64` and `free(ptr:u32,len:u32)`. Memory is exported. A successful allocation is nonzero. Invoke borrows validated input until return. High 32 bits are response pointer, low 32 length. The caller copies output, reacquires memory views after growth and frees both buffers once. Zero signals allocation failure. Reject invalid ranges, concurrent invocation on one instance and requests over 16 MiB. Use one instance per worker. JSON is UTF-8. Browser wrappers expose check, run, test, xray, guide and fmt as thin calls to invoke.

Request is an object with required abi="omen/0", op (command), entry (relative file or null for guide), files (path → source text), options (object) and data (array of entries and tables). Options mirror flag names in camelCase, seed is a decimal string and topic or root is a string. No absolute paths or parent traversal. The host resolves files before invocation. Each CLI `--data` adds to it, in order: a path ending `.csv` or `.tsv` (any case) as one table under its base name, any other path as the entries of its JSON array. `Hook=PATH` sets a table's `hook`; the part before the first `=` is one only if it is dotted identifiers, and a JSON path takes none. Response is one object with required abi, op, exit, diagnostics (array of [Diagnostic](DIAGNOSTICS.md) objects), report, graph and text. Use null for unused payloads. Text holds guide, formatted source or check summary. Run emits a report and a graph if requested in source. Test emits a report. Xray emits a graph. Exit 0 succeeds, 1 is a model/test/format mismatch, 2 is request/data/replay failure and 3 is internal. JSON stdout contains exactly the response. Unknown major versions, fields or enum values require renegotiation. Human rendering can change independently.

## RunReport.schema.json [v0-core]

The standalone JSON Schema below defines the report field. Every key is required. Null means unavailable or inapplicable. Empty arrays mean no rows. Use stable project-relative symbol IDs and declaration order, strata by enum order and quantiles by p. A stratum is an ordered list of qualified assignments such as Growth=Down. Report one outcome per root, stratum and policy. For By, pending mass is unconditional, completedMass supplies the conditional denominator and null unconditional quantile with pending=true denotes censoring. Dates are ISO strings. For choice tables expose every candidate and the ordered robust optimum separately. All estimates are finite, all probabilities lie in [0,1] and all counts are nonnegative. Attach diagnostic records to the envelope once. In an inference row logNormalizer is the log mean weight when arbitrary numeric `observe` scores are present; it depends on their scale and is not evidence, and logEvidence is null then.

An outcome's `distribution` is its shape. `cdf` holds the quantiles at p = 0, 0.01, ... 1 over all weight, by the rule of `quantiles`: left inverse, pending worlds last, so entries past `completedMass` are null. Entry 50 is the median and every fifth of `quantiles` agrees with it. `atoms` lists in order each completed value that holds at least one percent of all weight, with its share of all weight. A sampled value counts as repeated only if two worlds share it, or if it is the only one. Read a probability from both: a jump at an atom, a line between two different quantiles. For a law that is reported whole, both come from its formula, and an entry at p = 0 or 1 is null where the law has no quantile there. `distribution` is null for a Boolean, whose mean is its probability, and for a value without order.

~~~json
{
 "$schema":"https://json-schema.org/draft/2020-12/schema",
 "$id":"https://omen.invalid/v0/RunReport.schema.json",
 "type":"object","additionalProperties":false,
 "required":["abi","engine","modelDigest","dataDigest","asOf","seed","worlds","sources","outcomes","trajectories","rankings","deltas","variance","leverage","checks","inference"],
 "properties":{
  "abi":{"const":"omen/0"},
  "engine":{"type":"string"},
  "modelDigest":{"type":"string"},
  "dataDigest":{"anyOf":[{"type":"string"},{"type":"null"}]},
  "asOf":{"anyOf":[{"type":"string"},{"type":"null"}]},
  "seed":{"anyOf":[{"type":"string"},{"type":"null"}]},
  "worlds":{"type":"integer","minimum":0},
  "sources":{"type":"array","items":{"$ref":"#/$defs/source"}},
  "outcomes":{"type":"array","items":{"$ref":"#/$defs/outcome"}},
  "trajectories":{"type":"array","items":{"$ref":"#/$defs/trajectory"}},
  "rankings":{"type":"array","items":{"$ref":"#/$defs/ranking"}},
  "deltas":{"type":"array","items":{"$ref":"#/$defs/delta"}},
  "variance":{"type":"array","items":{"$ref":"#/$defs/variance"}},
  "leverage":{"type":"array","items":{"$ref":"#/$defs/leverage"}},
  "checks":{"type":"array","items":{"$ref":"#/$defs/check"}},
  "inference":{"type":"array","items":{"$ref":"#/$defs/inference"}}
 },
 "$defs":{
  "source":{"type":"object","additionalProperties":false,"required":["id","kind","detail","sourceUri","syncedAt","n","stale"],
   "properties":{"id":{"type":"string"},
    "kind":{"enum":["Fact","Guess","Calibrated","Preference","Decision"]},
    "detail":{"type":"string"},
    "sourceUri":{"anyOf":[{"type":"string"},{"type":"null"}]},
    "syncedAt":{"anyOf":[{"type":"string"},{"type":"null"}]},
    "n":{"anyOf":[{"type":"integer","minimum":0},{"type":"null"}]},
    "stale":{"type":"boolean"}}},
  "quantile":{"type":"object","additionalProperties":false,"required":["p","value","pending","conditional"],
   "properties":{"p":{"type":"number","minimum":0,"maximum":1},
    "value":{"type":["number","string","null"]},
    "pending":{"type":"boolean"},
    "conditional":{"type":"boolean"}}},
  "outcome":{"type":"object","additionalProperties":false,"required":["root","stratum","policy","unit","horizon","completedMass","pending","mean","se","quantiles","distribution","sources"],
   "properties":{"root":{"type":"string"},
    "stratum":{"type":"array","items":{"type":"string"}},
    "policy":{"anyOf":[{"type":"string"},{"type":"null"}]},
    "unit":{"type":"string"},
    "horizon":{"anyOf":[{"type":"string"},{"type":"null"}]},
    "completedMass":{"anyOf":[{"type":"number","minimum":0,"maximum":1},{"type":"null"}]},
    "pending":{"anyOf":[{"type":"number","minimum":0,"maximum":1},{"type":"null"}]},
    "mean":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "se":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "quantiles":{"type":"array","items":{"$ref":"#/$defs/quantile"}},
    "distribution":{"anyOf":[{"$ref":"#/$defs/distribution"},{"type":"null"}]},
    "sources":{"type":"array","items":{"type":"string"}}}},
  "distribution":{"type":"object","additionalProperties":false,"required":["atoms","cdf"],
   "properties":{"atoms":{"type":"array","maxItems":100,"items":{"$ref":"#/$defs/atom"}},
    "cdf":{"type":"array","minItems":101,"maxItems":101,"items":{"type":["number","string","null"]}}}},
  "atom":{"type":"object","additionalProperties":false,"required":["value","mass"],
   "properties":{"value":{"type":["number","string"]},
    "mass":{"type":"number","minimum":0,"maximum":1}}},
  "trajectory":{"type":"object","additionalProperties":false,"required":["root","stratum","policy","unit","steps","paths"],
   "properties":{"root":{"type":"string"},
    "stratum":{"type":"array","items":{"type":"string"}},
    "policy":{"anyOf":[{"type":"string"},{"type":"null"}]},
    "unit":{"type":"string"},
    "steps":{"type":"array","minItems":1,"items":{"$ref":"#/$defs/step"}},
    "paths":{"type":"array","maxItems":25,"items":{"$ref":"#/$defs/path"}}}},
  "step":{"type":"object","additionalProperties":false,"required":["at","p05","p25","p50","p75","p95","mean","pending"],
   "properties":{"at":{"anyOf":[{"type":"string"},{"type":"integer"}]},
    "p05":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "p25":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "p50":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "p75":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "p95":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "mean":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "pending":{"type":"number","minimum":0,"maximum":1}}},
  "path":{"type":"object","additionalProperties":false,"required":["world","values"],
   "properties":{"world":{"type":"integer","minimum":0},
    "values":{"type":"array","items":{"anyOf":[{"type":"number"},{"type":"null"}]}}}},
  "ranking":{"type":"object","additionalProperties":false,"required":["root","stratum","theory","rule","best","scores"],
   "properties":{"root":{"type":"string"},
    "stratum":{"type":"array","items":{"type":"string"}},
    "theory":{"type":"string"},
    "rule":{"type":"string"},
    "best":{"type":"array","items":{"type":"string"}},
    "scores":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["policy","score","dominated"],
   "properties":{"policy":{"type":"string"},
    "score":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "dominated":{"type":"boolean"}}}}}},
  "delta":{"type":"object","additionalProperties":false,"required":["root","stratum","a","b","mean","se","win","tie","pairs","method"],
   "properties":{"root":{"type":"string"},
    "stratum":{"type":"array","items":{"type":"string"}},
    "a":{"type":"string"},
    "b":{"type":"string"},
    "mean":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "se":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "win":{"anyOf":[{"type":"number","minimum":0,"maximum":1},{"type":"null"}]},
    "tie":{"anyOf":[{"type":"number","minimum":0,"maximum":1},{"type":"null"}]},
    "pairs":{"type":"integer","minimum":0},
    "method":{"type":"string"}}},
  "variance":{"type":"object","additionalProperties":false,"required":["root","stratum","policy","group","sources","estimate","se","method"],
   "properties":{"root":{"type":"string"},
    "stratum":{"type":"array","items":{"type":"string"}},
    "policy":{"anyOf":[{"type":"string"},{"type":"null"}]},
    "group":{"type":"string"},
    "sources":{"type":"array","items":{"type":"string"}},
    "estimate":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "se":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "method":{"type":"string"}}},
  "leverage":{"type":"object","additionalProperties":false,"required":["root","stratum","source","rank","action","evpi","lower","upper","unit","flips","reason","sweep"],
   "properties":{"root":{"type":"string"},
    "stratum":{"type":"array","items":{"type":"string"}},
    "source":{"type":"string"},
    "rank":{"anyOf":[{"type":"integer","minimum":0},{"type":"null"}]},
    "action":{"enum":["Research","Reflect","Ignore","Unresolved"]},
    "evpi":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "lower":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "upper":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "unit":{"type":"string"},
    "flips":{"type":"array","items":{"$ref":"#/$defs/flip"}},
    "reason":{"anyOf":[{"type":"string"},{"type":"null"}]},
    "sweep":{"anyOf":[{"$ref":"#/$defs/sweep"},{"type":"null"}]}}},
  "sweep":{"type":"object","additionalProperties":false,"required":["status","lo","hi","worlds","reason"],
   "properties":{"status":{"enum":["flips","stable","skipped","disagreed","failed"]},
    "lo":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "hi":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "worlds":{"type":"integer","minimum":0},
    "reason":{"anyOf":[{"type":"string"},{"type":"null"}]}}},
  "flip":{"type":"object","additionalProperties":false,"required":["a","b","lo","hi","unit","value"],
   "properties":{"a":{"type":"string"},
    "b":{"type":"string"},
    "lo":{"type":"number"},
    "hi":{"type":"number"},
    "unit":{"type":"string"},
    "value":{"type":"number"}}},
  "check":{"type":"object","additionalProperties":false,"required":["root","stratum","policy","mode","status","visits","eligible","hits","violations","replay"],
   "properties":{"root":{"type":"string"},
    "stratum":{"type":"array","items":{"type":"string"}},
    "policy":{"anyOf":[{"type":"string"},{"type":"null"}]},
    "mode":{"type":"string"},
    "status":{"enum":["pass","fail","inconclusive"]},
    "visits":{"type":"integer","minimum":0},
    "eligible":{"type":"integer","minimum":0},
    "hits":{"type":"integer","minimum":0},
    "violations":{"type":"integer","minimum":0},
    "replay":{"anyOf":[{"type":"string"},{"type":"null"}]}}},
  "inference":{"type":"object","additionalProperties":false,"required":["site","stratum","method","ess","particles","logEvidence","logNormalizer","survival","resampled"],
   "properties":{"site":{"type":"string"},
    "stratum":{"type":"array","items":{"type":"string"}},
    "method":{"type":"string"},
    "ess":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "particles":{"type":"integer","minimum":0},
    "logEvidence":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "logNormalizer":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "survival":{"anyOf":[{"type":"number","minimum":0,"maximum":1},{"type":"null"}]},
    "resampled":{"type":"boolean"}}}
 }
}
~~~

## Trajectories [v0-core]

A report of type `List<(Date, T)>` or `List<(Int, T)>`, where `T` is a number or `By<H,T>`, gives one entry of `trajectories` per stratum and no outcome. Under `by_policy(P, …)` it gives one per stratum and candidate, in declaration order, and `policy` is the label that rankings use. Otherwise `policy` is null. Any other result under `by_policy` gives outcomes with `policy` in the same way. `at` is an ISO date or an integer and increases. `unit` is the unit of `T`.

`steps` summarizes all worlds by weight. A quantile that falls among pending worlds is null, `mean` is null while any world is pending, and `pending` is always a number. `paths` holds worlds 0 to 24 whole, without those of weight zero, and with null for a pending step. One `world` number names one world in every trajectory of a report, whatever the stratum, policy, root or number of worlds. A path that no draw affects has `paths` empty.

If the times are empty, do not increase or differ between worlds, the report has a blank outcome and W-INCONCLUSIVE instead. One report keeps at most 50000000 numbers over all worlds, steps, strata and candidates, and more is E-BUDGET.

## XRay.schema.json [v0-core]

Extract reachable typed MIR before destructive optimization. Represent bounded loops as a single fold node with an acyclic step summary or unroll into ordered steps. Never emit a feedback edge. Use a stable digest of module, qualified declaration, instantiation and named binding or normalized AST child path, excluding trivia and byte offsets. Anonymous sibling insertion may change paths. Site records a relative file and byte interval. Provenance lists source IDs from the ledger, also represented by source nodes with those IDs. Edges go from dependency to consumer. Linkage uses a common policy node feeding shadow and act, never a backward action-to-predictor arrow. Mark causal=true only for declared structural dependencies. Evidence and information links are distinct.

Validate unique IDs, reachable roots, endpoint integrity and acyclicity with a topological sort. Order ties by ID. Dynamic node summaries are per-run descriptive aggregates for a single common population. `count` is the number of distinct draws: one that a world reads several times, as a loop does, counts once there, so `mean` and `variance` are those of the draws and not of the reads. Leave null where pooling would mix strata or incompatible units. A static edge has null weights. For a static request set worlds=0 and leave missing seed, asOf and dataDigest null. In contrast, every simulation returns these values. Weights require a named estimation method, same population and units as the destination (squared units for variance). Never infer causation from estimated leverage. Flips reference decision node IDs, source IDs and threshold intervals.

~~~json
{
 "$schema":"https://json-schema.org/draft/2020-12/schema",
 "$id":"https://omen.invalid/v0/XRay.schema.json",
 "type":"object","additionalProperties":false,
 "required":["abi","engine","modelDigest","dataDigest","asOf","seed","worlds","roots","nodes","edges","flips"],
 "properties":{
  "abi":{"const":"omen/0"},
  "engine":{"type":"string"},
  "modelDigest":{"type":"string"},
  "dataDigest":{"anyOf":[{"type":"string"},{"type":"null"}]},
  "asOf":{"anyOf":[{"type":"string"},{"type":"null"}]},
  "seed":{"anyOf":[{"type":"string"},{"type":"null"}]},
  "worlds":{"type":"integer","minimum":0},
  "roots":{"type":"array","items":{"type":"string"}},
  "nodes":{"type":"array","items":{"$ref":"#/$defs/node"}},
  "edges":{"type":"array","items":{"$ref":"#/$defs/edge"}},
  "flips":{"type":"array","items":{"$ref":"#/$defs/flip"}}
 },
 "$defs":{
  "node":{"type":"object","additionalProperties":false,"required":["id","kind","symbol","site","unit","epoch","provenance","effects","policyId","summary"],
   "properties":{"id":{"type":"string"},
    "kind":{"enum":["data","source","fit","sample","believe","scenario","measure","operation","policy","shadow","decision","observation","oracle","fold","reducer","report"]},
    "symbol":{"type":"string"},
    "site":{"type":"string"},
    "unit":{"type":"string"},
    "epoch":{"type":"string"},
    "provenance":{"type":"array","items":{"type":"string"}},
    "effects":{"type":"array","items":{"type":"string"}},
    "policyId":{"anyOf":[{"type":"string"},{"type":"null"}]},
    "summary":{"anyOf":[{"type":"object","additionalProperties":false,"required":["count","mean","variance","pending"],
   "properties":{"count":{"type":"integer","minimum":0},
    "mean":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "variance":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "pending":{"anyOf":[{"type":"number","minimum":0,"maximum":1},{"type":"null"}]}}},{"type":"null"}]}}},
  "edge":{"type":"object","additionalProperties":false,"required":["from","to","port","kind","causal","variance","leverage","method"],
   "properties":{"from":{"type":"string"},
    "to":{"type":"string"},
    "port":{"type":"string"},
    "kind":{"enum":["value","control","noise","evidence","intervention","information","linkage"]},
    "causal":{"type":"boolean"},
    "variance":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "leverage":{"anyOf":[{"type":"number"},{"type":"null"}]},
    "method":{"anyOf":[{"type":"string"},{"type":"null"}]}}},
  "flip":{"type":"object","additionalProperties":false,"required":["node","source","stratum","a","b","lo","hi","unit"],
   "properties":{"node":{"type":"string"},
    "source":{"type":"string"},
    "stratum":{"type":"array","items":{"type":"string"}},
    "a":{"type":"string"},
    "b":{"type":"string"},
    "lo":{"type":"number"},
    "hi":{"type":"number"},
    "unit":{"type":"string"}}}
 }
}
~~~

## Engine and changes [v0-core]

| Cargo crate | Owns | Boundary check |
|---|---|---|
| omen-syntax | tokens, spans, lossless tree, formatter | parse-format-parse identity |
| omen-hir | imports, binding, named sites, sugar | stable IDs and no unresolved names |
| omen-types | rows, units, refinements, epochs, resource use | typed HIR with explicit proof obligations |
| omen-mir | control flow, typed effects, policy links, X-ray extraction, bytecode lowering | preserve address, source, grade and site metadata, verify stack and reachability |
| omen-vm | portable bytecode, immutable inputs, per-world arena | no host I/O, bounds checks, deterministic math |
| omen-infer | world schedule, fitting, interventions, reductions, verification | exercise analytical games and reference enumeration |
| omen-diag | code registry, spans, schema and renderers | no dependency on driver or engine |
| omen-cache | private SQLite store of modules, fits and rows by content | native only, a problem is a miss |
| omen-jit | machine code for the numeric plans of omen-vm | native only, same bytes as the interpreter |
| omen-cli | file and snapshot adapters, CLI, offline guide | one response envelope |
| omen-wasm | memory adapter, embedded guide | same conformance fixtures as CLI |

Front end feeds MIR, VM consumes verified bytecode, inference drives VM through a typed operation interface. Drivers assemble this pipeline. Keep phase-local IDs out of wire formats. Immutable snapshot and posterior banks outlive arenas. Copy only owned report scalars, traces and necessary checkpoints before arena reset. Use deterministic chunk reductions. Benchmark 100000 discrete-event worlds on a named model, machine, build and seed, reporting compile, update and simulation separately. Tens of milliseconds is a goal, not a measured result. No JIT prerequisite.

Canary–Cluster–Verify is Omen's proposed change process. Start with a smallest failing program and expected span or result. Change the owning phase and run its tests. Then run all golden compile failures, finite run passes, all corpus models, schema validation, formatter idempotence and native/WASM trace parity. Record semantic changes in numbered ADRs with rejected alternatives and migration tests. Generate guide signatures and skill examples from one registry. A drift test parses each example, checks mentioned codes and compares embedded cards to source.

## Analysis extensions [v1-solver]

Populate variance, leverage, edge weights and flip intervals only when supported. In v0 return an Unresolved row per applicable guess or preference with null rank and estimates. Report availability in method fields. A solver must keep scenario-specific estimates separate, identify its baseline and include uncertainty. Do not rank by magnitude of a static dependency count.

On run and weighted xray, optional Boolean `noSweeps` defaults to false. When true, skip sensitivity trials including their baseline. Constant rows report `skipped` with zero worlds, null limits and no flips. Rankings and information value still run.

A leverage row for an input has `sweep: null`, and `reason` says why it has no information value: some worlds never draw it, several draws per world, or a ranking the estimate does not cover. A row for a constant carries `sweep`. Its `lo` and `hi` are the least and greatest factors of the constant that ran. Factors that would take it where its uses do not allow it are not tried: outside [0, 1] for a probability, outside (-1, 1) for the persistence of `ar1`, and outside the bounds of a refinement that takes it by name. So `stable` means only that the best actions never changed between them. `flip.value` is the constant as it is now.

## Backend experiments [v2-research]

Any alternate evaluator must preserve keys, causality, observations, error identities and resource safety. New inference guarantees require a distinct method ID and proof scope. Breaking wire changes require a new ABI major.

## Design references [v0-core]

Inspected [Blood at fc29d2a](https://github.com/anomalyco/blood/tree/fc29d2a5fe33c13fba1ce5cec152c03abd1084d2). The [agent guide](https://github.com/anomalyco/blood/blob/fc29d2a5fe33c13fba1ce5cec152c03abd1084d2/AGENTS.md), [skill](https://github.com/anomalyco/blood/blob/fc29d2a5fe33c13fba1ce5cec152c03abd1084d2/skills/blood/SKILL.md) and [offline cards](https://github.com/anomalyco/blood/tree/fc29d2a5fe33c13fba1ce5cec152c03abd1084d2/docs/guide) motivate a short edit loop, generated signatures and drift tests. The [compiler map](https://github.com/anomalyco/blood/blob/fc29d2a5fe33c13fba1ce5cec152c03abd1084d2/compiler/README.md) and [workflow](https://github.com/anomalyco/blood/blob/fc29d2a5fe33c13fba1ce5cec152c03abd1084d2/docs/compiler-workflow.md) motivate phase-local tests. The [effects guide](https://github.com/anomalyco/blood/blob/fc29d2a5fe33c13fba1ce5cec152c03abd1084d2/docs/guide/effects.md) and [language guide](https://github.com/anomalyco/blood/blob/fc29d2a5fe33c13fba1ce5cec152c03abd1084d2/docs/guide/language.md) inform typed providers and checked narrowing. Compare [JSON rendering](https://github.com/anomalyco/blood/blob/fc29d2a5fe33c13fba1ce5cec152c03abd1084d2/compiler/diag/render/json.blood), [reach tracking](https://github.com/anomalyco/blood/blob/fc29d2a5fe33c13fba1ce5cec152c03abd1084d2/pkg/verify/reach.blood) and [shrinking](https://github.com/anomalyco/blood/blob/fc29d2a5fe33c13fba1ce5cec152c03abd1084d2/pkg/verify/shrink.blood). Omen proposes an addressed trace in place of a sequential tape. Its algebraic resumption rules and phase labels are independent design choices.
