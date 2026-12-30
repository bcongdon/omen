# Omen core calculus [v0-core]

Edition 0 is a design contract for a checker and bytecode VM. A program describes a generator, its information boundaries and a set of closed queries. Mode belongs to computations. A realized number can have no remaining effects and still depend on an unknown parameter, choice or future event. Handlers must retain those dependencies.

## Kernel [v0-core]

Strict, left-to-right, immutable, monomorphic after specialization. The following 14 alternatives suffice. Products include records, sums include Bool and structural recursion is limited to bounded folds. Primitive δ is a closed catalogue of deterministic typed operations, including checked arithmetic and calendar arithmetic. A site label ℓ survives optimization.

~~~text
e ::= c | x | λx.e | e e | let x=e in e
    | (eᵢ) | split e as (xᵢ) in e | injᵢ e | case e of {i xᵢ → eᵢ}
    | δ(eᵢ) | fold(e,e,x y.e)
    | perform ℓ op(e) | handle H in e | mark s e

D ::= 1 | base | D·D | D⁻¹
B ::= Unit | Bool | Int | Rat | Real | String | Date | Qty<D> | T × T | T + T
    | List<T> | Map<T,T> | Vec<T,n> | By<H,T> | Dist<T> | Series<T> | Record<T>
    | T →[E] T | {v:B | φ}
T ::= q B [P] @ τ     τ=(phys,pub)  q ::= unrestricted | affine | linear
E ::= ∅ | {L₁,…,Lₙ | ρ}           L ::= Sample | Believe | Observe | Data<h>
                                      | Scenario<S> | Decide<P> | Link<P>
~~~

`By<H,T>` carries an actual bound of type H plus Reached(T) or Pending, with evidence of comparison to the bound. Two summaries with different bounds cannot pool without explicit recensoring. Option is a sum. Duration aliases Days. A distribution is a pure law, not a draw. A `needs` row may also write `DataOf<f>`, which expands after callee inference to exactly the Data labels of the visible function f, private hooks included, and then disappears. Policy symbols and handler descriptors are compiler constants. Only built-in handlers exist in this edition.

| Surface | Elaboration |
|---|---|
| if, match, struct, short circuit | cases, injections and product splits. Evaluate scrutinee once |
| stochastic fn f(args) | ordinary function with a stable namespace for its explicit local draw keys. No implicit draw. An unkeyed law-valued body is rejected |
| data h, provide h | perform Data<h>.read(()) under a root snapshot handler, read as of now |
| facts, guesses, preferences groups | one marked constant per member under shared metadata |
| sensor, measure(s,k,v,r) | a pure kernel descriptor and a distinct measurement node with latent, kernel, timing, control and noise edges |
| as_of_cut(h,t) | trusted projection of a sealed vintage series |
| peek(x), x.f on a live linear x | read unrestricted metadata, x stays live |
| update p from h using L | let log = read(h) in handle Learn(L) in perform Believe.fit(p,log). Result is a law |
| fold(xs,z,f) | fold(xs,z,a x.f(a,x)), accumulator moved on every step |
| scenario(S), by_scenario(S,e) | perform Scenario<S>.get, handle Enumerate(S) in e |
| decide @ t P(v) | perform ℓ Decide<P>.act(t,v). Attach natural cell P(v) |
| natural(P,e) | handle Link<P> over suspended e with P's own body. No act of P in e |
| shadow(P,v) | read natural or replaced policy cell, no new action instance |
| under(T,R,P,e) | handle Rank(R) in handle Compare(T,P) in e, specialized as in stochastic semantics |
| compare_actions(R,P,e) | under(CDT,R,P,e), requiring Link<P> ∉ row(e) |
| credal C(S, ...) { bounds } | a nonempty polytope of weights over joint cells, passed to Rank(EAdmissible(C)) with its Guess source |
| belief(x \| @t), oracle(x) | scoped projection and reveal handlers over a quoted dependency graph |
| fact, guess, calibrated, preference | mark fresh metadata source on a checked input |

## Judgments and effects [v0-core]

Write `K; Γ; Δ ⊢ e : T ! E ▷ Δ′`. K holds refinements, epoch inequalities, an implicit control grade pc and query authority. Γ is reusable, Δ is a set of live resource binders. A result grade g=(P,τ) joins pointwise: union of sources, and the later of each epoch coordinate. Inferred expressions join pc on exit. Rules below omit unchanged contexts. Evaluation threads Δ in written order. Join rows by set union after unification of indexed labels.

