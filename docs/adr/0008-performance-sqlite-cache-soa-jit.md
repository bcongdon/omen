# ADR 0008 — Deterministic execution, SQLite reuse, batched worlds and native JIT

**Proposed · 2026-12-30 · Edition 0.** Based on M3 at `c6bb68f` and both post-M3 audits. Reconcile with M3.5 and establish its scalar oracle before implementation. The proposal itself changed no running engine. It refines [ADR 0007](0007-m3-runtime-contracts.md), [stochastic semantics](../spec/STOCHASTIC_SEMANTICS.md) and the [host ABI](../spec/HOST_ABI.md).

### Status of the parts

§1 landed before this. §2, §3 and §4 have landed as below. The JIT stays a choice and is never picked by itself.

**What §2 became.** `omen-vm::reuse` holds rows of repeatable calls in memory for every root and sweep of one invocation, on every host including WASM. `omen-cache` keeps verified modules, fits and rows between native runs. `crates/omen-cli/tests/cache.rs` is the canary: the fee edit finds both schedules, each upstream edit finds none of them. Where it differs from the text below:

* **Rows instead of an event stream.** A row holds the value, the hidden inputs read and the fits used. It does not hold what each site produced: a graph counts distinct draws, which takes about a hundred entries a row, and only the population behind a graph asks. That population makes its calls itself, once per world, and adds rows for the sweeps. It holds no draws. A call answered from a row *owes* its draws. Before any draw that could share an address with one, the machine makes good by running the owed calls in their order under their own cell, so a conflict is found where it always was. Two answered calls whose addresses could meet stand side by side only in worlds where both have really run together, which a stored bit per world records. Everything else runs live. This costs a rerun only in the rare worlds that need it, and the stored rows stay small.
* **The boundary is the call that works**: one that loops, updates or walks by itself. A thin wrapper runs, so that an edit to `phase` still finds `complete`.
* **A fit behind a call that another scenario cell remembered is not announced in this one**, as before. A row could not tell, so such a call runs.
* **Layout.** `recency(key, bytes, used)` is a table of its own, since touching a row of `entry` would rewrite its payload. Uses are written at most every 16 runs.
* **Hooks** enter a row's key by name and full value only. Standing, source and freshness are checked on every run and appear in reports, and no row depends on them.
* **Kind 4 is not stored.** At 256 ticks the innovations of 100,000 worlds take 200 MB, and reading them costs about what making them does. They stay in memory.
* **Not done:** refusing network filesystems, and Windows, where the store is refused because nothing checks who may read it.

Measured on an M1 with 8 cores, whole process, median of 3 at 10,000 worlds and one run at 100,000: `power_contract_composed` with the fee edited takes 0.20 s against 0.66 s without a store, and 0.68 s against 2.06 s. Since rows stopped holding what sites produced, that is 0.11 s against 0.50 s, and 0.33 s against 1.43 s, for its report without a graph. With its graph it is 0.27 s against 0.64 s, and 1.92 s against 2.02 s, because the main population then runs live. Filling the store adds about 0.1 s at 10,000. `prediction_market_kelly` and `endowment_trajectory` gain nothing: their time is below the calls that can be kept, or the kept lists outgrow the 64 MB that one invocation may hold.

**What §3 became.** `WorldExecutor` in `omen-vm::executor` says how many worlds run together. `Scalar` is the reference, `Soa64` the default on every host. `omen-vm::wide` holds values of 64 lanes and `omen-vm::machine::lanes` the interpreter over them. `crates/omen-testgen/tests/lanes.rs` compares whole responses of both, with and without reuse, for the decision games, the corpus, the examples, generated programs and hand-written ones at widths around 64. Where it differs from the text below:

* **No static stack types.** A wide value carries its own shape: one value for every lane, a column of numbers, dates or bits, or a product, list, sum or bound of wide values. Anything else is one value per lane. An operation on operands that are the same everywhere runs once.
* **Exact integers share the `f64` column.** Below 2^53 binary64 gives the exact sum, difference and product, and a result that reaches 2^53 sends the operation down the exact path. Fractions keep their rationals beside the column.
* **Effects, laws and rare operations run lane by lane through the scalar `step`**, with that lane's ledger swapped in. There is one definition of a draw, a call, a fit, a sensor and an observation. Reuse (§2) works per lane without a change.
* **A fault gives the whole group up**, and its worlds run again one by one. That finds the first fault in reference order and leaves nothing to order or buffer. An operation without a wide form (`Prior`, and shapes that no checked program has shown) does the same, and the rest of that population stays scalar. `OMEN_BACKEND_LOG=1` prints how many worlds ran each way. No program of the corpus or the examples falls back.
* **Exact roots, replays with a trace and `once` stay scalar.**
* **Addresses are hashed side by side**, 16 at a time, by a columnar BLAKE3 that is tested against the crate. A lane still builds its own address and takes a digest only for those very bytes.
* **SIMD comes from the compiler**, from loops over fixed columns. `ui/build.sh` turns on SIMD128 for the browser. A host without it builds the crate with no flag, and gives the same bytes.

Measured as above at 10,000 and 100,000 worlds without a store, scalar against 64 lanes, with the same reuse in memory: `endowment_trajectory` 3.4 s against 0.40 s, and 15.1 s against 2.2 s. `power_contract_composed` 0.69 s against 0.55 s, and 2.2 s against 1.7 s. `offshore_commissioning` 0.71 s against 0.58 s and `prediction_market_kelly` 0.49 s against 0.39 s at 100,000. Models that mostly draw and look up gain little, since those parts still take one lane at a time. With a warm store the edit of `grid_fee` takes 0.13 s and 0.41 s, against 0.52 s and 1.6 s without one.

**What §4 became.** It has two halves. `omen-vm::machine::lanes::regions` is portable: when groups of worlds keep coming to one instruction, it follows the pure code from there with symbols in place of numbers and leaves a `Plan`, a short straight program over 64 lanes. An executor may make a kernel of it. `Soa64` runs plans in plain loops, on every host including WASM. `omen-jit` lowers the same plans to Cranelift IR, two lanes at a time, behind the feature `jit` of `omen-cli`. Where it differs from the text below:

