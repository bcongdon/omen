# Stochastic and decision semantics [v0-core]

Normative proposal. A root denotes a measurable function of a frozen data snapshot, an unweighted environment (scenario assignments), an intervention environment, posterior parameters and exogenous noise. Only probability laws induce weights. Competing mechanisms and Knightian cases share one `Scenario<S>` family with nominal axis IDs. Simulation evaluates that function with fixed addresses. Reducers consume the resulting weighted outcomes, including Pending.

## Worlds, keys and reproducibility [v0-core]

1. Resolve data and validate all guards once. A run pins edition, algorithm bundle, model digest, snapshot digest, as-of date, seed and world count. World IDs are zero-based. The model digest protects replay but is deliberately absent from random addresses.
2. A semantic key is a string, integer, date, nullary enum or recursively finite tuple of these. No floats, object addresses, source offsets, map iteration indices or anonymous RNG. The namespace is the canonical project-relative module path including `.omn`, with `::functionName` appended for a stochastic function, so `a.omn::b` differs from `a/b.omn`. Ordinary helpers share their module namespace. The entry, import alias, checkout path and working directory never enter it. Distinct modules share a draw by importing the same generator. Include a stable occurrence ID when repetition is independent.
3. Address A = (stage, world, namespace, key). Stages separate forward Sample, Believe, fit, resampling and diagnostics. Reserve compiler namespaces for processes. Exclude policy, theory, scenario and visitation order. Encode using a type tag byte and payload: 1 string (u32 length in bytes then UTF-8, no normalization), 2 signed i64, 3 signed i64 days since 1970-01-01, 4 enum (two encoded strings, qualified type and variant), 5 tuple (u32 count then encoded elements). All integers little-endian. Stage and namespace are strings, world an i64. Hash ASCII `omen/rng/0`, unsigned u64 seed, encoded A and u64 subcounter j using BLAKE3. Take the first little-endian u64, shift right 12 and set Uⱼ=(bits+0.5)·2⁻⁵². All uniforms are strictly inside (0,1). Start j at zero for each address. Rejection loops consume only local counters.
4. Memoize (canonical law descriptor, release, result) at A per world family. A descriptor includes evaluated parameters, dimensions, sampler version and immutable input-law digest. Check a second use even on a cache hit. Distinct laws or releases at one address are E-KEY, including across compared alternatives. Reject statically evident conflicts and abort on dynamic conflict. For alternative rates transform a single base uniform, e.g. U < p, or use independent keys intentionally. Never cache downstream outcomes across interventions. Recomputed posterior snapshots start a new family but reuse base noise when the seed agrees.
5. Bernoulli(p) means U < p. Uniform01 returns U. UniformInt(a,b) is inclusive, using rejection of unsigned 64-bit words outside the largest multiple of b−a+1 below or equal to 2⁶⁴, then remainder plus a. UniformIndex(xs) is UniformInt(0, len(xs)−1), WindowStart(xs, n) draws as UniformInt(0, len(xs)−n) does, and WeightedIndex(xs, w) is discrete over positions 0 to len(xs)−1. Only WindowStart keeps the items in its descriptor. Discrete CDFs use declaration order and the first cumulative mass strictly above U. Continuous laws use the left quantile. Pin portable math, quantile approximation, summation order and iteration limits by engine version. Require binary64 round-to-nearest, no relaxed SIMD or FMA contraction, deterministic world-index reduction and native/WASM golden vectors before claiming byte parity. Nonfinite results or exhausted numeric iterations fail the run.

**Why branching preserves pairing.** For a fixed compatible descriptor, the bit stream is a pure function of A. Induct on the finite dependency DAG. Parents agree whenever inputs and intervention dependencies agree. Every draw at a common address therefore agrees, including after an arbitrary branch-local sequence of unrelated draws. Swapping evaluation schedules changes only cache occupancy. This argument assumes pure providers, stable keys and acyclic dependencies. It does not establish that a chosen coupling is scientifically correct.

**Query scope.** A bare stochastic report gives an outcome distribution. `expected(e)` integrates a scalar using the currently bound probability laws and evidence. `probability(b)` integrates its Boolean indicator. Both bind the suspended body once as a population query. Never execute an aggregate once per displayed world. `never(byResult)` is short for the probability of Pending at its recorded horizon. Comparisons include both ranking and outcome tables. A bare check over per-world values runs under a single joint world, so repeated keys inside the predicate are coupled.

