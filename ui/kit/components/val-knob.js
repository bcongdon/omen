// Numbers inside prose: ones the model works out, and ones the reader may change where they stand.
import { html, useEffect, useLayoutEffect, useRef, useState } from '../runtime.js';
import { ask, useModel, useStore } from '../store.js';
import { chance, parse, shiftText, show, unitWord } from '../format.js';
import { Problem, Swatch, ticked } from './parts.js';

const RATIOS = ['win', 'tie', 'loss'];
/**
 * `<Val root="average" policy="Growth" stat="p50" />`, `<Val root="average" stat="best" />`,
 * `<Val root="average" policy="Growth" prob=${{ op: '>=', value: 5e5 }} />` or
 * `<Val root="average" delta=${['Growth', 'Cautious']} stat="win" />`.
 * The underline says what the number rests on. A click says exactly.
 */
export function Val({ root, policy, stratum, stat, prob, delta, format, showShift = true }) {
  const model = useModel(), store = useStore(), options = { policy, stratum }, name = stat ?? (delta ? 'mean' : 'p50');
  const [found, problems] = ask(model, () => {
    if (prob) return { value: model.prob(root, prob.op, prob.value, options), shift: store.edited && store.was ? drop(model.prob(root, prob.op, prob.value, options), model.prob(root, prob.op, prob.value, options, model.was)) : null, format: 'chance' };
    if (delta) { const d = model.delta(root, ...delta, { stratum }); return { value: d?.[name] ?? null, format: RATIOS.includes(name) ? 'chance' : format }; }
    return { value: model.stat(root, name, options), shift: model.shift(root, name, options), format: name === 'completed' || name === 'pending' ? 'chance' : format };
  });
  if (problems.length) return html`<span class="o-problem inline" role="alert" data-binding-error title=${problems.join(' ')}>${problems.map(ticked)}</span>`;
  if (!store.report) return html`<span class="o-val waiting" aria-hidden="true">·····</span>`;
  const { value, shift } = found, unit = model.outcomes(root, options)[0]?.unit, as = { unit, format: found.format };
  const text = found.format === 'chance' ? chance(value) : show(value, as), basis = model.provenance(root, options), small = shift == null || Math.abs(shift) < (found.format === 'chance' ? 0.005 : Math.abs(typeof value === 'number' ? value : 0) * 0.002 || 1e-12);
  const open = e => store.set({ popover: { box: e.currentTarget.getBoundingClientRect(), from: e.currentTarget, root, options, text, what: said({ model, root, name, prob, delta, policy, stratum, as }) } });
  return html`<span role="button" tabindex="0" class="o-val f-${(basis.dominantStanding ?? 'plain').toLowerCase()} ${basis.stale ? 'stale' : ''}" data-val=${name} onClick=${open} onKeyDown=${e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); open(e); } }} title="What this rests on">${text}${showShift && !small && html`<small class="o-shift">${shiftText(shift, { unit: typeof value === 'string' ? 'Date' : unit, format: found.format })}</small>`}</span>`;
}
const drop = (a, b) => a == null || b == null ? null : a - b;
function said({ model, root, name, prob, delta, policy, stratum, as }) {
  const who = [policy && model.label(policy), stratum && model.label(stratum)].filter(Boolean).join(', ');
  const what = prob ? `Chance of ${{ '>=': 'at least', '>': 'more than', '<=': 'at most', '<': 'less than', '==': 'exactly', '!=': 'anything but' }[prob.op]} ${show(prob.value, { ...as, format: undefined })}`
    : delta ? `${{ win: 'How often', tie: 'How often', loss: 'How often', mean: 'Average gap:', se: 'Error of the gap:' }[name]} ${model.label(delta[0])} ${{ win: 'beats', tie: 'ties', loss: 'loses to' }[name] ?? 'less'} ${model.label(delta[1])}`
      : { best: 'The best policy', mean: 'Average', p50: 'Median', se: 'Standard error', completed: 'Share finished', pending: 'Share still pending' }[name] ?? `${Number(name.slice(1))}th percentile`;
  return `${what}${who ? `, ${who}` : ''}`;
}

