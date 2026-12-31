---
name: omen
description: Write, review and test Omen possible-worlds models, diagnose .omn programs, or change their compiler, decision rules and inference engine.
---

# Omen

`omen check` runs the full static checker, `omen test` runs the model's own checks, and `omen run` simulates the reports. Report only what you actually ran, and label any hand calculation clearly.

## Start with the question

Before writing code, pin down the decision being made, what information is actually available at the decision date, the outcome unit, the time horizon, and who chooses the risk or ambiguity rule. Inspect nearby models and run `omen guide` (plus `omen guide std` or `omen guide policies`); the offline spec fallback is the [grammar](../../docs/spec/GRAMMAR.md). Start with a small finite model whose answer you can check by hand:

```rust
fn delay() -> Bool { sample("delay", Bernoulli(guess(0.25, "provisional rate")), now) }
report risk = probability(delay());
check exact calibration { assert_eq(probability(delay()), 0.25) }
```

## Write this

| Write | Not |
|---|---|
| `if a { x } else { y }` | `if a { x }` |
| `0 < x && x < 1` | `0 < x < 1` |
| `1000000`, `0.5`, `-1` | `1e6`, `1_000_000`, `.5` |
| `14.Days`, `35.USD` | `14 Days`, `$35` |
| `fact(35.USD, "tariff")`, `guess(0.2, "why")` | `35.USD` alone (only 0, 1 and 2 need no source) |
| `fold(xs, 0, \|n, x\| n + x)`, `scan`, `map` | `for`, `while`, recursion |
| `let y = 1; y + 1` | `let mut y`, `return y + 1;` |
| `map(xs, \|x\| { x + 1 })` | `map(xs, \|x\| { x } + 1)` (the lambda ends at `}`) |
| `P { ..p, x: 2 }` | `P { x: 2, ..p }` |
| `get(xs, i)` for a computed `i`, `xs[0]` for a proved one | `xs.get(i)`, `xs[i]` for an arbitrary `i` |
| `sample(("rain", day), law, latent)` | `sample(law)`, `"rain" + day` |
| `check exact c { assert_eq(f(), 3) }` | `check c { f() == 3 }` |
| `import "prices.omn" as prices;` | `use prices;` |
| `compare_actions(EU, P, x)`, or `under(CDT, EU, P, x)` when a `shadow` predicts `P` | `under(EU, P, x)` |
| `fact(42.USD, "quote") / 1.MWh` for a price | `unit MWh = 42 * USD;` |

See [traps](../../docs/guide/traps.md) for common errors and fixes, [patterns](../../docs/guide/modeling-patterns.md) for working recipes, and [style](../../docs/guide/style.md) for file layout.

## Edit loop

1. Run `omen check model.omn --format json`. Read the first primary span and its related sources, and look up unfamiliar codes with `omen guide E-KEY` (or whichever code fired). Never silence a grade error by relabeling a guess as a fact. If you aren't sure what fits in a spot, put `?` there and check: the error tells you the expected type, unit, deadline, allowed sources, and names in scope that fit cleanly.
2. Run `omen test model.omn --as-of 2030-01-01`. When a test fails, keep the original snapshot and rerun the exact world with `omen test model.omn --replay TOKEN`. Check coverage, support, and ESS -- a missed `possible` event can simply mean too few trials.
3. Run `omen xray model.omn --format json` to trace each report back through decision views, noise, source dates, and implicit branches. Make sure shared procedure IDs match the intended causal story.
4. Run `omen run model.omn --as-of 2030-01-01 --seed 0 --worlds 10000 --format json` for fixtures (or use the real snapshot date for live inputs). Report conditional denominators, `Pending` mass, paired differences, and whichever assumptions could flip the answer.
5. Finish with `omen fmt model.omn --check`, plus a clean `omen check` and `omen test`. Keep fixtures synthetic, and never paste sensitive snapshots into a test.

## Command line

| Command | For |
|---|---|
| `omen check m.omn` | Run the full static checker with no simulation |
| `omen run m.omn --as-of DATE` | Simulate the reports (`--as-of` is required) |
| `omen test m.omn` | Run `check` and `reject` items (as of 2030-01-01 unless told) |
| `omen xray m.omn` | Show what each report depends on (add `--as-of` for simulated weights) |
| `omen fmt m.omn` | Print canonical source without overwriting the file |
| `omen guide [TOPIC or CODE]` | Print offline reference cards |

| Flag | On | Effect |
|---|---|---|
| `--format json` | all | Emit one JSON envelope on stdout |
| `--check` | `fmt` | Exit 1 if the file is not in canonical form |
| `--as-of DATE`, `--seed N`, `--worlds N` | `run`, `test`, `xray` | Defaults to seed 0 and 10,000 worlds |
| `--data PATH`, `--data Hook=PATH` | `run`, `test`, `xray` | Supply a JSON snapshot or a `.csv`/`.tsv` table with a header (repeatable) |
| `--allow-unused-data` | `run`, `test`, `xray` | Ignore entries for hooks that nothing reads |
| `--no-sweeps` | `run`, `xray` | Skip flip-point sweeps for faster drafts |
| `--root NAME` | `xray` | Inspect one report or check |
| `--replay TOKEN` | `test` | Rerun one failing world |
| `--cache`, `--cache-dir DIR`, `--no-cache` | `run`, `test`, `xray` | Persist results in SQLite between runs (off by default) |
| `--backend scalar\|soa\|jit`, `--jit` | `run`, `test`, `xray` | Choose the world executor (identical bytes across all three) |

