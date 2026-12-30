# ADR 0004 — Physical time, public availability and measurements

**Decision for M2 · 2026-12-29.** Replaces the single-epoch release exception in [core calculus](../spec/CORE_CALCULUS.md#information-and-time-v0-core). A simulated outcome can exist without the agent knowing it. Model these dates independently and make every disclosure explicit.

## Epoch algebra

Attach `τ = (phys, pub)` to each value. phys is the earliest time its physical dependencies have resolved. pub is the earliest time the information is available to the modeled decision maker. A payload may name a date much later than either coordinate. In particular, an announced appointment is knowable before the appointment occurs.

Use the existing partial order on times, extended with bottom ⊥ and top hidden. Require phys ≤ pub. Compare pairs componentwise and join each coordinate separately. Never erase an unresolved inequality. Preserve the existing restrictions on mixing dates and loop indices without an explicit monotone mapping.

| Source or operation | Epoch |
|---|---|
| Static constant | (⊥, ⊥) |
| Public event at t, written `@ t` | (t, t) |
| Timeless latent parameter of a fixed prior | (⊥, hidden) |
| Hidden event occurring at t | (t, hidden) |
| Historical observation released later | (event_time, available_at) |
| Pure operation or conditional | Join operand, selection, guard and control epochs |

`believe` introduces a timeless latent draw and joins the law’s dependencies. A posterior fitted at t cannot be used as a prior at an earlier cut. Stamp the act of fitting at the cut, including for an empty log. A hidden state cannot be made timeless by wrapping it in a distribution. Keep control-dependent absence, collection lengths, selection and missingness in the grade.

For `sample(key, law, event)` interpret a public date as (t,t). Add `hidden_at(t)` for (t,hidden). Reserve a timeless declaration `latent` for explicitly exogenous, undated noise. Migrate ambiguous bare `hidden` draw arguments in the games to an explicit origin or timeless latent declaration. Reject an unspecified physical time on a purported dated event. No checker can validate a dishonest declaration of when an event occurs.

~~~text
τ(sample) = τ(event) ⊔ τ(key) ⊔ τ(law) ⊔ τ(pc) ⊔ τ(event selector)
usable at t iff pub ≤ t
~~~

Validate that a physical event is not scheduled before its physical causes. The event selector must be determined by the selected event time. A draw from a hidden law stays hidden even if its event is public. This rule lets simulation continue. Supplying that draw to a decision fails E-CLAIRVOYANCE. A decision requires its view, reach guard, chosen date, policy captures and all control dependencies to be public by t. Compare each obligation, independently of whether the sampled branch ran.

## Authorized observation

Introduce `measure(sensor, key, latent_value, release)`. A statically named sensor specifies input and output types, timing contract, allowed latent input, a fixed pure kernel from input to law, a stable key namespace and a nonempty rationale. In M2 declare sensors as compiler-recognized module descriptors. A kernel may consume its designated input and immutable public configuration. Forbid undeclared captures, effects, nested measurement and oracle authority. Draw the observation internally using the same keyed generator as Sample. The descriptor is a reviewed assumption about the world. Only designated simulation latents and hypothetical procedure reads can be sensor inputs. A sensor cannot override vintage protection, publish a delayed data record early or inspect a hidden revision through a fitted parameter. Preserve those availability constraints separately through transformations.

~~~text
phys(latent_value) ≤ r
pub(pc, key, release selector, sensor selection, configuration) ≤ r
kernel input matches designated latent source and allowed physical history
─────────────────────────────────────────────────────────────────────
measure(sensor, key, latent_value, r) : Output @ (r,r)
~~~

Only the declared latent argument may cross a public availability boundary. Preserve the union of all source IDs, input effects, `Link<P>`, causal ancestry, oracle obligations and the sensor’s own provenance. Introduce Sample for the measurement noise. Lower to a distinct measurement node with latent, kernel, timing, control and noise edges. Add W-DECLASSIFY with the sensor name, rationale, original epoch and release cut. Version the diagnostic registry and X-ray node enum alongside this change before emitting it through a strict ABI. Reveal only the sensor output. The latent variable’s original grade is unchanged.

A sensor can be perfectly revealing. Rejecting probabilities exactly 0 or 1 would leave almost-perfect leaks. The enforceable guarantee is that lowering visibility requires explicit authority and a physically admissible input. A release timestamp alone grants none. A hypothetical policy read inherits physical dependencies of its supplied input, procedure and configuration. It does not inherit the date of a later Act just because both refer to P. Public predictions from linked shadows require an explicit sensor. If the signal changes across candidate procedures, recompute the kernel against that procedure and use a common base noise draw for comparisons. Keep the underlying noise law fixed to avoid a same-key/different-law conflict. See [policy linkage](0003-policy-linkage-conditional-act-and-search.md).

An oracle is a separate, explicitly non-executable benchmark. In its hypothetical graph copy, create a synthetic signal at the decision cut with the source’s original physical and public dates retained as audit metadata. Never assign an impossible pair with pub earlier than phys to an ordinary value. Require the upstream proof in ADR 0003.

## Vintage-safe backtests

Expose a sealed, validated `Series<T>` from a data hook. The snapshot has a run cutoff and synchronization metadata. Each record has a stable observation ID, event time, first availability of **this version**, revision sequence and payload or deletion marker. Require event_time ≤ available_at for historical realized events. Future scheduled dates belong in the payload of an earlier announcement. Reject ambiguous revision ordering, inconsistent IDs and missing vintage metadata with E-DATA. The provider must retain old versions. A latest-only snapshot cannot reconstruct a past information set.

~~~text
as_of_cut(series, t) : List<Record<T>> @ (t,t)
~~~

This trusted projection is the only release operation for a vintage series. Require an authorized series handle, a public cut and guard by t, and t ≤ the run’s as-of bound. The handle must denote a fixed source independent of future data. Selecting a different series after reading tomorrow’s price cannot bypass the cut.

1. Restrict to versions with event_time ≤ t and available_at ≤ t **before** choosing revisions. For each ID take the greatest visible (available_at, revision). Remove visible tombstones and sort deterministically by event time and ID.
2. Return only visible fields and visible metadata. Never expose hidden row counts, future revision flags, indices into the full log, future-derived normalization constants or the full snapshot hash to model code. Bind a source ID and the cut in X-ray. Keep the global digest in the external replay envelope.
3. Allow `update prior from visible using L` on a named cut result. Key fit caches by source, visible version set, prior, likelihood and cut. Do not reuse a full-snapshot fit. A rolling updater must retract superseded sufficient statistics or refit. Cache invalidation must work even when visible counts are unchanged.
4. A walk-forward fold over increasing public dates takes a fresh cut at every decision. Compute predictions before admitting later labels to scoring. A stale snapshot warning is orthogonal to the no-lookahead rule.

## Acceptance tests

- A hidden lesion used directly as a Bernoulli parameter cannot leak through ordinary sampling. A declared diagnostic test can disclose its result. Reject a sensor releasing a hidden June outcome in January, even through a helper or a branch guard.
- In offshore commissioning, expose the realized crane outage via a declared sensor only on eligible windows. If swell closes a window before the outage is queried, record no outage observation. Avoid interpreting skipped calls as successful operations.
- For one event on day 1, release value 8 on day 3 and revise to 11 on day 6. A day-8 run must see no row at day 2, 8 at days 3–5 and 11 from day 6. Repeat with a deletion. Mutating only later revisions must preserve earlier predictions and keyed draws.
- A measured linked prediction remains a dependency of the FDT view. Wrapping an intervention descendant in a sensor does not legalize an oracle. Reject attempts to disclose through key selection, hidden site reach or future-selected sensor parameters.