**Exact test mode.** For finite Bernoulli, finite categorical and bounded integer draws with rational weights, enumerate reachable addresses lazily by replaying the root at each unseen draw, multiplying mass once per distinct address. Integrate unvisited suffixes to one. Use rational arithmetic for supported operations including Beta shape updates and means. Dist equality compares canonical family and parameters. Require a finite bound (default 65,536 leaves per root) and reject unsupported laws or overflow of the bound. This small reference interpreter is independent of the future circuit backend.

Measurement noise is a Sample draw under the sensor's stable key. A sensor keeps one underlying noise law, so compared procedures share the base draw while the kernel is recomputed.

## Numeric domains [v0-core]

`Rat` holds finite exact rationals, `Real` finite binary64. Retain literal lexemes, parse a decimal as an integer over a power of ten and reduce. Carry the domain through quantities, probabilities, simplexes and distribution parameters. Rat uses exact comparison and normalization, and resource exhaustion is E-BUDGET, never a floating fallback. Unannotated rational-capable arithmetic takes the enclosing exact or simulation domain. An explicit Real annotation fixes binary64 even inside a helper. There is no implicit Real-to-Rat conversion, and mixing a fixed Rat into Real arithmetic needs an explicit approximation. Unsupported exact paths are E-TYPE at the first incompatible operation. Annotate exact payoffs `Rat`.

## Marked uncertainty and priors [v0-core]

A module constant such as `guess(uniform(l, h), "why")` or `guess(lognormal90(l, h), "why")` is an immutable descriptor. Each read of the name inside a world is a hidden Believe draw, memoized and keyed by the qualified declaration ID, shared across dates and paired alternatives. Nothing is sampled at module load. Require matching units and l < h, and 0 < l for lognormal90, whose log-location is (ln l + ln h)/2 and log-scale (ln h − ln l)/(2 Φ⁻¹(0.95)), so l and h are the fifth and ninety-fifth percentiles. Both need simulation. A bare range supplies no prior, and a scalar guess has no identified information value.

`assume_prior(S, w, e)` requires a nullary-variant enum S and a Simplex with an explicit Fact, Calibrated or Guess source for every weight in declaration order. It binds that axis once per world to a shared keyed Believe draw in a reserved prior namespace derived from the axis ID, keeps the state hidden from policy views and removes only that Scenario label. Two prior sites for one axis in a binding scope are invalid.

## Processes [v0-core]

Bundle `omen/rng/1` (engine suffix `+rng1`, MIR format 3) changes only AR(1) innovations. Concatenate raw ASCII `omen/ar1-xof/1`, seed as LE u64, then rule 3 encodings of string `sample`, world as Int, string `omen/ar1:` followed within the string by the code namespace, and tuple (key, start as Date). No subcounter follows. Read little-endian word i at byte 8i of the BLAKE3 XOF and use rule 3’s open-uniform conversion. Limit the tick to 0 through 1,048,575 inclusive. See [ADR 0008](../adr/0008-performance-sqlite-cache-soa-jit.md) for trace encoding and golden words. Old tokens fail E-REPLAY on the engine field.

- `ar1(k,start,d,ρ)` is stationary standard Gaussian on daily ticks. Require |ρ|<1 and d≥start. Use innovation Zᵢ=Φ⁻¹(U(k,start,i)) in the reserved process namespace. X₀=Z₀ and Xᵢ=ρXᵢ₋₁+√(1−ρ²)Zᵢ. Fill missing days forward from the nearest cached predecessor. A query for Friday before Monday gives identical bits. The prefix cache includes ρ. Shared innovations can drive a second recurrence explicitly. Xᵢ is released at its day.
- Not available yet (deferred by ADR 0006). Gaussian copula: fix component IDs in declared order, check a symmetric positive definite correlation matrix with unit diagonal, compute unpivoted lower Cholesky L, draw a keyed independent normal per component and tick, then return Fᵢ⁻¹(Φ((LZ)ᵢ)). Cache the vector. Reject singular matrices in this edition. Correlation applies to latent normals.
- Not available yet. Historical moving-block bootstrap: pin ordered log and digest, origin, block length b and length n≥b>0. For tick i≥0 draw index J uniformly in 0…n−b at (k, floor(i/b)), then use row J+(i mod b). Preserve contemporaneous columns. A discontinuity at each block boundary is part of the model.

## Interventions and optimization [v0-core]

