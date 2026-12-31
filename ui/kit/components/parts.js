// Small pieces the charts share.
import { html, useRef, useState } from '../runtime.js';
import { ask, useModel, useStore } from '../store.js';
import { ticks, timeTicks, years } from '../../js/scale.js';
import { h, hideTip, tipAt } from '../../js/dom.js';
import { chance, show, tick } from '../format.js';

export const GLYPH = { Fact: '■', Calibrated: '◆', Guess: '?', Preference: '♥', Scenario: '⑂', Chance: '⚄' };
export const Swatch = ({ kind }) => html`<i class="o-swatch f-${kind.toLowerCase()}" title=${kind} aria-label=${kind}>${GLYPH[kind] ?? '·'}</i>`;

/** A mistake in the page, said where it happened. */
export const Problem = ({ what, problems }) => html`<div class="o-problem" role="alert" data-binding-error>
  <b>${what} has nothing to show</b>${problems.map(p => html`<p>${ticked(p)}</p>`)}
</div>`;
export const ticked = text => text.split(/(`[^`]+`)/).map(p => p.startsWith('`') && p.length > 1 ? html`<code>${p.slice(1, -1)}</code>` : p);

export const Skeleton = ({ height = 180 }) => html`<div class="o-skeleton" style=${{ height: `${height}px` }} aria-hidden="true"></div>`;

/** Asks a question for a component. Gives its answer, or what to draw instead of one. */
export function useAnswer(what, question, height) {
  const model = useModel(), store = useStore(), [answer, problems] = ask(model, () => question(model));
  const missing = problems.length ? html`<${Problem} what=${what} problems=${problems} />` : !store.report ? html`<${Skeleton} height=${height} />` : null;
  return [answer, missing, model, store];
}

/** With more policies than colours, the best four of the first full run get one, and keep it whatever happens to them. */
function leaders(model, root) {
  if (model.hues.names) return model.hues.names;
  const [id] = ask(model, () => model.id(root)), ranking = model.report?.rankings.find(r => r.root === id);
  if (!ranking) return [];
  const sign = /^MinimaxRegret/.test(ranking.rule) ? -1 : 1, names = ranking.scores.toSorted((a, b) => sign * ((b.score ?? -Infinity) - (a.score ?? -Infinity))).slice(0, 4).map(s => s.policy);
  if (!model.draft) model.hues.names = names;
  return names;
}
/** The colour of a policy, by its place in the model and never by its rank. */
export function tint(model, root, policy) {
  let i = 0;
  if (policy != null) { const [names] = ask(model, () => model.policies(root)); i = (names.length > 4 ? leaders(model, root) : names).indexOf(policy); }
  return `var(--p${i < 0 || i > 3 ? 'x' : i + 1})`;
}
export const Dot = ({ color }) => html`<i class="o-dot" style=${{ background: color }}></i>`;

/** Marks and gridlines of a horizontal axis. `at` turns a value into a percentage. */
export function axisTicks([lo, hi], dates, width, options, only) {
  if (only) return only.map(v => [v, tick(v, options)]);
  const most = Math.max(2, Math.floor(width / (dates ? 92 : 78)));
  if (dates || years(Math.ceil(lo), Math.floor(hi)) && !options.unit && !options.format) return timeTicks(Math.ceil(lo), Math.floor(hi), dates, most);
  return ticks(lo, hi, most).map(v => [v, tick(v, options)]);
}
export const Axis = ({ marks, at, title }) => html`<div class="o-axis" aria-hidden="true">${marks.map(([v, text]) => html`<span key=${v} style=${{ left: `${at(v)}%` }}>${text}</span>`)}${title && html`<em>${title}</em>`}</div>`;
export const Grid = ({ marks, at }) => marks.map(([v]) => html`<i key=${v} class="o-grid" style=${{ left: `${at(v)}%` }}></i>`);

/** Upright lines with a name at their top, turned inward near an edge. */
export const Refs = ({ refs, at }) => refs.filter(r => r.at != null && at(r.at) >= -0.5 && at(r.at) <= 100.5).map(r => html`<div key=${r.label} class="o-ref ${at(r.at) > 72 ? 'inward' : ''}" style=${{ left: `${at(r.at)}%` }}><span>${r.label}</span></div>`);

/** Text beside the pointer, from `[name, value, colour]` rows. */
export function tell(e, title, rows) {
  tipAt([h('b', null, title), ...rows.map(([name, value, color]) => h('div.pair', null, h('span', null, color && h('i.o-dot', { style: `background:${color}` }), name), h('b', null, value)))], e.clientX, e.clientY);
}
export { hideTip };

const W = 1000, H = 100;
export const line = points => points.length ? `M${points.map(([x, y]) => `${(x * W / 100).toFixed(1)},${(H - y).toFixed(2)}`).join('L')}` : '';
export const area = (points, floor = 0) => points.length ? `${line(points)}L${(points.at(-1)[0] * W / 100).toFixed(1)},${H - floor}L${(points[0][0] * W / 100).toFixed(1)},${H - floor}Z` : '';
export const Canvas = ({ children, ...rest }) => html`<svg class="o-canvas" viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" aria-hidden="true" ...${rest}>${children}</svg>`;

/** A box that reads as text until it is used, and takes what people type: `$1.2M`, `35%`, `6k`. */
export function Entry({ value, options, label, onCommit, parse, width }) {
  const [text, set] = useState(null), box = useRef(null);
  const settle = () => { if (text == null) return; const next = parse(text, options); set(null); if (Number.isFinite(next)) onCommit(next); };
  const shown = show(value, { ...options, bare: true });
  return html`<input ref=${box} class="o-entry" type="text" inputmode="text" aria-label=${label} style=${{ width: `${width ?? Math.max(4, (text ?? shown).length + 1.5)}ch` }} value=${text ?? shown}
    onFocus=${e => e.target.select()} onInput=${e => set(e.target.value)} onBlur=${settle}
    onKeyDown=${e => { if (e.key === 'Enter') { settle(); box.current.blur(); } else if (e.key === 'Escape') { set(null); requestAnimationFrame(() => box.current.blur()); } }} />`;
}
/** Splits rows by scenario, in the model's order. */
export const facets = (rows, name) => [...Map.groupBy(rows, name)];
export { chance };