* **A region is found by running, not by types.** The shapes that a group holds decide what is compiled, and the region tests its inputs for them each time. Calls are inlined, records vanish, and where lanes part both sides run under masks. It ends at the first draw, loop, date or list, so those stay in the interpreter and no code calls the generator, `ar1` or a collection. The only calls from compiled code are the shared `exp`, `ln`, normal and rounding functions, one lane at a time.
* **A failed check leaves nothing behind.** A number that is not finite, or an exact one that reaches 2^53, in a lane that got there makes the region give up before it writes. The interpreter then runs the same code and finds the fault or takes the exact path.
* **No code cache between runs.** Plans take 0.2 to 0.9 ms each to compile. Code belongs to one invocation, its pages are never writable and executable together, and it is freed with the executor. A plan that does not compile, or a host without a code generator, takes the loops.
* **Cranelift asks for Rust 1.98.** Building `omen-cli` or `omen-wasm` without the feature still takes 1.88. `cargo test --workspace` builds `omen-jit` too, and so takes 1.98.

`crates/omen-jit/tests/plans.rs` compares 1,500 random plans compiled, in loops and lane by lane, with zeros of both signs, subnormals, infinities, NaN and 2^53. `omen-testgen` compares whole responses for four ways to run lanes: no plans, loops as in a host, loops at the first chance, and the JIT at the first chance. Damaged modules that still verify run all of them.

**The JIT does not meet its bar for automatic use on the corpus**, which is 10% over the fastest other path. Plans took most of what there was to gain, and what is left in those models is draws, lookups, bookkeeping and summaries. Whole process, median, milliseconds:

| MODEL | N | scalar | 64 lanes with plans | JIT |
|---|---:|---:|---:|---:|
| offshore_commissioning | 10,000 | 89 | 72 | 71 |
| offshore_commissioning | 100,000 | 827 | 582 | 569 |
| power_contract_composed | 10,000 | 718 | 523 | 523 |
| power_contract_composed | 100,000 | 2,335 | 1,713 | 1,647 |
| prediction_market_kelly | 10,000 | 96 | 73 | 71 |
| prediction_market_kelly | 100,000 | 522 | 396 | 396 |
| endowment_trajectory | 10,000 | 3,385 | 290 | 277 |
| endowment_trajectory | 100,000 | 15,176 | 1,893 | 1,891 |
| 2,000 steps of plain arithmetic | 10,000 | 2,909 | 139 | 87 |
| 2,000 steps of plain arithmetic | 100,000 | | 957 | 776 |

In WASM with SIMD128, one thread in Node, 5,000 worlds with all sweeps: `endowment_trajectory` takes 1.17 s against 25.4 s before §2, and `power_contract_composed` 2.3 s against 5.0 s. A draft of the first with 250 worlds takes 31 ms against 280 ms.

## Decision

Optimize the existing ordered world scheduler first. Give the scalar VM, a 64-world interpreter and an optional native Cranelift backend one execution contract. Put persistent reuse at the native host boundary. Keep fitting, decisions, reductions, diagnostics and report assembly in the same portable implementation.

**Make one deliberate draw change before v0.1.** Assign each AR(1) innovation sequence its own BLAKE3 XOF. Keep all other draw bytes. Every optimization must reproduce the reference **within its bundle**, including failed executions. Existing seeds will produce different AR(1) paths after migration. The old binary remains necessary for old replays.

The practical test is a change to `grid_fee` in [power_contract_composed](../../tests/corpus/power_contract_composed.omn). Both calls to [`build.complete`](../../tests/corpus/offshore_commissioning.omn) should hit, one at `auction` and one at `exit_day`. Re-run the policy, settlement, ranking, sensitivity and graph against those worlds. Changing the outage log invalidates both results and the fit. Changing persistence invalidates both results while preserving the innovations. A branch that no longer calls `complete` must leave no evidence it ever ran.

### Contract and prerequisites

* Reference means freshly checked and verified MIR, no persistent or cross-sweep reuse, scalar execution, one worker, fixed inputs. Preserve semantic per-world memoization. Compare the entire response byte string, including exit, diagnostics and related spans, report, graph and replay, plus per-world values and ordered effect traces before reduction. No epsilon, JSON normalization or removal of metadata.
* Freeze M3.5 behavior first. Require verified index, layout and rational invariants, structural keys, a cell-aware draw ledger, stratum-local evidence and fit notes, correct grid scales, and exact leaf limits. If a differential test exposes a scalar bug, fix and version it separately. Keep all exact enumeration, overrides, tracing and replay on the scalar path with persistent runtime caches disabled initially.
* A cache, worker or backend may change time and memory use only. No change to the number of worlds, sweep points, bootstrap draws, particle count, folds, precision, iteration limits or failure priority. Keep private counters and timings outside `omen/0`. Cache failures are misses. A model fault remains a model fault.

## 1. Scalar work and draw contract

### Schedule independent jobs

[`engine.rs`](../../crates/omen-infer/src/engine.rs) already parallelizes worlds. Its fixed grain of 128 caps 200 replicates at two workers. Pass a job kind to `parallel`. For positive count use `min(available_parallelism, ceil(count / grain))`, grains 128 worlds, 4 bootstrap replicates and 1 sweep point. Zero jobs return immediately. Keep WASM and nested work serial. Use one bounded native pool or the existing scoped threads with the busy guard. Never multiply pools by cells, candidates or roots.

1. Precompute the ordered candidate plans. Keep world ranges contiguous. For uneven jobs allocate indexed result slots, take work dynamically, consume in index order. Preserve scalar first error and notes even if a later index completes first. Concatenate columns by world before floating reductions.
2. In [`analysis.rs`](../../crates/omen-infer/src/analysis.rs), run the unscaled `min(N, 1000)` comparison once. Preserve the reference rule for disagreement with the full ranking. Form the same eligible constants in source order, with the same 32-source cap. Schedule the ready `(source, factor)` pairs on the two paths `[4/5, 1/2]` and `[5/4, 2]`. Advance each path only when the previous result permits it. Keep probability bounds, integer rounding, duplicate endpoints, label changes, stop conditions and four dependent bisections. Collect statuses and flips in scalar order. Never publish warnings from unused trials.
3. Split `Shared` into immutable reusable inputs and banks, plus run-local rows, comparison laws, evidence, notes, watched values and bootstrap counts. Intern the structural validated log and prior once. Compute a fit once per key, publish its immutable law and inference facts together, and register use in each consuming run. A job with new scales gets fresh latent descriptors and call state. Pass scales to grid setup and EDT follow-up too.
4. Extend [`Facts`](../../crates/omen-vm/src/facts.rs) with transitive marked source IDs and effect eligibility. Include nested calls, predicates, folds, sensor kernels, hidden laws and captures. `repeatable()` currently means heavy, unguided, non-special and axis-free. It can still draw and fit. Require the cache proof in §2 even for in-memory cross-sweep reuse. Project scales to read sources, compare actual arguments, and share immutable complete chunks of the common world prefix. Reuse raw addressed words across changed laws only through the usual descriptor checks in a fresh family. Never reuse a transformed sample under a new law.

