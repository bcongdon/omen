---
name: omen
description: Write, review and test Omen possible-worlds models, diagnose .omn programs, or change their compiler, decision rules and inference engine.
---

# Omen [v0-core]

Draft for edition 0. `omen check` runs the full static checker, `omen test` runs the checks and `omen run` simulates the reports. Report only what you ran and label any hand calculation.

## Start with the question [v0-core]

Identify the decision, legal information at its date, outcome unit, horizon, and who chooses the risk or ambiguity criterion. Inspect nearby models and run `omen guide`, then `omen guide std` or `omen guide policies`. The offline fallback is [grammar](../../docs/spec/GRAMMAR.md). Start with a finite example whose answer you can calculate.

~~~omn
fn delay() -> Bool { sample("delay", Bernoulli(guess(0.25, "provisional rate")), now) }
report risk = probability(delay());
check exact calibration { assert_eq(probability(delay()), 0.25) }
~~~

## Edit loop [v0-core]

1. Run `omen check model.omn --format json`. Read the first primary span and related sources. Look up the code with `omen guide E-KEY` or the relevant card. Never silence a grade error by changing an assumption's label. Unsure what belongs somewhere? Write `?` and check: the error gives its type, unit, deadline, allowed sources and names that fit.
2. Run `omen test model.omn --as-of 2030-01-01`. For failures keep the original snapshot and use `omen test model.omn --replay TOKEN`. Inspect coverage, support and ESS. A missed possible event can mean insufficient trials.
3. Run `omen xray model.omn --format json`. Trace each report back through decision views, noise, source dates and implicit branches. Check shared procedure IDs against the intended causal story.
4. Run `omen run model.omn --as-of 2030-01-01 --seed 0 --worlds 10000 --format json` for a fixture. Use the actual snapshot date for real inputs. Report conditional denominators, Pending mass, paired differences and assumptions that would change the answer.
5. Finish with `omen fmt model.omn --check`, full check and test. Keep fixtures synthetic. Never paste sensitive snapshots into a test.

## Presenting a model: Model Pages [v0-core]

Any `.omn` opens in the browser with a page made for it: verdict, shapes, odds, levers. When a person has to decide something, write `name.view.js` beside `name.omn` and say it properly. It is plain JavaScript with no build step.

~~~js
import { html, useState, Page, Verdict, Density, Cdf, Slider, Knob, Val, Levers, Assumptions, XrayPreview } from 'omen-ui';
export const config = { title: 'Savings', labels: { average: 'On average', Growth: 'Mostly stocks', 'knob:Growth': 'Stocks in Growth' } };
export default function View({ model }) {
  const [target, setTarget] = useState(500_000);
  return html`<${Page} controls=${html`<${Slider} knob="tax_rate" label="Tax on withdrawal" />`}>
    <h1>How much should sit in stocks?</h1>
    <p class="lead">Taxed at <${Knob} name="tax_rate" />, the middle decade ends at <${Val} root="average" policy="Growth" stat="p50" />.</p>
    <${Verdict} root="average" showDeltas />
    <${Density} root="average" refs=${[{ value: target, label: 'Target' }]} shade=${{ below: target }} />
    <${Cdf} root="average" threshold=${target} onThresholdChange=${setTarget} thresholdLabel="Target" />
    <h2>What would change the answer</h2><${Levers} root="average" />
    <details class="appendix"><summary>Sources and structure</summary><${Assumptions} /><${XrayPreview} root="average" /></details>
  <//>`;
}
~~~

- **Order.** The question, the verdict, why, the shape of outcomes, what would change it, sources. Put the three to six assumptions that matter most in the rail.
- **Names.** `root` and `policy` are names in the source. `knob` is a `let`, a match arm, a function that holds one unnamed guess, or `function.1` for the first of several. A wrong name shows the right ones on the page.
- **More parts.** `Fan` for `(Date, number)` paths, `Simplex` for `simplex([...])` odds, `ScenarioPick`, and `Cdf mode="cdf"` for a `By<Date, _>`. Two rules over one outcome go in one `Verdict roots=${[...]}`.
- **In code.** `model.stat(root, 'p50', { policy, stratum })`, `.prob(root, '>=', x, …)`, `.best(root)`, `.delta(root, a, b)`, `.knob(ref)`. They are null until the first run, so guard them. Draw your own SVG when the subject has a picture of its own, as in [the van page](../../examples/used_van.view.js).

