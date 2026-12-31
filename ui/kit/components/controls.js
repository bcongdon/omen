// What a reader can move: one number, a range, weights that share a whole, and which scenario to look at.
import { html, useRef } from '../runtime.js';
import { ask, useModel, useStore } from '../store.js';
import { normalize } from '../knobs.js';
import { parse, show, tick, unitWord } from '../format.js';
import { Entry, Problem, Swatch } from './parts.js';

/** The assumption, its label and how to write it, or a note on what is wrong. */
function useKnob(ref, label, format, what) {
  const store = useStore(), model = useModel(), [knob, problems] = ask(model, () => model.knob(ref));
  if (!knob) return { problem: html`<${Problem} what=${what} problems=${problems} />` };
  if (label) store.named[`knob:${knob.ref}`] = label;
  const options = { unit: knob.unit, format: format ?? (!knob.unit && knob.max <= 1 && knob.type !== 'simplex' ? 'percent' : undefined) };
  return { store, model, knob, options, label: label ?? model.labelOf(knob) };
}
const bare = text => text.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, ' ').trim();
/** What a control moves, in a line under its name: the page's words or else the model's, unless the name already is those. */
function About({ own, hint }) {
  const note = own.knob.note ?? '', text = hint ?? (bare(note) === bare(own.label) ? '' : note.replace(/^./, c => c.toUpperCase()));
  return text && html`<p class="o-hint about">${text}</p>`;
}

/**
 * `<Slider knob="tax_rate" label="Tax on withdrawal" format="percent" />`
 * One thumb for a number, two for the ends of a `uniform` or `lognormal90`. Shows where the model put it and,
 * after a full run, where moving it would change a choice. `hint` says what it is, in a line. Without one the note
 * in the source does, and `hint=""` leaves the line out.
 */
export function Slider({ knob: ref, label, min, max, step, format, showFlips = true, root, hint }) {
  const own = useKnob(ref, label, format, 'Slider');
  if (own.problem) return own.problem;
  const { store, model, knob, options } = own, pair = knob.type === 'range', values = [knob.value].flat(), base = [knob.baseline].flat();
  if (knob.type === 'simplex') return html`<${Simplex} ...${{ knob: ref, label, hint }} />`;
  const lo = Math.min(min ?? knob.min, ...values), hi = Math.max(max ?? knob.max, ...values), by = step ?? knob.step, at = v => Math.max(0, Math.min(1, (v - lo) / (hi - lo))) * 100;
  const change = i => (v, commit) => { const next = Math.max(lo, Math.min(hi, v)); store.setKnob(knob.ref, pair ? values.with(i, i ? Math.max(next, values[0] + by) : Math.min(next, values[1] - by)) : next, { commit }); };
  const flips = showFlips && !pair ? (root ? model.flips(knob, root) : knob.flips).filter(f => f.near && f.hi >= lo && f.lo <= hi) : [], word = unitWord(knob.unit), ranked = new Set(model.report?.rankings.map(r => r.root)).size;
  const thumb = i => html`<input key=${i} type="range" class="o-thumb" min=${lo} max=${hi} step=${by} value=${values[i]} aria-label="${own.label}${pair ? i ? ', upper end' : ', lower end' : ''}" aria-valuetext=${show(values[i], options)}
    onInput=${e => change(i)(e.target.valueAsNumber, false)} onChange=${e => change(i)(e.target.valueAsNumber, true)} />`;
  return html`<div class="o-slider ${knob.edited ? 'edited' : ''}" data-knob=${knob.ref} id="knob-${knob.ref}">
    <div class="o-top"><${Swatch} kind=${knob.kind} /><label title=${knob.note}>${own.label}</label>
      <span class="o-value">${values.map((v, i) => html`${i > 0 && html`<span class="o-dash">–</span>`}<${Entry} key=${i} value=${v} options=${options} parse=${parse} label="${own.label}${pair ? i ? ', high' : ', low' : ''}, value" onCommit=${n => change(i)(n, true)} />`)}${word && html`<small>${word}</small>`}</span></div>
    <${About} ...${{ own, hint }} />
    <div class="o-rail ${pair ? 'pair' : ''}">
      <i class="o-fill" style=${pair ? { left: `${at(values[0])}%`, right: `${100 - at(values[1])}%` } : { left: 0, right: `${100 - at(values[0])}%` }}></i>
      ${flips.map(f => html`<i key=${`${f.root}${f.lo}`} class="o-flip" style=${{ left: `${at(f.lo)}%`, width: `calc(${at(f.hi) - at(f.lo)}% + 3px)` }}></i>`)}
      ${knob.edited && base.map(v => html`<i class="o-base" style=${{ left: `${at(v)}%` }}></i>`)}
      ${values.map((_, i) => thumb(i))}</div>
    ${knob.edited && html`<p class="o-hint">was ${base.map(v => show(v, { ...options, bare: true })).join('–')} <button class="link" onClick=${() => store.setKnob(knob.ref, knob.baseline)}>undo</button></p>`}
    ${merge(flips).slice(0, 2).map(f => html`<p class="o-hint flip" key=${f.key}><i>⇄</i>${f.at > values[0] ? 'above' : 'below'} ${show(f.at, options)}: ${model.label(f.to)}${!root && ranked > 1 ? ` ${onReport(model, f.root)}` : ''}</p>`)}
  </div>`;
}
/** One line per flip, though several reports may share it. */
const merge = flips => [...Map.groupBy(flips, f => `${f.root}|${f.to}`)].map(([key, list]) => ({ ...list.toSorted((a, b) => Math.abs(a.at - a.value) - Math.abs(b.at - b.value))[0], key }));
/** "in a bad decade", or "on van" for a name that is no phrase. */
export const onReport = (model, id) => { const name = reportLabel(model, id); return /^(on|in|at|by|with|without|for) /i.test(name) ? name : `on ${name}`; };
export const reportLabel = (model, id) => { const name = id.split('.').pop(); return model.labels[name]?.toLowerCase() ?? name.replace(/_/g, ' '); };