### Reduce work per job

* Reuse chunk-local plan, tried-action and fold scratch. Write candidate columns directly in world order. Intern distinct views only for EDT where consumed, retaining CDT's local view and action deduplication, skipped rows and FDT shadow replays. Skip bootstrap generation when there are no usable bins, preserving unresolved rows. Reuse counts across factors at one replicate index. Cache raw rows only when independent of replicate counts. Nested reducers whose inputs depend on resampling must run again.
* Replace hot stack `split_off` plus conversion with scoped slices or fixed-arity pops. Reuse key buffers and immutable law objects. In `pick_weight`, validate every element and determine its domain before a second streaming pass. Preserve rational cumulative sums, strict CDF comparison, zero-weight handling and last-positive fallback.
* Store optional binary64 projections next to constants. Load them only at operations where [`num.rs`](../../crates/omen-vm/src/num.rs) already converts. Sampled `Open` and `Real` arithmetic qualify. `Int`, keys, dates, descriptors, marks, comparisons requiring exact operands and `Rat` with two rational operands retain their original values. No eager evaluation that could fault on an untaken path.
* Trial workspace `[profile.release]` with `lto = "thin"` and `codegen-units = 1`. Record clean build time, binary and WASM bytes, execution time and parity with the old profile. Retain only after measured benefit and optimized native/WASM checks. No global host-specific CPU or fast-math flags.

### Freeze AR(1) XOF version 1