~~~text
Γ(x)=T                                Δ(x)=q B[g]    q≠unrestricted
─────────────────────────────         ─────────────────────────────────────
Γ;Δ ⊢ x:T ! ∅ ▷ Δ                     Γ;Δ ⊢ x:q B[g] ! ∅ ▷ Δ\{x}

Γ,x:A;∅ ⊢ e:B ! R ▷ ∅    captures ⊆ Γ
──────────────────────────────────────────────────────────── ABS
Γ;Δ ⊢ λx.e:(A →[R] B)[grade(captures)] ! ∅ ▷ Δ

Γ;Δ ⊢ e:A ! E ▷ Δ₁    extend(Γ,Δ₁,x:A) ⊢ b:B ! F ▷ Δ₂    x ∉ Δ₂
──────────────────────────────────────────────────────────────────── LET
Γ;Δ ⊢ let x=e in b:B ! E∪F ▷ Δ₂

f : (A →[R] B)[g] ! E    a:A′ ! F    A′ <: A
───────────────────────────────────────────────────────────────── APP
f a : B[grade(B) ⊔ g] ! E ∪ F ∪ R

op : A → B ∈ L    a:A ! E
────────────────────────────────────── PERFORM
perform ℓ op(a) : transfer(op,B,a) ! E ∪ {L}

e:A ! {L | ρ}    L ∉ ρ    H:L,A ⇒ B ! F    safe(H,e)
────────────────────────────────────────────────────── HANDLE
handle H in e : B ! ρ ∪ F

K ⊨ φ ⇒ ψ   P ⊆ Q   K ⊨ t ≤ u   E ⊆ F
────────────────────────────────────────────────────────────── WEAKEN
q {v:B|φ}[P]@t ! E  <:  q {v:B|ψ}[Q]@u ! F
~~~

ABS above shows the unrestricted-argument case. For a resource argument put x in Δ and require its discharge. extend adds reusable values to Γ and resources to Δ. For a single-use closure transfer its captured resource subset from Δ into the body judgment and require full consumption there. Function types are contravariant in input, covariant in output and row. No multiplicity weakening by subtyping. Generalize fresh row/grade variables only at unrestricted value bindings. Each row tail has lacks constraints for its explicit labels. For example a handler removing Scenario<S> from {Scenario<S>, Sample | ρ} leaves {Sample | ρ}, even when ρ later instantiates to Data<h>. An explicit needs clause bounds the inferred row, omitted clauses infer it including transitive imports. Row masking on an absent label is a redundant identity only for ambient root providers. Every handler has a checked transfer function for output grades.

`expected` accepts a suspended numeric computation with residual row contained in {Sample, Believe, Observe} after outer providers and local handlers are accounted for. Reject an unresolved tail. Specifically Scenario<S> escaping this boundary is E-SCENARIO. `expected(by_scenario(S,e))` is ill-typed if the inner result is a table. Use stratified means via `by_scenario(S,expected(e))`, whose outer binder specializes e at each S before checking the inner reducer. No prior is implicit. Pure operations cannot discharge effects. A root may simulate Sample, Believe and Observe and bind declared data. It may never silently select a scenario, model or decision.

## Units, refinements and standing [v0-core]

Normalize dimensions to finite integer exponent maps. Atoms are the prelude's and those a program declares. Each has an exact positive size over atoms that stand alone, so `Weeks` is 604800 `Seconds` and `unit kWh = 1000 * Wh` is 1000 `Wh`. Two forms match when their expansions have equal exponents. Multiplication adds and division subtracts, after the right operand takes the scale of the left for each shared base, so no form holds two scales of one base. Comparison and addition require matching forms and use the scale of the left operand. Everything else, including subtyping, requires identical forms, and `convert(x, U)` moves between matching ones. The factors are definitions: they are in Math and add no source. USD/Seat times Seat is USD. Rates are quantities. See [ADR 0011](../adr/0011-user-and-scaled-units.md). Calendar months require an anchor for day conversion. PreTax<USD>, AfterTax<USD> and RealUSD<2026> are distinct nominal atoms, with no implicit erasure. Explicit conversions require typed rates or schedules and retain all input sources. Zero may be checked at any expected numeric unit.

