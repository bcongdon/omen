# Omen model explorer

A static page that runs `omen-wasm` in Web Workers. There is no server and no dependency.

```sh
./build.sh                                  # wasm + bundled models
python3 -m http.server -b 127.0.0.1 8000    # from ui/
```

It must be served over HTTP. Modules, workers and `fetch` do not work from `file://`.

| File | Owns |
|---|---|
| `js/worker.js` | one engine instance behind `alloc` / `invoke` / `free` |
| `js/engine.js` | lanes of workers; a newer request replaces the worker still busy with an old one |
| `js/source.js` | text scans: highlighting, slider literals, lifted reports, UTF-8 offsets |
| `js/layout.js`, `js/dag.js` | layered layout, and the pan/zoom graph with ancestry tracing |
| `js/report.js` | dashboard panels, as functions of a `RunReport` |
| `js/editor.js`, `js/guide.js`, `js/app.js` | editor, guide cards, state and wiring |

**Lifted reports.** The litmus files hold checks and no reports, so `run` and `xray` refuse them.
For such a file the explorer copies each `under(...)` or `compare_actions(...)` out of its checks into a
`report`, appended after the author's text so byte offsets still hold. The page says so and shows the
lines. `check` and `test` always get the source as written.

**Drafts.** A run first asks for 250 worlds, then the chosen count. Dragging a slider shows drafts and
labels them.

**Edge weight.** Width grows with the edge's explained variance over its target's variance. Edges the
engine leaves unweighted keep their plain style.

`PLAYWRIGHT=/path/to/playwright-core node test/verify.mjs [screenshot-dir]` drives every bundled model in
headless Chrome.
