# Diagnostic and verification contract [v0-core]

Edition 0. A diagnostic is a stable code plus evidence and possible edits. Its English wording is for readers. Branch on code, phase and structured context. The same record drives terminal, JSON and WASM renderers. Order by relative path, start byte, phase in pipeline order, then code. Suppress derivative errors on poisoned nodes. Never suppress independent errors. Include the shortest dependency path and related introducing spans when available.

## Closed registry [v0-core]

| Code | Trigger and first repair |
|---|---|
| E-SYNTAX | Invalid token, pattern or production. Show expected tokens and smallest enclosing item. |
| E-NAME | Unknown, ambiguous, duplicate or inaccessible declaration, import escape or import cycle. Show qualified candidates. |
| E-TYPE | Incompatible base type, non-exhaustive match, unknown type hole or invalid operator. Show inferred and expected signatures. |
| E-UNIT | Dimensions or nominal money bases differ. Print normalized units and required conversion. |
| E-REFINEMENT | Failed or unproved predicate. Give interval and missing premise or checked constructor. |
| E-PROVENANCE | Unmarked magnitude, missing evidence or contract violation. Trace source through control and calls. Never autofill a citation. |
| E-EFFECT | Unhandled row, mechanism, unrecognized projection or missing provider declaration. List residual labels and handlers. |
| E-SCENARIO | Reducer would weight an unhandled Scenario. Suggest stratification, an explicit prior or robust ranking. |
| E-CLAIRVOYANCE | A decision reads a later, hidden or incomparable input. Show partial order and guard path. |
| E-LINEAR | Use after consumption, dropped token, divergent branches, duplicated capture or invalid checkpoint. Show first use or live set. |
| E-HORIZON | Censored result implicitly unwrapped, incompatible bounds or scalar reducer over By. Handle Pending explicitly. |
| E-KEY | Missing, unstable or incompatible address. Include both law sites and redacted address digest. |
| E-CYCLE | Unbounded recursion, graph cycle or self-prediction through view. Print cycle. |
| E-POLICY | Missing or multiple target actions, invalid linkage, nonfinite view or unsupported intervention. Expose target sites. |
| E-DATA | Missing binding, invalid wire value, conflicting provider, future snapshot or failed run guard. Include field path. |
| E-SUPPORT | Zero total weight or unidentified conditional action. Distinguish exact impossibility from sampler failure. |
| E-NUMERIC | Overflow, division by zero, nonfinite result or numerical iteration failure. Identify operation. |
| E-BUDGET | Declared world, arena, table or exact enumeration limit exceeded. Include limit and usage. |
| E-REPLAY | Malformed token, changed environment, draw drift or failure mismatch. Identify first differing field. |
| E-CHECK | Assertion failed, required site unvisited, unresolved test or incorrect expected rejection. Include check ID and evidence. |
| E-REQUEST | Unknown flag, incompatible schema, unsupported edition or unavailable phase. Show supported range. |
| E-INTERNAL | Broken compiler or VM invariant. Stop and supply redacted reproducer metadata. |
| W-LOW-ESS | Sampled effective size below threshold. Show N, ESS, stage and support fraction. Improve proposal or inspect data. |
| W-SURPRISE | Estimated probability of discrete evidence below 0.001. Inspect likelihood and calibration. Never compare raw continuous densities to this cutoff. |
| W-STALE-FACT | Snapshot older than declared maximum age. List affected reports and source IDs. |
| W-NONTERMINATION | Positive Pending mass by the bound. Report denominator and extend horizon if useful. |
| W-VACUOUS-CHECK | Required site never reached or no positive-weight trials. Test cannot pass. |
| W-INCONCLUSIVE | Unsupported comparison, unresolved statistical threshold, sparse fit or possible event missed by sampling. Show uncertainty. |
| W-ORACLE | Informed benchmark uses unavailable information. Label every dependent ranking. |
| W-DECLASSIFY | A sensor publishes hidden state. Show sensor, rationale, original epoch and release. |
| W-UNPAIRED | Different target weights or missing comparable pairs. Omit undefined statistics. |

Errors before execution stop the affected root. Dynamic E-KEY, E-DATA, E-NUMERIC or exhausted budgets invalidate its entire estimate. Never drop just the offending worlds. Warnings are deduplicated by (code, site, stratum). Report counts in context. Guess and Preference always appear in the source ledger, including when no warning fires.

## Human and JSON views [v0-core]

Given the following line, with `news: Bool @ later`, later strictly after now and a Bool policy view:

~~~omn
decide @ now Invest(news)
~~~

~~~text
error[E-CLAIRVOYANCE] trade.omn:1:21
1 | decide @ now Invest(news)
  |                     ^^^^ available at later
