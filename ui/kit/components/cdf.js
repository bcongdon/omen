// The odds of reaching a value, with a line the reader can drag.
import { html, useEffect, useRef } from '../runtime.js';
import { usePinned, useWidth } from '../store.js';
import { below, domain, lawOf, place, prob } from '../dist.js';
import { stratumName } from '../query.js';
import { chance, isoDate, parse, show, shiftText } from '../format.js';
import { nice } from '../../js/source.js';
import { Axis, axisTicks, Canvas, Dot, Entry, facets, Grid, line, tint, useAnswer } from './parts.js';

/**
 * `<Cdf root="average" mode="exceedance" threshold=${target} onThresholdChange=${setTarget} thresholdLabel="Target" />`
 * Without `threshold` it keeps its own. The curve of a `By<H, T>` stops at the share that finished.
 */
export function Cdf({ root, policies, stratum, mode = 'exceedance', threshold, onThresholdChange, thresholdLabel, showBaseline = true, format, height = 210 }) {
  const [rows, missing, model, store] = useAnswer('Cdf', m => m.outcomes(root, { stratum }).filter(o => !policies || policies.includes(o.policy)), 260);
  const [ref, width] = useWidth(), laws = (rows ?? []).map(lawOf), dates = laws.some(l => l?.dates), start = useRef(null);
  // Until there is a run there is no middle to start from.
  if (start.current == null && laws.some(l => l?.knots?.length)) start.current = middle(laws.filter(l => l?.knots?.length), dates);
  const key = `at.${root}`, name = thresholdLabel ?? 'Threshold', [own, setOwn] = usePinned(threshold == null ? key : `held.${root}`, threshold ?? null, { label: name, root, format });
  const value = threshold ?? own ?? start.current, at0 = place(value);
  // A threshold the page holds in its own state still belongs in the link and the diff.
  const first = useRef(true);
  useEffect(() => {
    if (threshold == null) return;
    if (first.current && own != null && own !== threshold && onThresholdChange) onThresholdChange(own); else setOwn(threshold);
    first.current = false;
  }, [threshold]);
  if (missing) return missing;
  const series = rows.map((outcome, i) => ({ outcome, law: laws[i], stratum: stratumName(outcome), key: `${outcome.stratum}|${outcome.policy}`, label: outcome.policy == null ? 'All worlds' : model.label(outcome.policy), color: tint(model, root, outcome.policy), ghost: showBaseline && store.edited ? lawOf(store.base?.outcomes.find(o => o.root === outcome.root && o.policy === outcome.policy && o.stratum.join() === outcome.stratum.join())) : null })).filter(s => s.law?.knots?.length);
  if (!series.length) return html`<div class="o-empty">No world reached a value here, so there is no curve to draw.</div>`;

  const options = { unit: rows[0].unit, format }, over = mode === 'exceedance', range = domain(series.flatMap(s => [s.law, s.ghost].filter(l => l?.knots?.length)), [at0]);
  const at = v => (v - range[0]) / (range[1] - range[0]) * 100, step = dates ? 864e5 : nice((range[1] - range[0]) / 400);
  const move = v => { const x = Math.max(range[0], Math.min(range[1], v)), next = dates ? isoDate(Math.round(x / 864e5) * 864e5) : Number((Math.round(x / step) * step).toPrecision(10)); (threshold == null ? setOwn : onThresholdChange ?? setOwn)(next); };
  const odds = law => prob(law, over ? '>=' : '<=', value);
  const groups = facets(series, s => s.stratum), across = groups.length > 1 && width > 620 ? Math.min(3, groups.length) : 1, beside = groups.length === 1 && width > 560;
  const plot = beside ? width - 252 : width / across - 48, marks = axisTicks(range, dates, plot, options), pending = series.some(s => s.outcome.pending > 0);
  const short = pending && new Date(series.find(s => s.outcome.horizon)?.outcome.horizon).toLocaleDateString('en-US', { month: 'short', year: 'numeric', timeZone: 'UTC' });

  return html`<figure class="o-chart o-cdf ${beside ? 'beside' : ''}" ref=${ref} data-root=${root}>
    <div class="o-ask"><span>${thresholdLabel ? `${thresholdLabel}` : over ? 'Chance of at least' : 'Chance by'}</span>
      ${dates ? html`<input type="date" class="o-entry date" aria-label=${name} value=${isoDate(at0)} onChange=${e => e.target.value && move(Date.parse(e.target.value))} />` : html`<${Entry} value=${value} options=${options} parse=${parse} label=${name} onCommit=${move} />`}
      <small>drag the line, or type</small></div>
    <div class="o-facets" style=${{ '--across': across }}>${groups.map(([group, list], g) => html`<div class="o-facet" key=${group}>
      ${group && html`<h4>${model.label(group)}</h4>`}
      <div class="o-pair">
        <div class="o-frame">
          <${Plot} ...${{ list, height, range, at, marks, over, at0, step, dates, move, name, options, odds, pending }} />
          <${Axis} marks=${marks} at=${at} />
        </div>
        <div class="o-odds">${list.map(s => { const now = odds(s.law), was = s.ghost && prob(s.ghost, over ? '>=' : '<=', value), by = was == null ? 0 : now - was;
          return html`<div key=${s.key} data-policy=${s.outcome.policy}><span class="o-who"><${Dot} color=${s.color} /><span>${s.label}</span></span><b>${chance(now)}</b>
            <i class="o-meter"><u style=${{ width: `${now * 100}%`, background: s.color }}></u></i>
            ${Math.abs(by) >= 0.005 && html`<small class="o-shift">${shiftText(by, { format: 'chance' })}</small>`}
            ${s.outcome.pending > 0 && html`<small>${chance(s.outcome.pending)} not by ${short}</small>`}</div>`; })}</div>
      </div></div>`)}</div>
    ${(pending || series.some(s => s.ghost)) && html`<figcaption class="o-legend">${pending && html`<span><i class="k-hatch"></i>still pending when the model stops</span>`}${series.some(s => s.ghost) && html`<span><i class="k-was"></i>before your edits</span>`}</figcaption>`}
  </figure>`;
}

