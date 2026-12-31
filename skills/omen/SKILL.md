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

## Write this [v0-core]

| Write | Not |
|---|---|
| `if a { x } else { y }` | `if a { x }` |
| `0 < x && x < 1` | `0 < x < 1` |
| `1000000`, `0.5`, `-1` | `1e6`, `1_000_000`, `.5` |
| `14.Days`, `35.USD` | `14 Days`, `$35` |
| `fact(35.USD, "tariff")`, `guess(0.2, "why")` | `35.USD` alone. Only 0, 1 and 2 need no source |
| `fold(xs, 0, \|n, x\| n + x)`, `scan`, `map` | `for`, `while`, recursion |
| `let y = 1; y + 1` | `let mut y`, `return y + 1;` |
| `map(xs, \|x\| { x + 1 })` | `map(xs, \|x\| { x } + 1)`: the lambda ends at `}` |
| `P { ..p, x: 2 }` | `P { x: 2, ..p }` |
| `get(xs, i)` for a computed `i`, `xs[0]` for a proved one | `xs.get(i)`, `xs[i]` for any `i` |
| `sample(("rain", day), law, latent)` | `sample(law)`, `"rain" + day` |
| `check exact c { assert_eq(f(), 3) }` | `check c { f() == 3 }` |
| `import "prices.omn" as prices;` | `use prices;` |
| `compare_actions(EU, P, x)`, or `under(CDT, EU, P, x)` when a `shadow` predicts P | `under(EU, P, x)` |
| `fact(42.USD, "quote") / 1.MWh` for a price | `unit MWh = 42 * USD;` |

[Traps](../../docs/guide/traps.md) shows each common error with its fix, [patterns](../../docs/guide/modeling-patterns.md) has working recipes, and [style](../../docs/guide/style.md) says how to lay a model out.

## Edit loop [v0-core]

1. Run `omen check model.omn --format json`. Read the first primary span and related sources. Look up the code with `omen guide E-KEY` or the relevant card. Never silence a grade error by changing an assumption's label. Unsure what belongs somewhere? Write `?` and check: the error gives its type, unit, deadline, allowed sources and names that fit.
2. Run `omen test model.omn --as-of 2030-01-01`. For failures keep the original snapshot and use `omen test model.omn --replay TOKEN`. Inspect coverage, support and ESS. A missed possible event can mean insufficient trials.
3. Run `omen xray model.omn --format json`. Trace each report back through decision views, noise, source dates and implicit branches. Check shared procedure IDs against the intended causal story.
4. Run `omen run model.omn --as-of 2030-01-01 --seed 0 --worlds 10000 --format json` for a fixture. Use the actual snapshot date for real inputs. Report conditional denominators, Pending mass, paired differences and assumptions that would change the answer.
5. Finish with `omen fmt model.omn --check`, full check and test. Keep fixtures synthetic. Never paste sensitive snapshots into a test.

## Command line [v0-core]

| Command | For |
|---|---|
| `omen check m.omn` | The full static checker. No simulation |
| `omen run m.omn --as-of DATE` | Simulate the reports. The date is required |
| `omen test m.omn` | Run `check` and `reject` items, as of 2030-01-01 unless told |
| `omen xray m.omn` | What each report depends on. Add `--as-of` for simulated weights |
| `omen fmt m.omn` | Print the canonical text, without writing the file |
| `omen guide [TOPIC or CODE]` | Offline cards |

| Flag | On | Effect |
|---|---|---|
| `--format json` | all | One JSON envelope on stdout |
| `--check` | `fmt` | Exit 1 if not canonical |
| `--as-of DATE`, `--seed N`, `--worlds N` | `run`, `test`, `xray` | Seed 0 and 10,000 worlds by default |
| `--data PATH`, `--data Hook=PATH` | `run`, `test`, `xray` | A JSON snapshot, or a `.csv` or `.tsv` table with a header. Repeats |
| `--allow-unused-data` | `run`, `test`, `xray` | Accept entries for hooks nothing reads |
| `--no-sweeps` | `run`, `xray` | Skip flip points. Faster drafts |
| `--root NAME` | `xray` | One report or check |
| `--replay TOKEN` | `test` | Rerun one failing world |
| `--cache`, `--cache-dir DIR`, `--no-cache` | `run`, `test`, `xray` | Keep results between runs. Off by default |
| `--backend scalar\|soa\|jit`, `--jit` | `run`, `test`, `xray` | What runs the worlds. Same bytes |

Exit status is 0 for success, 1 for a model or test failure, 2 for a bad request or data. [Defaults](../../docs/defaults.md) lists the limits.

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

For theory changes use the [eight analytical games](../../tests/decision-theory/) and [composed models](../../tests/corpus/). For compiler changes find the owner in [invariants](../../docs/invariants.md) and follow the [workflow](../../docs/compiler-workflow.md). Add a failing canary, run local tests, then verify both targets, JSON, guide drift and all fixtures.

## Optional analyses [v1-solver]

Use minimized replay only if failure identity is unchanged. Inspect research and reflection separately. Quote frontier brackets and statistical uncertainty. Keep original campaign evidence.

## Proof claims [v2-research]

Only call an impossibility proved when an exhaustive or certified backend reports complete support coverage. State the scope and assumptions.