Never type a result into the prose. Use `Val` or `model`, and make any claim that an edit could falsify conditional. Never average over scenarios: name a `stratum` or show them side by side. Say when two rules disagree. A `Val` is underlined in the colour of the weakest thing it rests on, so do not restyle it.

Preview with `node ui/serve.mjs name.view.js` after `./ui/build.sh` (it reloads on save, only on this computer). Move every control, and fix every red box and console error. With `--wait` it exits when the reader presses "Send to agent", and prints what they changed, what moved and what they asked. The same text is in `name.feedback.md`, or in their clipboard from "Copy diff". Treat a changed assumption as the reader's view and ask before writing it into the model.

## Repairs worth remembering [v0-core]

| Symptom | Inspect |
|---|---|
| Incompatible key | Use one Uniform01 draw and compare different thresholds for a shared population. Index independent events by stable occurrence. |
| Unweighted alternatives | Keep a table or choose a robust rule. A prior is a substantive input. |
| Future information | Restrict the view, use an available predictive law or price a later decision separately. Mark oracle runs as benchmarks. |
| Missing provenance | Cite a real source, fit a log, explain a guess or label a preference. Preserve uncertainty in control flow. |
| Consumed lot | Construct inside the replay root and consume once per branch. |
| Misleading median | Show non-completion by the horizon beside any completed-only summary. |
| No theory in mind | `compare_actions` when nothing predicts the policy. E-POLICY means a linked shadow does, so ask which of CDT, EDT or FDT is meant. |
| Partly known odds | Bound scenario weights with a sourced `credal` set and rank with `EAdmissible(C)`. Do not collapse the range into a prior. |
| History in a table | `bootstrap_window` draws one block of whole rows, `bootstrap_blocks` a path of them. `xs[i]` needs a position proved in range, from a literal, `month(m) - 1` or `UniformIndex(xs)`. Use `get` otherwise. |
| Balance over time | `scan` over `months(a, b)` with a record state, `S { ..s, cash: … }` for the changed fields. Report `map(path, \|s\| (s.month, s.cash))` for a fan of quantiles and sample worlds. |
| Bad things come together | `let (a, b) = sample(k, GaussianCopula((law, law), [[1, r], [r, 1]]), latent)`. The correlation is a guess with a source and gets swept. |
| A fan per action | `by_policy(P, path)` runs every candidate in the same worlds. Put `by_scenario` outside. Do not copy the report per action. |
| What to learn first | EVPI rows exist for `EU`, `CVaR` and `MinimaxRegret`, by the criterion of the ranking. Zero under `CVaR` can be true: the input may not change the worst worlds. |
| Counting seats, tons, MWh | Declare it: `unit Seat;`, `unit MWh = 1000 * kWh;`. Operators convert between scales, signatures do not: `convert(x, kWh)`. A price or exchange rate is a sourced value, `fact(42.USD, "…") / 1.MWh`, never a unit. |
| Prior is not conjugate | `update` takes any law that fits the likelihood. Beta/Bernoulli, Gamma/Poisson, Normal/Normal and Categorical priors stay exact; other pairs need simulation. |

For theory changes use the [eight analytical games](../../tests/decision-theory/) and [composed models](../../tests/corpus/). For compiler changes find the owning crate in the [ABI map](../../docs/spec/HOST_ABI.md). Add a failing canary, run local tests, then verify both targets, JSON, guide drift and all fixtures.

## Optional analyses [v1-solver]

Use minimized replay only if failure identity is unchanged. Inspect research and reflection separately. Quote frontier brackets and statistical uncertainty. Keep original campaign evidence.

## Proof claims [v2-research]

Only call an impossibility proved when an exhaustive or certified backend reports complete support coverage. State the scope and assumptions.