function middle(laws, dates) {
  const [lo, hi] = domain(laws), v = lo + (hi - lo) * 0.5, step = nice((hi - lo) / 20);
  return dates ? isoDate(Math.round(v / 864e5) * 864e5) : Math.round(v / step) * step;
}

/** The corners of a curve, as percentages. A value that repeats makes an upright step. */
function corners(law, at, over) {
  const out = [[Math.min(0, at(law.knots[0].x)), 0]];
  for (const k of law.knots) { if (law.stepped || k.mass) out.push([at(k.x), k.lo]); out.push([at(k.x), k.hi]); }
  out.push([Math.max(100, out.at(-1)[0]), law.completed]);
  return out.map(([x, y]) => [Math.max(-2, Math.min(102, x)), (over ? 1 - y : y) * 100]);
}

function Plot({ list, height, range, at, marks, over, at0, step, dates, move, name, options, odds, pending }) {
  const held = useRef(false), read = e => { const box = e.currentTarget.getBoundingClientRect(); move(range[0] + (e.clientX - box.left) / box.width * (range[1] - range[0])); };
  const press = e => {
    const by = { ArrowLeft: -1, ArrowDown: -1, ArrowRight: 1, ArrowUp: 1, PageDown: -10, PageUp: 10 }[e.key];
    if (by) { e.preventDefault(); move(at0 + by * (dates ? 7 * 864e5 : step * 2)); }
  };
  const most = Math.max(...list.map(s => s.law.completed)), said = list.map(s => `${s.label} ${chance(odds(s.law))}`).join(', ');
  return html`<div class="o-plot drag" style=${{ height: `${height}px` }} role="slider" tabindex="0" aria-label=${name} aria-valuemin=${range[0]} aria-valuemax=${range[1]} aria-valuenow=${at0} aria-valuetext="${show(dates ? isoDate(at0) : at0, options)}: ${said}"
    onKeyDown=${press} onPointerDown=${e => { held.current = true; e.currentTarget.setPointerCapture(e.pointerId); read(e); }} onPointerMove=${e => held.current && read(e)} onPointerUp=${() => { held.current = false; }} onPointerCancel=${() => { held.current = false; }}>
    <div class="o-yaxis" aria-hidden="true">${[1, 0.75, 0.5, 0.25, 0].map(p => html`<span style=${{ top: `${(1 - p) * 100}%` }}>${p * 100}%</span>`)}</div>
    ${[0.25, 0.5, 0.75].map(p => html`<i class="o-rule" style=${{ top: `${p * 100}%` }}></i>`)}<${Grid} marks=${marks} at=${at} />
    ${pending && most < 0.995 && html`<i class="o-hatch" style=${{ [over ? 'bottom' : 'top']: 0, height: `${(1 - most) * 100}%` }}></i>`}
    <${Canvas}>${list.map(s => html`<g key=${s.key} style=${{ '--c': s.color }}>${s.ghost?.knots?.length && html`<path class="was" d=${line(corners(s.ghost, at, over))} />`}<path class="edge" d=${line(corners(s.law, at, over))} /></g>`)}<//>
    <div class="o-cursor" style=${{ left: `${at(at0)}%` }}><i></i></div>
    ${list.map(s => html`<i key=${s.key} class="o-point" style=${{ left: `${at(at0)}%`, top: `${(1 - odds(s.law)) * 100}%`, background: s.color }}></i>`)}
  </div>`;
}
export { below };