A policy declaration defines a **natural** structural cell N(P,v,U) from its body, restricted to pure computation, explicit exogenous draws and immutable inputs, with no nested Act or Shadow and no recursion. MIR retains a nominal PolicyId (module, declaration, specialization), canonical view v, unique decision SiteId and role Act or Shadow. Memoize natural reads by world, policy and view. A shared exogenous cause across views uses the same compatible key. Independent identical source bodies have different PolicyIds, imports preserve identity and inlining cannot split a cell. Equal source text, correlation or equal outputs never create a link.

`shadow(P,v)` reads the hypothesized procedure on a known input without executing the act. Its row is E(v) ∪ {Link<P>} ∪ E(N_P) and it is hidden until a sensor releases it. A predictor can corrupt the read through separate noise. `natural(P,e)` binds only Link<P> over the suspended e to N, reading the policy's own body. No act of P may occur in e. Other escaping links are E-EFFECT.

Build the candidate function before evaluating any world. Edges run from the procedure node to each Act and Shadow, never from the realized act back to a predictor. π → shadow(P, known) → sensor → V → Act(P,V) is legal. V → shadow(P,V) → sensor → V is E-CYCLE.

**Conditional act.** `under(T,R,P,e)` needs one distinguished target occurrence reached at most once per world. A guarded site with a statically identifiable guard is allowed. Count inlined call occurrences: sequence adds, alternatives take the maximum, a bounded loop multiplies. An unknown or greater bound is E-POLICY. Each world records `Skipped` or `Reached(view, action)`. A skipped world keeps its outcome and weight and never gets an invented action. Report reach mass apart from the outcome denominator. A zero-reach candidate can be meaningful under FDT, and fails any check that requires action coverage. All other decision effects must be discharged.

**Candidates.** By default enumerate deterministic tables π:V→A in lexicographic declaration order (false before true, Unit singleton), at most 4096. An oversized table search fails. `Grid(P, [params…], candidate)` as the third argument of `under` replaces the table search with a finite ordered list of distinct typed parameters and a pure function `(param, view) -> action`. No parameter may depend on a draw (E-POLICY). Parameters that are not constants are compared when the model runs. Views and actions may then be continuous. Parameters are fixed before execution, and a candidate cannot see the generator, scenario tag or other worlds. The result is the best among the supplied candidates. ADR 0003 also specifies precommitted contingent plans evaluated by forward replay. They have no prelude name yet.

| T | Evaluation for candidate π |
|---|---|
| CDT | Shadows read N. At the reached Act alone substitute π(V). A skipped world keeps its natural trajectory. |
| EDT | All reads use N. Condition only within reached view strata, using natural masses. |
| FDT | Replace the whole P cell family with π before evaluating any node. Recompute shadows, signals, reach, views and outcomes. Preserve all unlinked causes and noise. |

EDT is updateful. With R for natural reach, V the view, A the natural action and Y the outcome, omitting zero-mass terms,

~~~text
Qπ = Pr(¬R) Law(Y | ¬R)
   + Σv Pr(R,V=v) Law(Y | R,V=v,A=π(v)).
~~~

Skipped weights are unchanged. Within a reached view keep the rows with a matching action and scale them by total view mass over matching mass. Apply the risk functional after reassembly. Every positive-mass reached view needs positive support for the requested action. Exact zero makes the candidate unidentified (E-SUPPORT), never zero utility. Missing sampled matches are unresolved (W-INCONCLUSIVE) and no best is certified over the full menu. EDT needs finite reachable views and discrete actions, and no post-action evidence as a view. Computing a baseline for CDT or FDT never conditions the environment. For all theories distinguish factual evidence on the pre-intervention graph from within-candidate observations, which define selected populations. Unequal normalized weights rule out an unweighted paired SE.

**Oracle obligations.** A helper exports each reveal site with its operand graph, control dependencies and referenced policies. At Compare the signal must be invariant upstream information: no dependence on the target action through values, guards, measurements, reach or signal selection, and under FDT no descendant of the replaced procedure. Unresolved obligations are E-CLAIRVOYANCE. Every dependent result keeps W-ORACLE.

**Analytical conformance cases.** In Newcomb the shadow drives contents with 99% fidelity. CDT leaves contents worth 500000 in expectation, then adds 1000 for two boxes. EDT selects worlds by action. FDT rewrites the predictor's input. Both yield 990000 versus 11000. In the lesion game the shared cause is exogenous, so FDT leaves its probability at 1/2 while EDT shifts it to 0.9 or 0.1. In the twin game the other player is a linked read, so FDT compares only the diagonal (3 versus 1). CDT sees the original opponent mix (1.5 versus 3).