Check refinements by constant folding, branch facts, interval bounds and recognized constructor lemmas. For example Prob is Real with 0 ≤ self ≤ 1. Simplex<N> is Vec<Prob,N> summing to one. Exact decimal literals are rationals during checking. Binary64 ingress uses finite values and an absolute simplex tolerance of 1e-12 followed by recorded normalization. Reject a disproved or unproved narrowing. `Prob.check(x)` returns Option<Prob> for dynamic input. Host decoding and distribution constructors validate their invariants again. No unchecked cast or implicit clamp.

Standing is the powerset of source IDs ordered by inclusion. Each ID has a declaration span, kind and metadata. Math is ∅. Equal values at distinct sites retain distinct identities. Operations propagate actual dependency expressions through function summaries, specialized with argument grades, including closure captures and implicit flows.

~~~text
a:A[P]@s   b:B[Q]@t   δ:A×B→C
────────────────────────────────────────────────────
δ(a,b):C[P∪Q∪pc.P]@max(s,t,pc.t)

sourceOK(k,m,v)   v:B[P]@t
────────────────────────────────────────────────────
mark (i,k,m) v:B[P∪{i}]@t

body:B[P]@t    ∀i∈P. kind(i)∈Allowed
────────────────────────────────────────────────────
body satisfies B / {Allowed}
~~~

- Allow bare 0, 1, 2, pi, EULER, unit identities, type indices and definitional conversions. Dates in calendar schedules are explicit fixed scenario coordinates. Other empirical numerals require a source constructor or a declaration group, even inside a distribution. Constant-only arithmetic folds before checking this exemption. A syntactic convention cannot validate the author's honesty.
- Fact requires a verified provider binding or a ground constant with a nonempty citation. Citations are author attestations visible for review. Calibrated requires a validated log or a positive n and source. Guess and Preference require a nonblank rationale. Decision(P) is introduced only by the decision operation. Marking never deletes an existing ID. Learn adds calibration evidence and retains prior and log IDs. Samples retain law and key dependencies, plus separate MIR noise identities for attribution.
- A group marks each member's whole value, including 0, 1 and 2, with a distinct stable source ID under the common citation or rationale. Structured members keep field paths.
- A case joins scrutinee grade into each arm's pc and joins all result grades. Propagate tags, collection length and lookup keys. Split products preserve field grades plus control dependencies. At a function boundary check the body under neutral pc, specializing used inputs and captures. Join caller pc back onto the result. Check all effect-site obligations against the caller pc as well. A helper cannot hide a future-dependent call guard. A Fact-only schedule called with `Building` and `Online` literals therefore passes even when the caller chooses between the results using a Guess. The selected value retains that Guess. Calling the function directly with a Guess-dependent argument it tests fails. Export the inferred constraint on its argument in its signature.
- `a && b` and `a || b` are lazy and graded like `if`: the right operand is checked under the pc joined with the left operand, and the left operand joins the result as control. A left operand that is late or hidden would otherwise decide whether an earlier `measure` or `as_of_cut` happens. Bind the reading with `let` first when it should happen either way.
- Every definition has two summaries, inferred before optimization. Result transfer maps symbolic parameter grades and control context to field-sensitive result dependencies and epochs. Introductions I are the union of source IDs introduced or referenced by the body: globals, captures, policy choices, data reads, fit evidence, guards, argument expressions and transitive callees, over both arms before dead-code elimination. Reading a formal input introduces nothing. A callback's introduction summary is a parameter discharged at specialization. `introduces {Allowed}` checks `kinds(I) ⊆ Allowed`, and is never computed by subtracting input IDs from output IDs, so passing a Guess that the body also reads globally still fails. Violations are E-PROVENANCE with the source ID, definition, use path and contract span. It is independent of the total contract `/ {Kind}` and promises no purity.
- Stale sources retain their IDs through all joins. Reported importance is dynamic and can never narrow a static grade.

## Information and time [v0-core]

Each value has an epoch τ = (phys, pub). phys is the earliest time its physical dependencies have resolved. pub is the earliest time the decision maker can know it. Require phys ≤ pub. Use bottom ⊥ for static constants, ordered dates and loop indices, and top hidden. Compare and join componentwise, never erase an unresolved inequality, and mix dates with loop indices only through an explicit monotone mapping. A date payload may name a future appointment already known today.

| Source or operation | Epoch |
|---|---|
| Static constant | (⊥, ⊥) |
| Public event at t, written `@ t` | (t, t) |
| Timeless latent parameter of a fixed prior | (⊥, hidden) |
| Hidden event occurring at t | (t, hidden) |
| Historical observation released later | (event_time, available_at) |
| Pure operation or conditional | join of operand, selection, guard and control epochs |

