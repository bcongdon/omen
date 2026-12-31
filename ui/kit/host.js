// Puts a page on screen and keeps it in step with its store.
import { html, render, useEffect, useReducer, useRef } from './runtime.js';
import { Context } from './store.js';
import { Bar, Broken, Complaints, ErrorBoundary, Notes, Refusal } from './components/page.js';
import { AutoBrief } from './components/auto-brief.js';
import { Popover } from './components/val-knob.js';

function App({ store }) {
  const [, redraw] = useReducer(n => n + 1, 0), drawn = useRef(null);
  // Something may have happened between the first drawing and this.
  useEffect(() => { redraw(); return store.watch(redraw); }, [store]);
  // While the workbench is on show the page waits as it was, and one never opened is not built at all.
  if (store.asleep) return drawn.current?.name === store.name ? drawn.current.page : null;
  const { View, broken, report, was, graph, knobs, draft, stale, status, ms, setKnob, setData, resetKnobs, openXray, addNote } = store, { model } = store;
  // A new object each time, so every reader of the context looks again.
  const page = html`<${Context.Provider} value=${{ store }}><${Bar} />
    <div class="o-body" data-status=${status}><${Refusal} />
    ${broken ? html`<${Broken} error=${broken} name=${store.name} />` : store.entry && html`<${ErrorBoundary} key=${store.name} mark=${store.version} name=${store.name}>
      ${View ? html`<${View} ...${{ model, report, baseline: store.base ?? was, xray: graph, knobs, draft, stale, status, ms, setKnob, setData, resetKnobs, openXray, addNote }} />` : html`<${AutoBrief} />`}<//>`}
    <${Complaints} /><${Notes} /></div><${Popover} /><//>`;
  drawn.current = { name: store.name, page };
  return page;
}
export function mount(node, store) { node.classList.add('brief'); render(html`<${App} store=${store} />`, node); }