Let Qπs be the normalized outcome law in stratum s. Higher is better. EU integrates utility Y. CVaR(α) uses the **lower** tail, 0<α≤1, integral of the quantile from 0 to α divided by α. Sort ascending and split the boundary atom. Define uπs=EU(Qπs) for the following robust rules.

- `by_scenario(S,e)` binds each enum member once for the entire root and returns an ordered table. Multiple axes form an unweighted product of cells, which implies no distribution or independence. `assume_prior` is described [above](#marked-uncertainty-and-priors-v0-core). The prior's standing enters every affected outcome. A report whose row still contains Scenario<S> is E-SCENARIO: stratify, give a prior or rank with a robust rule. Checks may leave scenarios open and must hold in every one. No default model averaging.
- Maximin maximizes minₛ uπs. MinimaxRegret minimizes maxₛ(maxᵦ uᵦs − uπs). Both select a single table before seeing s. A policy may adapt only to its legal view.
- EAdmissible keeps π iff there exists w≥0, Σw=1 satisfying Σwₛ(uπs−uᵦs)≥0 for every β, over the full closed simplex of joint cells. `EAdmissible(C)` further requires w to meet the bounds of the named credal set C, whose axes must be exactly the scenarios the compared model leaves open. Use rational linear feasibility in exact mode. In sampled mode flag tolerance-sensitive results as uncertain. Report componentwise dominance separately. Weakly dominated ties may survive on a face. No fictitious scalar score.
- `best` returns all maximizers in declaration or menu order, flattening Unit tables to actions. `value` returns the optimal scalar criterion where defined (positive loss for regret). `value_of_waiting(a,b)` is value(b)−value(a) for commensurate EU studies with the same utility, data and environment. Include fees and changed opportunities in b. Equality with oracle value holds only for identical information gains and otherwise unchanged payoffs and choices.

## Learning and conditioning [v0-core]

Take any prior law whose values can be the likelihood's parameter: probabilities for Bernoulli, nonnegative numbers for Poisson and numbers for Normal. The log is a validated `List<T>` or `List<Record<T>>` of observations, conditionally independent with no intervening transformation or selection. Conjugate pairs below stay exact, and so do finite categorical priors with Bernoulli. Other pairs need simulation. Priors use positive shapes, Normal uses variance and Gamma uses rate. The Normal pair is written `update p from log using Normal(r)` with a known pure positive Real variance r and no default. A prior over a unit `U` learns from a log in `U`, with r in `U*U`. No log may depend on a draw, directly or through a helper's argument, because each world would then learn from different data (E-EFFECT). The other pairs take a bare likelihood name. Validate each record and bind snapshot once. Empty logs return the prior unchanged.

| Prior and likelihood | Posterior after n records |
|---|---|
| Beta(a,b), Bernoulli(θ) | Beta(a+Σx,b+n−Σx) |
| Normal(m,v), Normal(θ,r) with known r | v′=1/(1/v+n/r), m′=v′(m/v+Σx/r), Normal(m′,v′) |
| Gamma(a,b), Poisson(θ) per unit exposure | Gamma(a+Σx,b+n) |

For a small unrecognized block with evaluable likelihood, sample fixed-count particles from the prior (or explicit proposal with full support), weight by prior/proposal times likelihood, normalize by log-sum-exp. For sequential SMC multiply by incremental factors, resample systematically below ESS=N/2 with one keyed offset in [0,1/N), stable parent order and unique offspring stream IDs. Reset weights to 1/N, retain ancestry and report pre-resampling ESS. Reject unsupported densities. Freeze the posterior bank before simulation. `believe(k,law)` uses a world-keyed quantile or weighted particle index, shared across branches. Joint blocks pick one whole row. Never refit per policy or treat individual log entries as fresh forward draws.

Trajectory `observe(b)` multiplies weight by 0 or 1. Numeric arguments are nonnegative finite likelihood factors. Conditional expectations are ΣwY/Σw. IS runs to completion. SMC requires aligned observation checkpoints and safe root replay. Compute ESS=(Σw)²/Σw² before every resampling and at exit. Warn below max(20,0.1N) for sampled estimates, report survival and log evidence, and flag very surprising events for review. All-zero sampled weights mean insufficient support in this run. Only exhaustive zero mass proves contradiction. Neither gives a posterior. Do not silently discard failed runs or re-use a log in both stages.

## Reports and paired contrasts [v0-core]

Normalize weights per stratum. Use left inverse empirical CDF for quantiles. For By return Pending mass as never **by the bound**, conditional completed quantiles labeled with denominator, and unconditional quantiles with Pending ordered last. A quantile landing in Pending stays Pending. No mean date without an explicit loss for censoring.

For shared unweighted worlds use Dᵢ=Yᵢ(a)−Yᵢ(b), mean D, sample sd(D)/√N and fraction D>0 with ties separate. For self-normalized IS use the difference of weighted means and paired influence values N[ŵᵢa(Yᵢa−μa)−ŵᵢb(Yᵢb−μb)] for SE. Win rates require a common target measure. For SMC use independent replicate banks or leave SE unavailable. Label SE conditional on a fixed fitted bank. Exact runs have zero sampling SE. No pooling over unweighted scenarios.

## Exact finite information value [v0-core]

For common-weight EU, finite rational support, a common legal action menu at each public history H and a pre-action signal X that the chosen intervention cannot affect, enumerate joint worlds once with weights w and paired utilities Yₐ, per scenario or under an explicit prior:

~~~text
B(h,a)   = Σ worlds with H=h       w Yₐ
I(h,x,a) = Σ worlds with H=h,X=x   w Yₐ
value    = Σh,x maxₐ I(h,x,a) − Σh maxₐ B(h,a)
~~~

Drop empty cells and validate oracle obligations. With a restricted policy family compare the legal baseline and enriched menus directly. A signal determined by H adds zero. Post-action signals, candidate-dependent view laws, incompatible EDT weights and robust objectives are excluded. Report why a value is unavailable instead of substituting a sampled estimate.

## One simulation pass, multiple analyses [v1-solver]

Adapt the [Strong, Oakley and Brennan regression approach](https://pubmed.ncbi.nlm.nih.gov/24246566/). Retain one row per world with joint inputs, strategy outcomes, normalized weights and stratum. One simulation pass permits several subsequent fits. For common-weight EU:

1. Group held-out folds by independent world or particle ancestry. Fit mₐ(X)=E[Yₐ|X] on other folds using weighted categorical cells for small factors and regularized splines or trees with interactions otherwise. Include observable context in both baseline and enriched fits. Preserve observed joint rows. Never permute correlated columns into impossible combinations.
2. Estimate partial EVPI by the weighted mean of maxₐ mₐ(X) minus maxₐ mean(Yₐ) for a fixed baseline view. Also evaluate the learned argmax on held-out realized outcomes for a policy-value check. Bootstrap independent clusters including refitting, report intervals, extrapolation and sparse cells. The plug-in maximum can be optimistic. Keep negative estimates visible as sampling or fitting error. With a changing baseline view compare two cross-fitted policy values. Disable this shortcut for unsupported candidate-dependent weights or non-EU objectives.
3. For a specified Y estimate V(S)=Var(E[Y|X_S]) via held-out Var(Y) minus mean squared prediction error. Use group Shapley increments averaged over permutations of calibrated and guessed **random inputs**, with world residual Var(Y)−V(all parameters). Report signed estimation errors and fit quality. Shared sources get one group or an explicit mixed group. Conditional attribution is predictive, not a causal decomposition. Constant guesses have no identified EVPI. Preferences enter variance only with an explicit weighted sensitivity design, otherwise show a separate sweep. Never impute zero importance to unavailable estimates.
4. Rank Research by positive credible information value for learnable inputs, Reflect by preference thresholds, Ignore only when an upper bound falls below a stated materiality threshold. Otherwise mark unresolved. Evaluate frontier on the declared grid with CRN, bracket every sign change in the paired EU difference and refine by bisection only with justified continuity. Report ties, discontinuities, uncertainty intervals and grid limits. Solve returns feasible grid points. Witness returns a concrete successful trace and replay token. Search exhaustion is inconclusive.

## Exact islands and faster engines [v2-research]

Mark finite, rational, terminating MIR slices with explicit parent interfaces. Compile one variable per shared address to a BDD or deterministic decomposable circuit. Count weighted evidence and joint masses, divide only for positive evidence. Condition a slice on sampled boundary parents, pass its exact conditional kernel or integrated factor onward once, and preserve dependencies across repeated uses. A local zero at sampled parents cannot certify global impossibility. Require full support coverage and verified lowering for a proof. Compare with exhaustive v0 traces before enabling SIMD, SoA or JIT paths.