[`Machine::walk`](../../crates/omen-vm/src/machine.rs) hashes the full address with `(key, start, tick)` and subcounter zero on every missing day. Use the following exact input instead. Concatenation has no implicit framing or terminator. `S`, `I`, `D`, `K` and `Tuple` use [rule 3](../spec/STOCHASTIC_SEMANTICS.md#worlds-keys-and-reproducibility-v0-core) tags, lengths and little-endian payloads. `namespace` is the existing canonical code namespace. `K` uses the site's declared key type.

~~~text
P = ASCII("omen/ar1-xof/1") || LE64(seed) || S("sample") || I(world)
    || S("omen/ar1:" + namespace) || Tuple(K(key), D(start))
B = BLAKE3(P).finalize_xof()                  # no subcounter suffix
word[i] = u64_le(B[8*i .. 8*i+8])
U[i] = (f64(word[i] >> 12) + 0.5) * 2^-52
Z[i] = omen_vm::math::normal_quantile(U[i])
X[0] = Z[0]
X[i] = (rho * X[i-1]) + (sqrt(1 - rho*rho) * Z[i])    # i > 0
~~~

Fill aligned 64-byte blocks, eight words each. Seek with `set_position(64 * (i / 8))` and read slot `i % 8`, or set the byte offset to `8*i`. Use checked offsets. Seek locates an innovation. A state query still advances the recurrence in day order from its nearest valid predecessor. Check mode, persistence, date and the current `0 <= i < 2^20` bound before using a bank. Couple innovations across persistence changes. Key recurrence state by the complete stream identity and typed persistence. No scenario, theory, policy, model digest, evaluation order or horizon enters P. Give any future process a separately specified domain.

Retain the scalar trace's logical prefix-extension event even if a bank is hot. For its address use `BLAKE3(ASCII("omen/ar1-trace/1") || P || LE64(wanted))` (32 bytes), followed by the existing law and final-value trace encoding. Track logical high-water marks per scalar path independently of physical prefetch. Record the requested index only on extension. Keep ordinary `omen/rng/0` subcounters, rejection, fit, resampling and diagnostic streams unchanged.

| Surface | Migration from M3 |
|---|---|
| Host JSON and token framing | Keep `abi="omen/0"`, schema and `om0_`. No new request option or response field. |
| Algorithm identity | Replace implicit bundle 0 with `rng_bundle_id="omen/rng/1"`, meaning ordinary v0 plus AR(1) XOF v1. Set `omen_mir::ENGINE` to `concat!("omen ", env!("CARGO_PKG_VERSION"), "+rng1")`, initially `omen 0.1.0+rng1`. Use everywhere including static graphs and tokens. |
| MIR and store | Bump `omen_mir::FORMAT` **2 → 3** because the meaning of `Op::Ar1` changes. If M3.5 consumes 3, reserve the next unused format and update this table before landing. Recompile old modules. Never alias cache namespaces. |
| Replay | Check engine before model and data digests. Old canonical tokens fail with `E-REPLAY`, field `engine`, exit 2. No silent reseeding or token rewriting. Recompute model digests for every module because the format participates in `Module::digest`. |

**Proposed canary.** Seed 7, world 3, code namespace `a.omn::at`, string key `w`, start day 21915. The prefix is 85 bytes. Hex shows numerical u64 words and binary64 bits. These design vectors came from an independent in-memory calculation checked against the existing ordinary and diagnostic goldens. Verify again with the pinned Rust implementation before accepting them.

| i | word | U bits |
|---:|---|---|
| 0 | `8d059105a608503e` | `3fe1a0b220b4c10b` |
| 1 | `43dbad5eb6e3ee4f` | `3fd0f6eb57adb8fa` |
| 7 | `e33b556b6f6158c9` | `3fec676aad6dec2b` |
| 8 | `3b2ec856e4f05d14` | `3fcd97642b72782c` |
| 63 | `ddb5fa6d1776567f` | `3febb6bf4da2eecb` |
| 64 | `02063a020f5c0d26` | `3f8031d0107ae040` |
| 1048575 | `5781bbbc8897089d` | `3fd5e06eef2225c2` |

Land the spec, version checks and vectors in one isolated change. Preserve a v0 path and token fixture. Pin hand-encoded prefix bytes, sequential vs sought words, Z and X bits at ρ = 0, 0.65 and −0.5, repeated and reverse queries, maximum and first illegal tick, tuple and enum keys and replay traces. Review generated report changes individually. Non-process numeric outputs must remain identical. Keep [ordinary and diagnostic goldens](../../crates/omen-vm/src/rng.rs) unchanged. Compare each subsequent speedup to the new scalar reference. If the XOF trial fails parity or provides no useful process speedup, retain v0 and settle the decision before release. Never select the stream by hardware.

## 2. Native, content-addressed partial results

### Host boundary and trust

Follow the [Blood precedent](../spec/HOST_ABI.md#design-references-v0-core) of naming immutable work by its inputs. Add native-only `omen-cache` as a dependency of the CLI behind a Cargo feature. To respect the host ABI's no-implicit-writes rule, make disk use explicit. `--cache` selects `~/.cache/omen/store.sqlite`, `--cache-dir DIR` selects `DIR/store.sqlite` and enables caching, and `--no-cache` bypasses opening, reading, creating and updating the store. Reject conflicting selectors. Default to off without opt-in. A persistent native editor can opt in once. These are native driver options only. Update CLI guidance at implementation. WASM uses an empty store stub, no SQLite dependency, filesystem, host imports or new JSON keys.

The driver resolves and checks source paths, loads candidate entries by key, and passes **immutable bytes or decoded input tables** into portable phases. Split preparation at compilation, validated binding, fit planning and world planning. Enumerate statically identifiable calls and arguments there. A dynamic lookup absent from the prepared index is an in-memory miss. Collect bounded successful outputs for publication after evaluation. No callback from inside a world can read a file, query a clock, run SQL, fetch a URI or observe a hit. Do not expose timing or cache state to model code.

Treat the store like private snapshot data. Use an owner-only local directory and files including WAL and SHM (0700/0600 or equivalent), check ownership and reject insecure, symlinked or nonlocal destinations. No URI filenames, extensions, application-defined SQL from inputs, remote sync or shared caches. Use bound parameters. No raw logs or source text retained by default beyond necessary compiled constants, fixtures and derived data. Those can be sensitive. This is plaintext. A local actor able to rewrite the trusted user's database and recompute checksums can forge results. Hashes detect accidental corruption, they do not authenticate a hostile writer. Bypass storage when trust cannot be established. Rechecking MIR alone cannot prove it came from the requested source.

### The key is a dependency manifest

Use full 256-bit BLAKE3 IDs and a versioned private binary codec. Use the same encoder for in-memory identity. Define `H(tag, x) = BLAKE3(ASCII("omen/cache/1") || enc(tag) || enc(x))`. Store and compare the manifest bytes too.

~~~text
K = H("entry", (
    kind, codec_version, abi_version, engine_ver, rng_bundle_id,
    subgraph_mir_digest, transitive_data_digests, as_of, seed,
    world_count, scenario_assignment, mode, extra
))
engine_ver = (ENGINE, edition, FORMAT, build_digest, math_rev, sampler_rev,
              fit_rev, verifier_rev, effect_rev, limits_rev)
mode = (numeric_mode, purpose, required_observers, effect_codec)
extra = (typed_arguments, captures, projected_scales, dependencies, extent, kind_fields)
~~~

* Codec 1 uses a fixed schema per kind, fields in the listed order, u8 option tags (0 absent, 1 present), Boolean 0/1, u32 LE discriminants and counts, length-prefixed raw UTF-8 and bytes, fixed 32-byte digests, u64 LE seed/counts/offsets, signed i64 LE days and integer values, reduced signed i128 LE numerator and positive i128 LE denominator, finite f64 `to_bits` LE including signed zero. Assign explicit variant numbers in a shared codec table with golden bytes before writing any data. Include qualified nominal type and variant identity, dimensions, domains, timing, shape, ordered fields, `By` horizon and payload presence, entire series histories including tombstones, and full particle identity. Preserve semantically ordered lists, sort true maps and sets by encoded key, reject duplicates. No `Debug`, display text, local indices, pointer values, short digests or Rust memory layouts.
* `build_digest` commits to the semantic crates' source, lockfile, compiler/toolchain and semantics-affecting build settings, including uncommitted changes. Generate it at build time with tracked inputs. If unavailable or ambiguous, disable disk reuse. Use explicit revision bumps for changed algorithms and codecs. Exclude worker count and choice of parity-certified backend from semantic identity.
* `subgraph_mir_digest = H("slice", canonical_closure)`. Traverse verified code in instruction order including both branch arms, nested blocks, fold captures, predicates, law constructors, latent definitions, kernels, updates, keys and releases. Include code name and namespace, typed input/output and slot layouts, jumps, ordered constants and operations, site and ledger identities, reachable declarations, effects, units and grades. Obtain missing types and control dependencies from checked typed metadata. Replace table offsets by stable qualified identities and content digests, retain lexical slot and branch structure. Encode declaration order where observable. Rebuild the site map in the current compilation. Missing, ambiguous or unsupported dependencies disable reuse. Byte offsets and unrelated roots stay out of this digest.
* Bind and validate **all requested hooks** and guards on every invocation first, including unused-provider rejection, freshness and refinement checks. For each transitive hook use `(qualified_hook, H("binding", (provider_kind, schema, standing, URI, synced_at, max_age_days, n, canonical_full_value)))` in sorted order. Include dated versions, fixture choices and cut inputs. Carry full model and snapshot digests into current reports and replay regardless of partial hits.
* Use full ordered qualified axis assignments including unbound markers, focus and effective prior bindings where relevant. Include actual evaluated typed arguments and ordered captures. Encode scale factors exactly by stable source identity after restricting to proven dependencies. Include parent bank keys **and** payload digests. Exclude an input only with a dependency proof. Absent fields below mean typed `None`, never a wildcard or a sentinel value such as seed zero.

| Kind | Exact boundary and key specialization | Validated payload |
|---|---|---|
| 1. Verified module | Before MIR exists use `H("compile", (entry, sorted(relative path, exact source bytes), frontend_flags))` in the slice slot. Include every supplied file. Runtime fields absent, compile mode. A downstream edit misses here. | `Module::encode`, module digest and checked location mapping. Bound decode, reject trailing bytes and run `verify::module` again. Keep fresh typed checking, warnings, source map and graph verification against the module. Validate all mappings. Initially save lowering only. `Compiled` also needs `Typed` for guards, root selection, traces and constants. A bare postcard cannot replace it. |
| 2. Fit | Digest the update block and its producers. Add stable fit site/namespace, canonical evaluated prior and input-law identities, likelihood family, variance, ordered typed log digest including dates and selection, seed, date, cell, mode, relevant scales and full algorithm configuration (8192 particles, ESS threshold, resampling, moves). Forward world count absent for a fixed exogenous fit. Reject world-dependent or intervention-dependent inputs. | Exact posterior or ordered value and weight bits with verified full digest, plus method, particles, ESS history/minimum, survival, evidence or normalizer, resampling facts and surprise inputs needed by the current inference path. Preserve original order and rounding. Never renormalize on load. |
| 3. World vector | One verified free-value call with fixed arguments, e.g. `complete(auction)` or `complete(exit_day)`. Separate keys even if outcomes happen to agree. Include seed, date, mode, scenario, observers, scales, argument values, absolute first world and chunk count. For a certified axis-independent call the assignment can project to empty. Always bind effects to the current cell. | Typed packed columns plus the ordered effects below. For `By<Date, Date>` store horizon (broadcast if constant), reached bitmap and LE i64 payload per world, zero for absent values. At 10k worlds the values alone need 81,258 bytes with one horizon. Never interpret zero as Pending. |
| 4. Innovation prefix | Use `H("innovation", (process_kind, namespace, typed_key, start, XOF_rev, quantile_rev))` in the slice slot. Add seed, sampled mode, absolute world interval and tick interval. No hooks, date beyond evaluated start, scenario, scales, persistence or query horizon influence Z once P is fixed. | Finite Z bits in world then tick order, 64-tick tiles. Retain a valid length per world. A short prefix satisfies only reads inside it. For an extension seek to the first missing word and compute the suffix. X state stays in memory with persistence and exact prefix identity. |

Use aligned chunks of up to 1024 worlds. A manifest for a requested vector commits to total N, range and ordered child keys. Each independently addressed child uses its **own** count and absolute range, allowing N to grow and a 1k sweep to consume the first 1k rows of a larger certified chunk. Only limit-independent world functions qualify. For reuse across a main run and sweeps, encode purpose as the same raw-world purpose only when the slice has no consumer-specific effects. A richer observer record may serve a subset only through a separately verified projection. Check coverage, key, row count, type, offsets and presence bits at each read. Store only rows actually reached successfully. Leave gaps as misses. A page may include immutable dictionaries for repeated laws and sites. Measure bytes and decode cost including effects. Keep cheap innovations in RAM if reading the bank costs more than generation. At 100k worlds even 256 ticks cost 204.8 MB before metadata.

### Which calls can cross a cache boundary?

Start with `Facts::repeatable()` plus a positive whitelist and a checked proof that inputs and outputs are unrestricted, all reads are represented, and any observed effects can be replayed. Admit deterministic code, immutable data, bounded free-value folds, keyed sample/believe/latent, sensor base noise, AR(1) and keyed fits. Permit cheap pure subcalls later if profitable. Reject arbitrary opaque values, affine or linear state anywhere inside, observations, policies and shadows, scenario handlers, aggregate queries, comparisons, oracles, assertions, exact tapes, trace capture and unsupported operations. Never cache an entire response or a post-intervention outcome. Re-evaluate caller arguments, reach and control flow each time. Do not eagerly execute an inactive branch to fill a page.

### A hit must reproduce the scalar state transition

A value-only hit for a stochastic call is unsound. Suppose a cached call sampled key `k` from Bernoulli(0.2) at site A. An edited caller samples the same address from Bernoulli(0.8) at B. Both A→B and B→A must raise `E-KEY` at the second site with the first site's **current** location, even if both draws would return false. Two cached calls can conflict too.

1. In the reference VM factor every draw into an ordered **request** and a single ledger operation shared with all backends. Record requests even on memo hits. Record full address inputs or lossless dictionary references, stage, key, stable site, canonical evaluated law including immutable input and sampler identity, optional release (timing and day), result bits and belief group. For a sensor record the Uniform01 base and release. The hidden-dependent kernel is recomputed on ordinary execution and covered by the slice inputs on reuse. Different kernels may legally read the same noise.
2. Produce a context-independent record. A nested memo hit must expand its complete logical requests or reference an equivalent verified record. A cold fill that only saw new draws would omit requests satisfied by the caller. Initially capture only isolated successful executions starting with empty memo, path, fit-use and call caches, or bypass publication. Preserve call nesting, including the scalar grouping of tally merges. Require the normal call boundary and matching observer configuration. If a pre-existing nested shortcut could change grouping or bookkeeping and equivalence is unproved, miss.
3. Validate the complete chunk, effects, stable-to-current site mapping and shape before touching state. At the actual call replay requests in original order against a scratch overlay of the **live** ledger and local event sinks. For each use form `(family, absolute_world, full_cell, full_address)`. Family follows scalar world entry and reset. Candidates of a comparison share it. Sweeps and independent populations start fresh. A cell is an exact vector, never a base-31 number. The RNG address itself omits cell and policy. Keep all cells alive across A/B/A revisits.
4. For an absent entry install the stored descriptor, release, result and current first site. Trigger first-use belief and trace rules only as scalar execution would. For a present entry use the scalar law and release comparator. On a match retain the existing first site and check identical result bits. An inconsistent cached result invalidates the row. On a conflict use the exact scalar error path with its context and related span. The conservative implementation discards the overlay and executes the call uncached against the untouched live ledger to produce that fault. Never overwrite, skip, reorder, or merge by equal result. Preserve the earliest possible fault including earlier budget checks.
5. Replay interleaved fit-use, watch and logical budget events at their original positions. Commit all effects and the return value atomically after validation. Preserve the scalar call-cache insertion, retention and nested truncation rules. A subsequent in-world call hit follows those rules. Derived path buffers may be rebuilt lazily only when their logical state is unobservable. If budget accounting depends on them, replay the exact extension or bypass. Store no failures. An incomplete, oversized or unverifiable record falls back before mutation.

A fast path may omit draw requests only with a fresh whole-root proof that the address family is private to this call, including through other cached slices, candidates, helpers and re-entry with different arguments. Also prove no observable first-use, belief, watch, budget or trace effects are lost. Otherwise retain the requests. The two `complete` horizons share addresses. Treat them as overlapping. For throughput, intern repeated request sequences and replay a shared prefix once only when the live ledger proves it already validated that identical prefix in this cell and family. Repeat per-call watch effects. For the single-horizon Boolean edit benchmark below, prove all non-exported draws private and replay an ordered projection of fit and belief events for the observers actually present. Bind the projection schema and proof dependencies into the key. Measure the full record path as a control. A new use outside the slice invalidates a privacy proof even when the slice digest is unchanged.

### Metadata is part of equality

| Observable | How it survives a hit |
|---|---|
| `W-DECLASSIFY`, oracle and other static diagnostics | Run the current checker. Use the current source map, sensor rationale, release and original epoch. Do not import old diagnostic strings or spans. |
| `W-STALE-FACT`, provenance | Rebind against as-of and selected providers, rebuild the source ledger and reachable source lists from current typed traces. Keep new labels, standings, freshness and digests even if samples agree. |
| `W-LOW-ESS`, `W-SURPRISE`, inference | Register fit facts on **use** in the current root and stratum even if another job supplied the bank. Follow scalar ordering and deduplication by full identity. Suppress replicate notes as usual. Compute observation ESS, density vs Boolean evidence, survival and support from the current weights. |
| `W-NONTERMINATION` | Run the original weighted outcome reducer with the current horizon, Pending mass, conditional denominator, quantile order and population size. A Pending internal call alone need not generate a report warning. |
| X-ray, variance, EVPI | Rebuild the current static graph. Make the calls again and note distinct draws by site or latent in the order they are first read, preserving absence and first-use belief grouping. Sum them (count, optional sum and sum of squares) at settlement. Apply final run weight at settlement. Detect mixed candidate/cell results, keep unavailable summaries null, recompute edge intersections, the 200-world gate, weights and flips. Never sum already rounded chunks or reuse final graph statistics. |

**Why reuse is sound.** Assuming trusted producers, collision-resistant full hashes, complete dependency closure and validation, equal keys imply the same typed inputs and reachable instruction sequence for an eligible call. Induct over its instructions. Pure steps preserve bits. Each keyed request either produces the same draw, confirms one already present, or reaches the same first conflict. Ordered observer events preserve the rest of the visible state. At return the caller sees the scalar state and value, so the argument composes across hits and misses. If any premise cannot be established, execute the original code. Digest matching alone cannot prove the completeness of the dependency analysis.

### SQLite layout and lifecycle

Use one row per small object, manifest or independent chunk. Store codec 1 uncompressed initially. Keep validation and memory limits independent of SQLite's own page cache.

~~~sql
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA trusted_schema = OFF;
PRAGMA foreign_keys = ON;
PRAGMA application_id = 0x4f4d454e;
PRAGMA user_version = 1;

CREATE TABLE generation (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    seq INTEGER NOT NULL CHECK (seq >= 0)
);
INSERT INTO generation VALUES (1, 0);
CREATE TABLE entry (
    key BLOB PRIMARY KEY CHECK (length(key) = 32),
    kind INTEGER NOT NULL CHECK (kind BETWEEN 1 AND 4),
    manifest BLOB NOT NULL,
    payload BLOB NOT NULL,
    checksum BLOB NOT NULL CHECK (length(checksum) = 32),
    bytes INTEGER NOT NULL CHECK (bytes = length(manifest) + length(payload)),
    used INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX eviction ON entry(used, key);
~~~

* Inspect application ID, schema and version **before** changing any existing database. Initialize only a new empty store. Use short read snapshots and a bounded single writer per driver. Batch publications and touches under `BEGIN IMMEDIATE`, increment the generation once, insert immutable chunks then manifests, update access generations and commit. An existing key with different bytes is an integrity failure. Do not replace a winner. A missing referenced chunk is a miss. On contention skip writes, never wait in the VM.
* Set `checksum = H("payload", (key, kind, manifest, payload))`. Check lengths before allocation, cap each row at 16 MiB, reject noncanonical encodings, oversized nesting, invalid rationals, inconsistent counts, trailing data, nonfinite numbers and bad graph references. Validate all child digests. Ignore a damaged row and quarantine it from future lookups. Disable the connection on database corruption. Isolate a mismatched or damaged store in place, select a fresh versioned sibling under the same private directory under an exclusive host lock, or bypass if unsafe. Never unlink a live WAL, rewrite an unknown database, or migrate executable state.
* Default to 512 MiB of accounted entry bytes. Evict by `(used, key)` to 90% when over cap. Bound WAL growth with checkpoints between requests and a journal size limit. Account separately for pages, free space, SHM and WAL. Stop inserting under disk pressure or blocked checkpoints. Use incremental vacuum on new stores during maintenance. Keep hit tracking coarse to avoid a transaction per read. Exact LRU timing has no semantic role.
* Limit prepared cache memory separately (start at 64 MiB per invocation, charge decoded dictionaries too). Prefer hot vector chunks and expensive fits. Truncate admission, never a model computation. Respect stricter host memory limits. No per-world SQL, unbounded decompression or persisted code pointers.

## 3. Portable execution contract and 64-world lanes

Introduce a proof-carrying `VerifiedModule` in `omen-mir` constructed only by checking or bounded decode plus verification. Build `Program` from it. Keep this dispatch interface and the reference implementation in `omen-vm`. The driver injects an executor into `omen-infer`. Neither portable crate depends on the CLI, SQLite or Cranelift.

~~~rust
pub trait WorldExecutor: Send + Sync {
    fn execute(
        &self,
        program: &VerifiedProgram,
        call: &Invocation<'_>,
        lanes: &mut WorldBatch<'_>,
        results: &mut LaneResults,
    ) -> Result<(), BackendUnavailable>;
}
~~~

This is a proposed interface. `VerifiedProgram` wraps the immutable verified module, facts, type plan and resolved tables. `Invocation` supplies a code entry, captures, typed arguments, active mask, current roles, scenario, focus, scales and observer requirements. `WorldBatch` borrows frozen inputs, the existing deterministic VM engine services, prepared cache tables and one mutable state per absolute world. State owns memo, path, call frames, tape, weights, evidence, beliefs, watch, verdict, decision and linear ledger. `LaneResults` has one typed success or original `Fault` per active lane. Inactive slots remain untouched. Backend unavailability is allowed only before mutation. After execution starts, use explicit helper continuations or return the original fault.

Refactor the current `population` closure over `&mut Machine` in stages. First wrap it in a one-lane scalar adapter. Then have inference drive a batch through enter, cell selection, candidate reset, invoke, collect and settle. Preserve one ledger per world across candidate resets. Keep per-lane CDT skips and repeated-action copies, EDT natural runs and FDT replacement. Keep ordered tables, weighting, bootstrap and exact tapes in inference. Nested queries requiring shared mutable effects remain scalar until proven safe. Backend selection happens outside the evaluated program.

### Batched interpreter

1. Derive entry and exit stack types and ownership for each basic block from verified code and checked types. `Use` alone does not prove a payload layout. Reject a region unless every predecessor agrees. Start with whole eligible sampled calls. Use a reusable bounded arena with liveness-based reuse. A real slot is `[f64; 64]`, dates and checked integers have separate columns, Boolean and validity flags are `u64` masks. Split products into fields, sums into tag and payload columns. Keep variable-size values as lane-local handles. Never copy a linear token.
2. Lane j means absolute world `base+j`. Initialize `live = u64::MAX` for 64 lanes, otherwise `(1u64 << len) - 1`. At `JumpUnless`, send `live & cond` to fallthrough and `live & !cond` to target. Forward-only jumps allow block processing in topological PC order. Join disjoint masks and select only initialized stack and local slots. Lower short circuits identically. For `match`, test the outer tag before a nested payload, then visit arms in source order. Call frames inherit masks. A fold iterates items in the original order with a separate active mask per iteration and preserved accumulators for finished lanes.
3. `By<H,T>` retains H, a reached mask (tag 0) and T only where reached. Pending has tag 1 and no payload. Preserve the scalar `by` cutoff and bound even where surface equality ignores it. Delegate complex structural equality and date arithmetic to existing helpers. Keep the report denominator and conditional quantiles in the reducer.
4. Use NEON or WASM SIMD128 for two binary64 elements at a time, 32 pairs per full column. Ship a scalar WASM build for hosts without SIMD128. Handle sparse pairs scalarly or use sanitized operands and masked writes for total instructions. Never evaluate a faulting operation, read absent memory or issue a request for inactive lanes. Test divisors, finiteness and overflow in original instruction order. Implement max by `a >= b ? a : b` preserving signed zero. No reassociation, reciprocal estimates, flush-to-zero, contraction, relaxed SIMD, horizontal summation or platform transcendental substitutions.
5. Invoke the same address builder, ledger, sampler, fit, sensor and process helpers for active lanes only. Rejection counters belong to one address. A later optimization may batch independent hash inputs provided all words match. Advance AR(1) across worlds, never parallelize dependent days. Keep rational and mixed-domain operations in `num.rs` with the original operand tags and budget failures. Initially divert unsupported calls, exact worlds, affine operations and inventory to scalar before entry. A helper inside an admitted region operates on the same live lane and resumes at the next PC. No rerun after a partial effect.
6. On a lane fault freeze that lane, continue earlier logical work and buffer later events privately. Commit in reference order (root, population invocation, world, cell, candidate, dynamic step). Select the first scalar error, including nested calls and source context. If an effect cannot be isolated, use the scalar path. Never reduce by completion time or lowest failing PC across worlds.

**Equivalence argument.** Project a batch onto one active lane. At entry it has the scalar frame. By induction on PC, call depth and fold iteration, the lane follows exactly one legal successor, receives identical typed operands and executes each reached helper once. Joining disjoint masks preserves that lane's last write. Faults and effects are ordered within the lane. The ordered collector reconstructs scalar inter-world order. Require tests at each projection boundary, including tail widths and signed zero.

## 4. Optional native Cranelift executor

Add `omen-jit` behind native driver feature `jit`. It depends on verified MIR and the VM runtime interface. No link into WASM. Compile a typed region only after validation, using a versioned helper ABI with an opaque context handle, typed column descriptors, active lanes, bounded indices, output and status. No Rust enum layout or borrowed pointer embedded in code. Start with a scalar loop over worlds to isolate dispatch savings.

| Lower directly to Cranelift IR when proven safe | Call shared deterministic Rust or fall back before entry |
|---|---|
| Numeric `Const`, `Now`, `Pi`, `Euler`, unrestricted `Copy/Store/Drop`, `Not`, proven tag `Test`, fixed fields and `Reached` | Variable layouts, allocations, `Move/Peek/Unpack` with ownership, linear products and inventory operations, `Narrow`, dates, checked integers, rational and mixed operations |
| `Jump`, `JumpUnless`, admitted direct calls and bounded fold loops with checked indexing | Dynamic calls and captures, unproved loops, `Mark` scaling, `Law`, `Event`, `Data`, `Update`, `Sample`, `Believe`, `Latent`, `Measure`, `Ar1`, BLAKE3, portable ln/exp/quantiles |
| Proven binary64 `Negate`, arithmetic and comparisons, ordered select for max, explicit zero and finite checks | Fault construction with original site and related site, watch and trace hooks, scenario and policy services, observations, handlers, comparisons, ranking and assertions |

Use only strict IEEE operations and audited target configurations. Verify generated IR, inspect optimized code for contraction and fail closed on unsupported FP environments. Bound compilation time, code size, stack, offsets and indirect calls. Only allow known runtime symbols. Publish immutable code with write-then-execute protection, never writable executable pages. Keep owning modules alive through all in-flight calls. Translate helper errors to status without unwinding through generated frames. On setup failure use the certified interpreter. Disable on unsupported hosts.

Default off until conformance and break-even measurements pass. `--jit` requests compilation of eligible calls, `--no-jit` disables it. Auto mode considers at least 5,000 **uncached** worlds and a positive measured margin. Let C be compile plus link time, I the fastest certified interpreter time per eligible invocation, J the JIT time including helpers and dispatch. Require `I > J` and `expected_uncached_invocations * (I - J) >= 1.25 * C`. For example, a 4 ms compile and 1 µs saved per invocation require 5,000 invocations. Profile by region class and CPU outside the VM. Include actual reuse across candidates and sweeps. A warm vector hit can remove the reason to JIT.

Use a bounded process-local code LRU keyed by slice digest, verified layout and relocation map, engine, bundle, mode, helper ABI, Cranelift version and settings, target triple, CPU features and FP policy. Bind constants and current site tables through context or include all specialized values in the key. Persist at most inert cost and eligibility metadata under a separate host namespace. Revalidate it against the current plan. Never map executable bytes from SQLite. Reject a universal JIT default until it beats both scalar and SoA on representative misses.

## 5. Measurements, targets and landing order

### Evidence and targets

One read-only pass on 2026-12-30, Apple M1, 8 logical CPUs, 16 GiB, arm64, concurrent development. Existing `target/release/omen` reported `omen 0.1.0`, binary SHA-256 `3f6ca636129394bf00a2cab785adefecafeee8c60d90db055d1f5977a508b59c`. Checkout HEAD was `c6bb68f`. Build flags and correspondence to HEAD were not independently established. Each invocation exited 0. Timings include process launch and JSON capture. These single observations predate SQLite. Establish fresh release baselines before drawing conclusions about speedups.

~~~sh
target/release/omen run tests/corpus/MODEL.omn --as-of 2030-01-01 --seed 0 --worlds N --format json
~~~

All numbers below are milliseconds. Targets are proposed native p50 ceilings for the same complete CLI response including requested X-ray and all analyses. Cold uses an empty store and includes publication. Warm edit begins with the unedited model in the store and a fresh process. No prior result for the edit may exist.

| MODEL | N | Observed once | Tier 1 no disk | Final cold | Final warm edit |
|---|---:|---:|---:|---:|---:|
| offshore_commissioning | 10,000 | 198.20 | 140 | 90 | 20 |
| offshore_commissioning | 100,000 | 2,633.99 | 1,400 | 850 | 130 |
| power_contract_composed | 10,000 | 3,724.05 | 1,200 | 500 | 180 |
| power_contract_composed | 100,000 | 7,195.59 | 3,500 | 1,800 | 850 |
| prediction_market_kelly | 10,000 | 399.14 | 240 | 130 | 85 |
| prediction_market_kelly | 100,000 | 2,255.87 | 1,450 | 950 | 700 |

Pin the corpus revision. For offshore wrap the handover report in `reached(complete(deadline))`. For power edit `grid_fee` from 75 to 76 USD. For Kelly change the cautious grid parameter from 1/4 to 1/5. Preserve observer requirements or record a justified miss. Verify identical bytes against each edited uncached run. Also measure an unchanged rerun and an upstream invalidation (flip one log observation, change ρ, shift as-of, change seed). Count hits by kind and record why each expected miss occurred.

**Interactive goals.** Measure three distinct paths so that a quick lookup cannot be reported as a finished analysis.

* Native SQLite partial edit, p95 **under 5 ms at 10k** and **under 35 ms at 100k**. In a resident host with an open DB and warm filesystem pages, drop decoded in-memory results. Time from edited source bytes through checking, binding, validated SQLite retrieval, required effect replay, and the changed downstream scalar report. Use a single unweighted `reached(complete(deadline))` report with a Boolean inversion edit, no extra analyses beyond its normal response. Include serialization. Also time the power edit through both validated phase vectors separately, with the same stretch goals. Report full power latency alongside it. If the event stream dominates, report the miss against target and profile it. Never drop checks to reach 5 ms.
* WASM SIMD128, one warmed worker on the same M1, p95 **under 15 ms for 10k worlds**. Pin browser and WASM build. First gate a simple 10k-world sampled arithmetic report with one keyed Bernoulli per world through alloc, invoke, copy and free. Separately gate the interactive downstream recomputation over 10k prepared power phase pairs including policy and ranking. This second kernel benchmark requires explicit in-memory inputs and excludes upstream simulation. It is not a new wire operation. Measure full unmodified corpus invocations at both sizes as well. Claim 60 fps for an actual UI path only after measured input-to-render p95 under 16.67 ms including transfers, with the requested output intact.
* JIT must pay back compilation on its selected workload and beat the fastest non-JIT path by at least 10% p50 including compilation on cold eligible jobs. Report warm code separately. Otherwise leave auto selection off for that class.

Use a quiet pinned machine, release toolchain, lockfile, target flags, corpus and binary digests, and fixed date/seed. Run five warmups and 30 measured runs per configuration, interleaving variants. Restore an identical pre-edit store each trial. Publish p50, p95, peak RSS/WASM pages, bytes read and written, and full response hashes. Separate front end, bind, fit, cache validate/decode, JIT, simulation, comparisons, sweeps, bootstrap, X-ray and serialization. Report worker counts, hits, lane occupancy and fallback reasons. Compare isolated toggles to the same bundle. Include the original no-cache case to quantify storage overhead. No benchmark result can waive parity.

### Canary → implementation → verification

| Order | First failing test and implementation boundary | Exit criterion |
|---|---|---|
| 0 | Wait for M3.5 on main. Audit its actual `omen-testgen` coverage. Capture old scalar fixtures, including exact masses, support, errors and replay. Add any missing differential hooks before optimizing. | Independent finite interpreter agrees on its supported subset. Freeze scalar and native/WASM baselines on the current corpus. |
| 1 | Pin v0 and v1 AR(1) vectors and old-token rejection. Update stochastic spec, format, engine and guides together if adopted. | Sequential, sought, cold and warm recurrence tests agree bitwise on native and WASM. Review only intentional cross-version changes. |
| 2 | Vary thread count and completion order. Land grain, sweep ordering, fit sharing, allocation changes and profile separately. | Reproduce every row, warning, first fault and trace. Benchmark each change independently. |
| 3 | Implement portable dependency and event codecs, then in-memory reuse. Prime a call from a memo hit, change the caller, test cached→live, live→cached and cached→cached conflicts. | Exact match on law and release conflicts, sensor kernel changes, nested calls, A/B/A cells, changed source offsets, skipped branches and overlapping horizons. |
| 4 | Add native store in order of verified MIR, fits, innovation tiles, world vectors. Mutate each key field. Inject truncated blobs, stale schema, missing effects, interrupted writes, competing writers, read-only paths, full disk and eviction. | Cold, warm, partial, mixed and disabled runs agree. No store access in disabled mode or WASM. Verify warnings and graph equality with edit pairs. |
| 5 | Extract the scalar executor adapter. Add portable masked lanes, then NEON and SIMD128. Test widths 1, 2, 63, 64, 65, 127, 128 and 129, divergent nested matches, unvisited faults, different rejection lengths, skipped acts, Pending, subnormals, signed zero and rational overflow. | Per-lane projected traces and all response bytes agree across scalar, portable lanes, native SIMD and both WASM builds. |
| 6 | Add feature-gated native JIT for pure regions, then helper calls. Test unsupported fallback, compile failure, ABI mismatch, malformed modules, code eviction and helper faults. | Pass the same oracle, including linear conservation and first-fault tests. Enable auto mode only for measured wins. |

For every stage use the eight decision games and three corpus models, shrunk generated programs, fixed and randomized seeds, 1 vs N workers, exact and sampled roots where supported, successful and failing runs, checks, replay, static and weighted X-ray. Compare exact results to the independent finite interpreter and sampled paths to the scalar VM for identical inputs. Statistical closeness cannot certify backend equality. Keep reduced failures as regression tests. Run targeted crate tests first, then `cargo test --workspace` and `cargo check --target wasm32-unknown-unknown -p omen-wasm`. Build optimized scalar and SIMD WASM artifacts and actually execute the byte-parity harness with a required runtime. Exercise native features both disabled and enabled. A skipped runtime test fails the gate.

**Rejected shortcuts.** Whole-model keys invalidate every edit. Value-only memoization loses conflicts and metadata. A global sequential RNG makes branching observable. Reassociating a reduction changes bits. Persisting native code expands the trust boundary and adds relocation and invalidation costs. Each is avoidable with the narrower boundaries above.