/** The card behind a number: its spread, its standing, what moves it, and two ways onward. */
export function Popover() {
  const store = useStore(), model = useModel(), at = store.popover, card = useRef(null), [asking, setAsking] = useState(false), [note, setNote] = useState(''), [spot, place] = useState(null);
  const close = (refocus = true) => { if (refocus) at?.from?.focus?.({ preventScroll: true }); store.set({ popover: null }); };
  useEffect(() => { setAsking(false); setNote(''); }, [at]);
  useLayoutEffect(() => {
    if (!at || !card.current) return;
    const { width, height } = card.current.getBoundingClientRect(), below = at.box.bottom + 8 + height < innerHeight;
    place({ left: Math.max(8, Math.min(innerWidth - width - 8, at.box.left - 12)), top: below ? at.box.bottom + 8 : Math.max(52, at.box.top - height - 8) });
  }, [at, asking]);
  useEffect(() => {
    if (!at) return;
    const key = e => { if (e.key === 'Escape') { e.stopPropagation(); close(); } }, out = e => { if (!card.current?.contains(e.target) && e.target.closest('.o-val') !== at.from) close(false); }, scroll = () => { if (Math.abs(at.from.getBoundingClientRect().top - at.box.top) > 60) close(false); };
    addEventListener('keydown', key, true); addEventListener('pointerdown', out); addEventListener('scroll', scroll, true);
    card.current?.focus({ preventScroll: true });
    return () => { removeEventListener('keydown', key, true); removeEventListener('pointerdown', out); removeEventListener('scroll', scroll, true); };
  }, [at]);
  if (!at) return null;
  const basis = model.provenance(at.root, at.options), rows = model.outcomes(at.root, at.options), o = rows.length === 1 ? rows[0] : null, options = { unit: o?.unit };
  const points = o?.quantiles.filter(q => !q.conditional) ?? [], levers = basis.topLevers.filter(l => l.action === 'Research' || l.flips.length);
  return html`<div class="o-card" ref=${card} role="dialog" aria-label="What this number rests on" tabindex="-1" style=${spot ? { left: `${spot.left}px`, top: `${spot.top}px` } : { visibility: 'hidden' }}>
    <header><span>${at.what}</span><b>${at.text}</b></header>
    ${points.length > 1 && html`<div class="o-points">${points.map(q => html`<span key=${q.p}><small>${q.p === 0.5 ? 'median' : `${q.p * 100}%`}</small>${q.pending ? 'pending' : show(q.value, { ...options, format: /USD/.test(o.unit) ? 'compact' : undefined, bare: true })}</span>`)}</div>`}
    <h5>Rests on</h5><p class="o-basis">${Object.entries(basis.counts).map(([kind, n]) => html`<span key=${kind}><${Swatch} kind=${kind} />${n} ${n > 1 ? { Guess: 'guesses', Preference: 'preferences', Calibrated: 'fits to data', Fact: 'facts' }[kind] : { Guess: 'guess', Preference: 'preference', Calibrated: 'fit to data', Fact: 'fact' }[kind]}</span>`)}${basis.stale && html`<span class="o-stale">! an old snapshot</span>`}</p>
    ${levers.length > 0 && html`<h5>Matters most</h5><ul>${levers.map(l => html`<li key=${l.source}><${Swatch} kind=${l.kind} /><span>${l.label}</span><small>${l.flips.length ? `flips near ${show(l.flips[0].at, { unit: l.knob?.unit, format: !l.knob?.unit && l.knob?.max <= 1 ? 'percent' : undefined })}` : `knowing it is worth ${show(l.evpi, { unit: l.unit })}`}</small></li>`)}</ul>`}
    ${asking ? html`<form onSubmit=${e => { e.preventDefault(); if (note.trim()) store.addNote({ target: at.root, about: `${at.what}: ${at.text}`, text: note.trim() }); }}>
        <textarea autofocus rows="3" ref=${el => el?.focus()} value=${note} onInput=${e => setNote(e.target.value)} placeholder="What should the agent look at?" aria-label="Your note"
          onKeyDown=${e => { if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) e.currentTarget.form.requestSubmit(); }}></textarea><button class="solid">Add note</button></form>`
      : html`<footer>${store.driver.trace && html`<button onClick=${() => { const root = at.root; close(false); store.driver.trace(root, null); }}>Trace in X-Ray →</button>`}<button onClick=${() => setAsking(true)}>Ask agent about this</button></footer>`}
  </div>`;
}