/** `<Simplex knob="odds" labels=${['Soft', 'Base', 'Boom']} />`: drag a divider and the two shares beside it trade. */
export function Simplex({ knob: ref, labels = [], label, hint }) {
  const own = useKnob(ref, label, undefined, 'Simplex'), bar = useRef(null);
  if (own.problem) return own.problem;
  const { store, knob } = own, weights = knob.value;
  if (knob.type !== 'simplex') return html`<${Problem} what="Simplex" problems=${[`\`${ref}\` is one number, not a list of weights. Use a Slider.`]} />`;
  const edges = weights.slice(0, -1).map((_, i) => weights.slice(0, i + 1).reduce((a, b) => a + b, 0));
  const put = (i, edge, commit) => { const from = edges[i - 1] ?? 0, to = edges[i + 1] ?? 1, e = Math.round(Math.max(from, Math.min(to, edge)) * 100) / 100; store.setKnob(knob.ref, normalize(weights.map((w, k) => k === i ? e - from : k === i + 1 ? to - e : w)), { commit }); };
  const drag = i => ({
    onPointerDown: e => { e.currentTarget.setPointerCapture(e.pointerId); e.currentTarget.dataset.held = ''; },
    onPointerMove: e => { if (!('held' in e.currentTarget.dataset)) return; const box = bar.current.getBoundingClientRect(); put(i, (e.clientX - box.left) / box.width, false); },
    onPointerUp: e => { delete e.currentTarget.dataset.held; const box = bar.current.getBoundingClientRect(); put(i, (e.clientX - box.left) / box.width, true); },
    onKeyDown: e => { const by = { ArrowLeft: -0.01, ArrowDown: -0.01, ArrowRight: 0.01, ArrowUp: 0.01 }[e.key]; if (by) { e.preventDefault(); put(i, edges[i] + by, true); } },
  });
  return html`<div class="o-slider o-simplex ${knob.edited ? 'edited' : ''}" data-knob=${knob.ref} id="knob-${knob.ref}">
    <div class="o-top"><${Swatch} kind=${knob.kind} /><label title=${knob.note}>${own.label}</label></div>
    <${About} ...${{ own, hint }} />
    <div class="o-shares" ref=${bar}>${weights.map((w, i) => html`<span key=${i} class="o-share" style=${{ width: `${w * 100}%`, '--n': i / Math.max(1, weights.length - 1) }}>${w >= 0.11 && html`<b>${Math.round(w * 100)}%</b>`}</span>`)}
      ${edges.map((e, i) => html`<i key=${i} class="o-divider" role="slider" tabindex="0" aria-label="Between ${labels[i] ?? i + 1} and ${labels[i + 1] ?? i + 2}" aria-valuemin="0" aria-valuemax="100" aria-valuenow=${Math.round(e * 100)} aria-valuetext=${weights.map((w, k) => `${labels[k] ?? k + 1} ${Math.round(w * 100)}%`).join(', ')} style=${{ left: `${e * 100}%` }} ...${drag(i)}></i>`)}</div>
    <div class="o-names-row">${weights.map((w, i) => html`<span style=${{ width: `${Math.max(w * 100, 8)}%` }}>${labels[i] ?? `#${i + 1}`}${w < 0.11 && html` <b>${Math.round(w * 100)}%</b>`}</span>`)}</div>
    ${knob.edited && html`<p class="o-hint">was ${knob.baseline.map(w => `${Math.round(w * 1000) / 10}%`).join(', ')} <button class="link" onClick=${() => store.setKnob(knob.ref, knob.baseline)}>undo</button></p>`}
  </div>`;
}

/** `<ScenarioPick root="no_odds" value=${scenario} onChange=${setScenario} />`. Null means every scenario, side by side. */
export function ScenarioPick({ root, enum: axis, value, onChange, label = 'Scenario', all = 'All, side by side' }) {
  const model = useModel(), store = useStore(), rows = [...store.report?.outcomes ?? [], ...store.report?.trajectories ?? []];
  const [names, problems] = ask(model, () => {
    if (root) return model.strata(root);
    const found = [...new Set(rows.flatMap(o => o.stratum.filter(s => !axis || s.split('=')[0].split('.').pop() === axis).map(s => s.split('=').pop())))];
    return found.length || !store.report ? found : model.complain(`No report is split by \`${axis ?? 'a scenario'}\`.`) ?? [];
  });
  if (problems.length) return html`<${Problem} what="ScenarioPick" problems=${problems} />`;
  return html`<div class="o-pick" role="radiogroup" aria-label=${label}><span>${label}</span><div class="o-segments">${[null, ...names].map(n => html`<button key=${n} role="radio" aria-checked=${String((value ?? null) === n)} onClick=${() => onChange(n)}>${n == null ? all : model.label(n)}</button>`)}</div></div>`;
}
export { tick };
