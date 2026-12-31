# Omen model explorer

A static page that runs `omen-wasm` in Web Workers. There is no server, and nothing to install.
Each model opens as a **Brief**, a page to read and play with. **X-Ray** is the workbench: source, graph, tests. Both hold the same edits, settings and data.

```sh
./build.sh                                  # wasm + bundled models
python3 -m http.server -b 127.0.0.1 8000    # from ui/
```

`#name` opens a bundled model, and no name opens `party_tent`. Every model in `examples/`, `tests/corpus/` and `tests/decision-theory/` is bundled.

It must be served over HTTP. Modules, workers and `fetch` do not work from `file://`.

| File | Owns |
|---|---|
| `js/worker.js` | one engine instance behind `alloc` / `invoke` / `free` |
| `js/engine.js` | lanes of workers; a newer request replaces the worker still busy with an old one |
| `js/source.js` | text scans: highlighting, slider literals, lifted reports, UTF-8 offsets |
| `js/layout.js`, `js/dag.js` | layered layout, and the pan/zoom graph with ancestry tracing |
| `js/report.js` | dashboard panels, as functions of a `RunReport` |
| `js/trajectory.js` | fan charts with sample worlds, for a quantity over time |
| `js/scale.js` | grouping, axis placement and ticks shared by the two above |
| `js/editor.js`, `js/guide.js`, `js/app.js` | editor, guide cards, state and wiring |
| `kit/omen-ui.js`, `kit/components/` | what a model page is made of |
| `kit/runner.js`, `kit/store.js`, `kit/query.js` | runs for a page, its state, and the `model` a page asks |
| `kit/state.js`, `kit/diff.js` | the state in a link, and the text a reader sends back |
| `page.html`, `serve.mjs` | one page on its own, and a local preview with reload and feedback |
| `vendor/` | Preact and htm, as published |
| `icon.svg` | the sailboat, in the tab and beside the title |

**Model pages.** `name.view.js` beside `name.omn` is the page for that model. Without one the Brief is made from the reports.
`skills/omen/SKILL.md` says how to write one, and `examples/` has four. `node serve.mjs ../examples/used_van.view.js` previews one.
A link holds the reader's edits, thresholds and settings after the `#`, so they never reach a server, and never holds data files.
A page runs 250 worlds at once, then all of them, then the sweeps that find flip points.

**Lifted reports.** `run` and `xray` refuse a file that holds checks and no report. For such a file the explorer copies each `under(...)` or `compare_actions(...)` out of its checks into a
`report`, appended after the author's text so byte offsets still hold. The page says so and shows the
lines. `check` and `test` always get the source as written.

**Drafts.** A run first asks for 250 worlds, then the chosen count. Dragging a slider shows drafts and
labels them. A draft sets `noSweeps`, because a sweep reruns the model at every point it tries. Flip points
come back with the full run. A slider inside an open node stays where it is until then, so the text above it
is that of the last full run while it moves.

**Edge weight.** Width grows with the edge's explained variance over its target's variance. Edges the
engine leaves unweighted keep their plain style.

**Data files.** "Data files" takes what `omen run --data` takes: JSON snapshot arrays and `.csv` or `.tsv`
tables, several at once. A table finds its hook by its file name, or because the model reads only one. There
is no `Hook=` choice here, so rename the file. A single JSON file's own text goes to the engine, which still
catches repeated keys and names the line. Runs, drafts and the weighted X-ray use
the files; checks and the static X-ray never do, and tests only when asked. Each model keeps its own files
until the page is reloaded. The engine refuses entries for hooks the model never reads, unless "Allow extra data
hooks" is on, which is `--allow-unused-data`.

**Sliders** move a plain number, `14.Days`, or `200.USD / 1.Seat`, where only the 200 changes. Other
expressions get none, including `1/3.USD`, which means one over three dollars.

**Leverage.** Uncertain inputs show the value of knowing them, or the engine's reason for giving none. Constants
show how their sweep ended and the range that ran. "No flip" covers that range only.

**Fan charts.** Outcomes draws a fan chart for each item of `report.trajectories`, which the engine fills for
a report of `(Date, number)` or `(Int, number)` pairs. "Endowment over six years" and "Software company
runway" have some. `by_policy(P, …)` gives one fan per action, and world 7 is the same world in all of them. The shape:

```json
{
  "root": "reservoir.level", "stratum": ["reservoir.Rain=Dry"], "policy": "Hold", "unit": "Number",
  "steps": [{ "at": "2030-01-01", "p05": 41, "p25": 47, "p50": 50, "p75": 54, "p95": 60, "mean": 50.2, "pending": 0 }],
  "paths": [{ "world": 0, "values": [51.3] }]
}
```

`root`, `stratum`, `policy` and `unit` mean what they do in an outcome. The engine leaves `policy` null for
now, and the page is ready for either. `at` is an ISO date or a number. `values` has one entry per step.
Null is a gap, for a quantile hidden by pending worlds or a world with no value yet. `world` must be the
same simulated world in every item, because pointing at one lights it in every panel.

`PLAYWRIGHT=/path/to/playwright-core node test/verify.mjs [screenshot-dir]` drives every bundled model in
headless Chrome, and `test/pages.mjs` does the same for model pages and `serve.mjs`. `ONLY=pattern` picks sessions by name. Sessions share the cores, so one that times the page runs alone, against a yardstick from the same browser. `test/fixture.mjs` supplies the trajectories.