/** `<Knob name="tax_rate" format="percent" />`: a number in a sentence that can be dragged sideways, typed over or stepped with the arrow keys. */
export function Knob({ name, format, min, max, step }) {
  const store = useStore(), model = useModel(), [knob, problems] = ask(model, () => model.knob(name)), [typing, setTyping] = useState(false), grip = useRef(null);
  if (!knob) return html`<${Problem} what="Knob" problems=${problems} />`;
  const options = { unit: knob.unit, format: format ?? (!knob.unit && knob.max <= 1 ? 'percent' : undefined) }, values = [knob.value].flat(), text = values.map((v, i) => show(v, { ...options, bare: i < values.length - 1 })).join('–');
  // Two ends or several weights need a control of their own. Point at it.
  if (knob.type !== 'scalar') return html`<button class="o-knob" title=${knob.note} onClick=${() => pulse(knob.ref)}>${knob.type === 'simplex' ? knob.value.map(w => `${Math.round(w * 100)}%`).join(' / ') : text}</button>`;
  const lo = min ?? knob.min, hi = max ?? knob.max, by = step ?? knob.step, put = (v, commit) => store.setKnob(knob.ref, Number((Math.round(Math.max(lo, Math.min(hi, v)) / by) * by).toPrecision(8)), { commit });
  if (typing) return html`<input class="o-knob typing" style=${{ width: `${text.length + 2}ch` }} aria-label=${knob.note} value=${show(knob.value, { ...options, bare: true })} ref=${el => { if (el && !el.dataset.met) { el.dataset.met = ''; el.focus(); el.select(); } }}
    onBlur=${() => setTyping(false)} onKeyDown=${e => { if (e.key === 'Enter') { const v = parse(e.target.value, options); if (Number.isFinite(v)) store.setKnob(knob.ref, v); setTyping(false); } else if (e.key === 'Escape') setTyping(false); }} />`;
  return html`<span class="o-knob ${knob.edited ? 'edited' : ''}" role="slider" tabindex="0" aria-label=${knob.note} aria-valuemin=${lo} aria-valuemax=${hi} aria-valuenow=${knob.value} aria-valuetext=${text} title="${knob.note}. Drag, or click to type."
    onPointerDown=${e => { grip.current = { x: e.clientX, from: knob.value, moved: false }; e.currentTarget.setPointerCapture(e.pointerId); }}
    onPointerMove=${e => { const g = grip.current; if (!g) return; const d = e.clientX - g.x; if (Math.abs(d) > 3) g.moved = true; if (g.moved) put(g.from + d / 240 * (hi - lo), false); }}
    onPointerUp=${e => { const g = grip.current; grip.current = null; if (g?.moved) put(g.from + (e.clientX - g.x) / 240 * (hi - lo), true); else setTyping(true); }} onPointerCancel=${() => { grip.current = null; }}
    onKeyDown=${e => { const d = { ArrowLeft: -1, ArrowDown: -1, ArrowRight: 1, ArrowUp: 1 }[e.key]; if (d) { e.preventDefault(); put(knob.value + d * by, true); } else if (e.key === 'Enter') { e.preventDefault(); setTyping(true); } }}>${text}</span>`;
}

/** Brings a control into view and lights it for a moment. Says whether there was one. */
export function pulse(ref) {
  const el = document.getElementById(`knob-${ref}`);
  if (!el) return false;
  for (let d = el.closest('details:not([open])'); d; d = d.parentElement.closest('details:not([open])')) d.open = true;
  el.scrollIntoView({ block: 'center', behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
  el.classList.remove('pulse'); void el.offsetWidth; el.classList.add('pulse');
  el.querySelector('input[type=range], [role=slider]')?.focus({ preventScroll: true });
  return true;
}
export { unitWord };