`sample(key, law, event)` has τ = τ(event) ⊔ τ(key) ⊔ τ(law) ⊔ τ(pc) ⊔ τ(event selector). A date means a public event (t,t), `hidden_at(t)` means (t,hidden) and `latent` is explicitly exogenous undated noise. A physical event cannot be scheduled before its causes: a dated draw needs phys of its law, key and event selector ≤ the event date, or it is E-CLAIRVOYANCE. A later guard does not reject it, because the draw exists whether or not the branch reads it. The guard joins the result. A draw from a hidden law stays hidden even when its event is public. `believe` introduces a timeless latent draw joined with the law's dependencies. A posterior fitted at t cannot serve as a prior at an earlier cut, and the fit is stamped at the cut even for an empty log. A distribution wrapper never makes hidden state timeless. Control-dependent absence, lengths, selection and missingness stay in the grade.

now is a fixed request parameter. Prove calendar order by literal comparison, manifest bounds or a `require` guard checked before execution. Reject an unresolved ordering. Data hooks read as of now, so a model that uses data inside dated events needs `require now <= date("...");` with a date no later than the first event. A fold over weekdays(a,h,…) gives day ≤ h in its step, so an accumulator reading only day-released inputs has final bound h assuming the initializer is available by h. Empty ranges retain initializer grade.

~~~text
x:B[P]@(p,u)    K ⊨ u ≤ t
────────────────────────────── MEM
x usable at t

v:V[P]@(p,u)   K ⊨ u ⊔ pc.pub ≤ t   t known by t   P₀:V→A
──────────────────────────────────────────────────────────────── ACT
decide @ t P₀(v) : A[P∪pc.P∪{Decision(P₀)}]@(t,t) ! {Decide<P₀>}

v:B[P]@(p,u)   K ⊨ p ≤ r   pub(pc, key, r, sensor, config) ≤ r
s : B → Dist<C>, v a designated latent
──────────────────────────────────────────────────────────────── MEASURE
measure(s,k,v,r) : C[P∪Q(s)∪pc.P]@(r,r) ! E ∪ {Sample}

x:B[P]@τ    posterior kernel κ(x,F_t) available
──────────────────────────────────────────────────────────── PROJECT
belief(x | @t) : Dist<B>[P∪sources(F_t)]@(t,t)

query authority    x:B[P]@τ    x upstream of target decision
──────────────────────────────────────────────────────────── REVEAL
oracle(x) : B[P] at the decision cut, with mandatory oracle annotation
~~~

ACT also checks the selection of the epoch, call reachability, policy dispatch and all accessible captures, for each obligation whether or not the sampled branch ran. A decision is its own public action at t.

**Measurement.** A sensor is a module declaration with a name, one input type, an output type, a nonblank rationale and a pure kernel block. The kernel may use its designated input and immutable public configuration only: no other captures, effects, nested measurement or oracle authority. Only designated simulation latents and hypothetical procedure reads can be sensor inputs. A sensor cannot override vintage protection, publish a delayed record early or inspect a hidden revision through a fitted parameter. The output keeps all sources, effects, `Link<P>`, causal ancestry and oracle obligations of the input plus the sensor's own, draws its noise from the keyed generator and emits W-DECLASSIFY with the sensor, rationale, original epoch and release. The input keeps its own grade. A sensor may be perfectly revealing: the guarantee is explicit authority and a physically admissible input, not a bound on information.

**Vintage series.** A `Series<T>` hook is a sealed validated snapshot. Each version has an observation ID, event time, first availability, revision sequence and payload or deletion marker, with event ≤ available. `as_of_cut(series,t)` keeps versions with event ≤ t and available ≤ t, then takes the greatest (available, revision) per ID, drops deletions and sorts by event time and ID. It returns `List<Record<T>>` at (t,t). It needs an authorized series handle that does not depend on future data, a public cut and guard by t, and t provably ≤ now (for example through `require date("...") <= now;`). Nothing about hidden rows is observable: no counts, revision flags, full-log indices or full-snapshot hashes. Fit caches are keyed by source, visible versions, prior, likelihood and cut.