Exit status is 0 for success, 1 for a model or test failure, and 2 for a bad request or data error. See [defaults](../../docs/defaults.md) for limits and defaults.

## Presenting a model: Model Pages

Any `.omn` opens in the browser with an auto-generated page of verdicts, distributions, odds, and levers. When an actual decision maker will read it, write `name.view.js` beside `name.omn` (plain JS, no build):

```js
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
```

- **Order.** Lead with the question, then the verdict, why it comes out that way, the shape of outcomes, what would change the answer, and finally the sources. Put the three to six assumptions that matter most in the control rail.
- **Names.** `root` and `policy` match names in the `.omn` source. `knob` can be a `let`, a match arm, a function holding a single unnamed guess, or `function.1` for the first of several. A typo lists valid names.
- **Hints.** Give each `Slider` a one-line `hint`, or its source note shows. Say when percentages are alternatives, not shares.
- **More components.** Use `Fan` for `(Date, number)` paths, `Simplex` for `simplex([...])` odds, `ScenarioPick` for scenario axes, and `Cdf mode="cdf"` for a `By<Date, _>` deadline. Put two rules over one outcome in one `Verdict roots=${[...]}`.
- **In code.** `model.stat(root, 'p50', { policy, stratum })`, `.prob(root, '>=', x, …)`, `.best(root)`, `.delta(root, a, b)`, and `.knob(ref)` all return `null` until the first run completes, so guard them. Draw a custom SVG when the domain has a natural visual of its own, as in [the van page](../../examples/used_van.view.js).

Never hard-code a simulated number into prose: always render it through `Val` or `model`, and keep any interpretive claim conditional on what the numbers actually say. Never average across scenarios (name a `stratum` or display them side by side), and call it out when two rules disagree. Leave `Val`'s underline alone: its color is the number's weakest standing.

Preview locally with `node ui/serve.mjs name.view.js` after `./ui/build.sh` (reloads on save). Exercise every control and fix every red box or console error. With `--wait`, it exits when the reader clicks "Send to agent", printing what changed, what moved, and what they asked (also in `name.feedback.md`, or clipboard via "Copy diff"). Treat changed assumptions as the reader's view and ask before writing them into the model.

## Repairs worth remembering

| Symptom | Inspect |
|---|---|
| Incompatible key | Draw one `Uniform01()` and compare different thresholds for a shared population; index independent events by a stable occurrence ID. |
| Unweighted alternatives | Keep a stratified table or pick a robust rule (`Maximin`, `MinimaxRegret`, `EAdmissible`). A prior is a substantive modeling input. |
| Future information | Restrict the view, use an available predictive law, or price a later decision separately. Keep `oracle` runs labeled as benchmarks. |
| Missing provenance | Cite a real source, fit a log, explain a guess, or label a preference. Preserve uncertainty through control flow. |
| Consumed lot | Construct linear lots inside the replay root and consume them once per branch. |
| Misleading median | Always show non-completion (`Pending`) mass alongside any completed-only summary. |
| No theory in mind | Use `compare_actions` when nothing predicts the policy. `E-POLICY` means a linked `shadow` exists, so ask whether CDT, EDT, or FDT is intended. |
| Partly known odds | Bound scenario weights with a sourced `credal` set and rank with `EAdmissible(C)` instead of collapsing the range into a single prior. |
| History in a table | `bootstrap_window` draws one block of whole rows and `bootstrap_blocks` chains them. `xs[i]` needs a proved in-range index (a literal, `month(m) - 1`, or `UniformIndex(xs)`); otherwise use `get`. |
| Balance over time | `scan` over `months(a, b)` with a record state (`S { ..s, cash: … }`), and report `map(path, \|s\| (s.month, s.cash))` for quantiles and sample worlds. |
| Bad things come together | `let (a, b) = sample(k, GaussianCopula((law, law), [[1, r], [r, 1]]), latent)`. The correlation is a sourced guess and gets swept. |
| A fan per action | `by_policy(P, path)` runs every candidate in the same worlds (put `by_scenario` outside). Do not duplicate the report per action. |
| What to learn first | EVPI rows are computed for `EU`, `CVaR`, and `MinimaxRegret` under the ranking's own criterion. Zero under `CVaR` can be real if the input never changes the worst tail. |
| Counting seats, tons, MWh | Declare `unit Seat;` or `unit MWh = 1000 * kWh;`. Operators convert between scales; signatures need `convert(x, kWh)`. Prices and exchange rates are sourced values (`fact(42.USD, "…") / 1.MWh`), never units. |
| Prior is not conjugate | `update` accepts any law matching the likelihood. Beta/Bernoulli, Gamma/Poisson, Normal/Normal, and Categorical priors stay exact; other pairs run via simulation. |

For theory changes, check the [eight analytical games](../../tests/decision-theory/) and [composed models](../../tests/corpus/). For compiler changes, find the owning crate in [invariants](../../docs/invariants.md) and follow the [workflow](../../docs/compiler-workflow.md): add a failing canary, run local tests, then verify native + WASM targets, JSON schemas, doc drift, and all fixtures.

## Interpreting evidence and proofs

- Use minimized replay only when the failure identity stays unchanged, and keep original campaign evidence intact alongside any shrunk trace.
- Keep `Research` (learnable uncertainty) and `Reflect` (preference thresholds) separate, and quote frontier brackets with their statistical uncertainty.
- Only call an impossibility "proved" when an exhaustive or certified backend reports complete support coverage; always state the scope and assumptions.