The policy must choose at now. Cannot prove later <= now.
Help: If the trade can wait, move its decision to later.
      Otherwise use a forecast available at now.
Guide: omen guide E-CLAIRVOYANCE
~~~

After choosing to delay, the corrected expression is `decide @ later Invest(news)`. This changes the question and requires human judgment. This is the corresponding diagnostic object inside the response's diagnostics array.

~~~json
{
  "code":"E-CLAIRVOYANCE","severity":"error","phase":"types",
  "message":"Cannot prove later <= now.",
  "primary":{"file":"trade.omn","start":20,"end":24,"line":1,"column":21,"label":"available at later"},
  "related":[{"file":"trade.omn","start":9,"end":12,"line":1,"column":10,"label":"decision epoch"}],
  "context":{"required":"now","available":"later","path":"news -> Invest.view"},
  "fixes":[{"title":"If the trade can wait, move its decision to later.","safe":false,
    "edits":[{"file":"trade.omn","start":9,"end":12,"text":"later"}]},
    {"title":"Otherwise use a forecast available at now.","safe":false,"edits":[]}],
  "guide":"E-CLAIRVOYANCE","replay":null
}
~~~

A second example shows a different kind of modeling error.

~~~text
error[E-SCENARIO] urn.omn:1:1
1 | expected(chance(Black))
  | ^^^^^^^^^^^^^^^^^^^^^^^ unweighted Scenario<Mix>
Help: Keep one mean per mix with by_scenario(Mix, expected(chance(Black))).
Guide: omen guide E-SCENARIO
~~~

The proposed edit produces two labeled means. A single mean needs a justified prior. Neither fix is automatic.

## Diagnostic.schema.json [v0-core]

UTF-8 byte ranges are zero-based, half-open in original bytes. Line and Unicode scalar column are one-based. Terminal rendering may expand tabs. Primary is null for request-level errors. Edits refer to the same immutable source version and cannot overlap. Only syntax-preserving fixes may be safe. Context keys have string values, including decimal counts. The registry above constrains code and severity beyond structural validation.

~~~json
{
 "$schema":"https://json-schema.org/draft/2020-12/schema",
 "$id":"https://omen.invalid/v0/Diagnostic.schema.json",
 "type":"object","additionalProperties":false,
 "required":["code","severity","phase","message","primary","related","context","fixes","guide","replay"],
 "properties":{
  "code":{"type":"string","pattern":"^[EW]-[A-Z]+(-[A-Z]+)*$"},
  "severity":{"enum":["error","warning"]},
  "phase":{"enum":["request","syntax","hir","types","mir","data","vm","infer","test"]},
  "message":{"type":"string"},"primary":{"anyOf":[{"$ref":"#/$defs/span"},{"type":"null"}]},
  "related":{"type":"array","items":{"$ref":"#/$defs/span"}},
  "context":{"type":"object","additionalProperties":{"type":"string"}},
  "fixes":{"type":"array","items":{"$ref":"#/$defs/fix"}},
  "guide":{"type":"string"},"replay":{"type":["string","null"]}
 },
 "$defs":{
  "offset":{"type":"integer","minimum":0},
  "position":{"type":"integer","minimum":1},
  "span":{"type":"object","additionalProperties":false,
   "required":["file","start","end","line","column","label"],
   "properties":{"file":{"type":"string"},"start":{"$ref":"#/$defs/offset"},"end":{"$ref":"#/$defs/offset"},
    "line":{"$ref":"#/$defs/position"},"column":{"$ref":"#/$defs/position"},"label":{"type":"string"}}},
  "edit":{"type":"object","additionalProperties":false,"required":["file","start","end","text"],
   "properties":{"file":{"type":"string"},"start":{"$ref":"#/$defs/offset"},"end":{"$ref":"#/$defs/offset"},"text":{"type":"string"}}},
  "fix":{"type":"object","additionalProperties":false,"required":["title","safe","edits"],
   "properties":{"title":{"type":"string"},"safe":{"type":"boolean"},"edits":{"type":"array","items":{"$ref":"#/$defs/edit"}}}}
 }
}
~~~

## Campaign semantics [v0-core]

Register named sites statically, including guard sites in checks. Accumulate visits, positive-weight trials, hits, violations and first witness IDs per site, stratum and candidate. Merge by sums and minimum world ID. Zero-weight trials cannot satisfy coverage. The `check` command runs the static checker on all roots, including tests, without sampling. `test` executes checks. Root IDs are `report:<module>.<name>`, `check:<module>.<name>` and `reject:<module>.<zero-based ordinal>`, used in reports, diagnostic context, site prefixes, replay and graph references. Names are unique per kind. `xray foo;` and `--root foo` look up an entry report, and `--root` also takes the full report ID. Root identity never enters a random address.