A policy body models the **natural** action used by the comparison handler. Its hidden causes may correlate with action, but candidate policies are functions of v alone. Hidden policy effects and sources enter natural-action and shadow summaries and the comparison result. Never expose the baseline's latent state through a candidate. Shadow results are hidden until a sensor releases them. A hypothetical read inherits the physical dependencies of its input, procedure and configuration, not the date of a later act. Reject decision-dependent views for the same target and any causal cycle. A comparison query cannot be nested inside a decision to launder future observations.

Observation conditioning uses only records available by the query cut. PROJECT integrates over hidden/future noise using the model and visible history. In v0 allow finite enumeration or recognized conjugate kernels only, otherwise E-EFFECT. REVEAL is confined to labeled comparison runs, never an executable strategy. Infer a requires-oracle obligation on any enclosing helper, propagate through calls and discharge only at a comparison root with W-ORACLE. In particular a helper such as informed() can be defined outside that root.

**Handler grades.** A handler removes a row label only. Retain source IDs from handled operations, parameters, model selection, weights and observed values, plus the policy baseline when read. Keep the input time bound unless a specific rule permits lowering it. Aggregate query results are terminal analysis values, unavailable as policy inputs. The special projection rule integrates a law at a legal cut. It does not sample a secret realization into the public view. Specialize function summaries over caller epochs and prove all internal ACT premises at call sites. A fold with a sorted clock may assign the previous accumulator the previous tick's bound. Using the horizon as a bound inside each step would needlessly reject adapted policies.

## Resources and resumption [v0-core]

Products and collections containing a linear element are linear, otherwise affine if any component is affine. Disallow copying, field projections that would drop a live sibling, and implicit disposal of linear values. Consume by pattern, return or declared consuming operation. An affine remainder may be explicitly discarded by wildcard. An unrestricted lambda cannot capture a resource. A consuming lambda is itself single-use.

~~~text
s:A+B ! E ▷ Δ₁   (Δ₁,xᵢ:Aᵢ ⊢ eᵢ:Tᵢ ! Eᵢ ▷ Δ₂)ᵢ   pcᵢ=pc⊔grade(s)
──────────────────────────────────────────────────────────────────── CASE
case s of … : join(Tᵢ) ! E∪⋃Eᵢ ▷ Δ₂

xs:List<X> ▷ Δ₁    z:A ▷ Δ₂    Γ;a:A,x:X ⊢ step:A ! F ▷ ∅
──────────────────────────────────────────────────────────────────── FOLD
fold(xs,z,a x.step):A ! E_xs∪E_z∪F ▷ Δ₂
~~~

CASE compares the same residual binder identities after arm-local discharge. FOLD checks an inductive grade bound, consumes both step bindings when linear, and returns z unchanged on empty input. No loop-carried resource may hide in a reusable capture.

`safe(H,e)` for any enumerating, resampling or comparing handler requires no free resources in its replay root, an unrestricted reported result and a replayable immutable environment. Implement branching by rerunning that closed root in a fresh arena with a fixed intervention and shared immutable exogenous noise. Construct lots inside each run. Never clone a live linear continuation. A VM using actual multi-shot resume additionally requires an empty live resource set at capture, including stack slots and closures. Otherwise replay from the root or reject E-LINEAR. An SMC checkpoint obeys the same constraint. A zero-weight world still completes resource checking. This proves use-once per realized path, not economic conservation against arbitrary minting. For a closed ledger hide constructors and prove balance separately.

**Peek.** An unrestricted field of a live linear record may be read without consuming it, as `lot.basis` or `peek(lot).basis`, until the value is moved. The result's grade includes the owner's dependencies, collection selection and pc. No reference or authority escapes. A read after the move is E-LINEAR.

~~~text
Δ(x) = linear Lot    f ∈ readable(Lot)    field(f) unrestricted
──────────────────────────────────────────────────────────────
Γ;Δ ⊢ x.f : field(f)[field grade ⊔ selection grade ⊔ pc] ! ∅ ▷ Δ
~~~

Only the defining module constructs or destructures a linear record. Protected inventory tokens, their single issuance per execution from snapshot descriptions, and checked `split`, `merge` and `sort_by` are specified in [ADR 0005](../adr/0005-linear-inventories-evpi-and-prior-art.md) and are not available yet.

## Random clocks [v2-research]

A stopping time τ requires evidence that {τ ≤ t} is observable at every deterministic t. Compare τ ≤ σ only with a pathwise proof, including τ=∞. No observation of eventual completion from inside an earlier decision. Until such proof terms exist, use a bounded fold testing a public guard at each step and return Pending at the horizon. See [open questions](../../OPEN_QUESTIONS.md).