A file may contain `reject "E-…" { expr }`. Parse the whole file, then check each block in isolation as a model fragment before root closure. Require exactly that primary error, no independent errors and no execution. Selecting these blocks never masks errors elsewhere. Eligible targets are registered errors raised by HIR, types or MIR. E-SYNTAX, warnings and request, execution or inference failures are not, and naming one in a well-formed block is E-CHECK. Malformed source gives ordinary parser diagnostics.

| Form | Contract |
|---|---|
| check exact id { b } | Exhaustive finite or analytic reduction. Require b true on all supported branches. Unsupported exact queries fail explicitly. |
| check always id { b } | At least one eligible trial and no counterexample. A sampled pass is empirical. |
| check possible id { b } | At least one eligible true witness. Record its world. Missing witness fails the campaign as inconclusive unless exhaustive. |
| check estimate id { within(stat, target, tolerance) } | Aggregate once across worlds. Pass only when the whole 95% interval lies in the closed target band, fail when disjoint, otherwise inconclusive. |

`when(guard, assertion)` inside always counts only true guards as visits to the assertion. Empty eligible sets issue W-VACUOUS-CHECK and E-CHECK. Do not mistake a visited false predicate for an unvisited site. Require every stratum to pass. Inconclusive tests exit nonzero. A sampled zero is never a proof.

**Terminal assertions.** `assert_eq(actual, expected)` is valid only as the final assertion of `exact` or `always`, including the assertion position of a terminal `when` in `always`. The expected payload, and likewise the target and nonnegative tolerance of a terminal estimate `within`, is checked by a closed constant evaluator: literals, arithmetic and closed first-order data or law constructors. No general calls, variables, data or sampling, and no exemption for parts of an ineligible payload. Payload numbers need no source marking and enter no ledger, world or leverage. The actual side keeps all its provenance, reach and support obligations. Dimensions, refinements and numeric domains apply, with no implicit tolerance. Laws compare by canonical descriptor. Ordinary `==` has the usual provenance rules on both sides. A failure reports actual and expected, and the payload is hashed into check and replay identity. An explicitly marked `within` target or tolerance is checked as an ordinary expression. `assert_eq` is not available in `possible`, `reject`, guards, bindings or functions.

~~~omn-fragment
check always order { when(reached(result), valid_date(result)) }
check exact past { assert_eq(probability(finished_before_start()), 0) }
check estimate persistence {
    within(correlation(x, y), fact(0.25, "target"), fact(0.02, "tolerance"))
}
check estimate increasing {
    monotone_increasing(grid, |p| expected(output(p)))
}
~~~

These are fragments with typed model bindings in scope. Correlation is Pearson on matched worlds, undefined for a constant input. For independent unweighted worlds use a paired world bootstrap (2000 resamples, diagnostic RNG stage, percentile bounds). For monotone_increasing require at least two distinct increasing grid points and every adjacent paired difference nonnegative, with simultaneous Bonferroni-adjusted intervals. Exact ties pass. Dependence without a valid resampling unit gives W-INCONCLUSIVE.

## Replay [v0-core]

`omen test file.omn --replay TOKEN` selects the recorded campaign, including snapshot, bounds, candidate, observation mode and seed. Token = `om0_` plus unpadded base64url of canonical UTF-8 JSON (sorted keys, no whitespace). Required fields are engine, modelDigest, dataDigest, asOf, root, site, stratum, policy, seed (decimal strings or textual IDs), worlds (integer), world (integer or null for aggregate), mode, outcome, traceDigest and overrides (initially empty array). Use full campaign for aggregate failures. Verify summary identity and ordered address/law/result digest for replayed worlds. Refuse drift, never silently restart a fresh run. Tokens exclude raw data but can reveal model structure. Treat as sensitive. A counterexample and a successful possibility witness have distinct outcome tags.

## Identity-preserving shrinking [v1-solver]

For local failures or witnesses, freeze (root, site, outcome, stratum, policy). Record addressed uniform words and their law descriptors. Try deleting unvisited entries and whole optional steps, then reducing integers and words toward canonical small values. Overrides contain address digest, subcounter, descriptor digest and replacement word as strings. Replay strictly, rejecting missing or surplus required draws, changed laws, invalid widths, failed refinements or a different failure. Regenerate derived quantities. Accept strict decreases in (trace length, lexicographic words in address order). Stop on budget or fixed point. Report both tokens, attempts and budget exhaustion. No global minimality claim. Never shrink aggregate significance into a one-world assertion. Keep original and minimized traces separate from estimation samples.
