// The shape of an outcome: a smooth hill for what varies evenly, a stem for each value that repeats.
import { html, useMemo } from '../runtime.js';
import { useWidth } from '../store.js';
import { below, density, domain, lawOf, place, quantile } from '../dist.js';
import { stratumName } from '../query.js';
import { chance, show } from '../format.js';
import { area, Axis, axisTicks, Canvas, Dot, facets, Grid, hideTip, line, Refs, tell, tint, useAnswer } from './parts.js';

const HILL = 82, STEM = 74;

/**
 * `<Density root="average" refs=${[{ value: 5e5, label: 'Target' }]} shade=${{ below: 5e5 }} />`
 * `layout` is `ridge` (a row for each policy), `overlay` (all in one plot) or `violin`.
 */
export function Density({ root, policies, stratum, layout = 'ridge', refs = [], shade, showMean = false, showBaseline = true, format, height }) {
  const [rows, missing, model, store] = useAnswer('Density', m => m.outcomes(root, { stratum }).filter(o => !policies || policies.includes(o.policy)), 220);
  const [ref, width] = useWidth();
  const drawn = useMemo(() => rows && shapes(rows, store, showBaseline, refs, shade), [rows?.length && store.version, stratum, layout, JSON.stringify([refs, shade, policies])]);
  if (missing) return missing;
  if (!drawn?.series.length) return html`<div class="o-empty">${rows.length ? 'This report is not a number or a date, so it has no shape to draw.' : 'This run reported nothing here.'}</div>`;
  if (drawn.series[0].law.names) return html`<${Names} drawn=${drawn} model=${model} root=${root} />`;

  const { series, range, marks } = drawn, options = { unit: rows[0].unit, format }, at = v => (v - range[0]) / (range[1] - range[0]) * 100;
  const values = [...new Set(series.flatMap(s => s.law.atoms.map(a => a.x)))].sort((a, b) => a - b), spaced = values.every((v, i) => !i || at(v) - at(values[i - 1]) > 9);
  const only = series.every(s => s.law.stepped) && !series[0].law.dates && values.length <= 7 && spaced ? values : null;
  const dates = series[0].law.dates, plot = Math.max(200, width - (width > 560 && layout !== 'overlay' ? 252 : 0)), axis = axisTicks(range, dates, plot, options, only);
  const edge = shade && place(shade.below ?? shade.above), share = s => shade?.below != null ? below(s.law, edge, true) : 1 - below(s.law, edge, true);
  const hover = list => e => {
    const box = e.currentTarget.getBoundingClientRect(), v = range[0] + (e.clientX - box.left) / box.width * (range[1] - range[0]), near = list.flatMap(s => s.law.atoms).find(a => Math.abs(at(a.x) - at(v)) < 1.2);
    const x = near ? near.x : dates ? Math.round(v / 864e5) * 864e5 : v;
    tell(e, show(x, options), list.flatMap(s => {
      const own = s.law.atoms.find(a => a.x === x), name = list.length > 1 ? s.label : 'Below';
      return [own && [list.length > 1 ? `${s.label}, exactly` : 'Exactly this', chance(own.mass), s.color], [name, chance(below(s.law, x, true)), s.color], list.length === 1 && [s.outcome.pending ? 'Above or pending' : 'Above', chance(1 - below(s.law, x))]].filter(Boolean);
    }));
  };
  const picture = (list, tall) => html`<div class="o-plot" style=${{ height: `${tall}px` }} onPointerMove=${hover(list)} onPointerLeave=${hideTip}>
    <${Grid} marks=${axis} at=${at} />
    <${Canvas}>${list.map(s => html`<${Hill} key=${s.key} s=${s} at=${at} violin=${layout === 'violin'} shade=${shade} edge=${edge} />`)}<//>
    ${list.map(s => html`<${Stems} key=${s.key} s=${s} at=${at} marks=${marks} dim=${x => shade && !(shade.below != null ? x < edge : x >= edge)} />`)}
    ${list.map(s => html`<i class="o-median" style=${{ left: `${at(s.median)}%`, background: s.color }} hidden=${s.median == null || s.law.stepped}></i>${showMean && s.outcome.mean != null && html`<i class="o-mean" style=${{ left: `${at(s.outcome.mean)}%`, '--c': s.color }} title="Mean"></i>`}`)}
  </div>`;
  const stat = s => html`<span class="o-stat"><b>${s.median == null ? 'pending' : show(s.median, options)}</b><small>${shade ? `${chance(share(s))} ${shade.below != null ? 'below' : 'above'}` : 'median'}</small></span>`;
  const lines = refs.map(r => ({ at: place(r.value), label: r.label ?? show(r.value, options) }));
  const groups = facets(series, s => s.stratum), tall = height ?? (series.length > 4 ? 58 : 74);
  return html`<figure class="o-chart o-density ${layout}" ref=${ref} data-root=${root}>
    ${groups.map(([name, list]) => html`<div class="o-facet" key=${name}>
      ${name && html`<h4>${model.label(name)}</h4>`}
      ${layout === 'overlay' ? html`<div class="o-keys">${list.map(s => html`<span key=${s.key}><${Dot} color=${s.color} />${s.label} ${stat(s)}</span>`)}</div>${picture(list, height ?? 190)}`
        : list.map(s => html`<div class="o-row ${s.best ? 'best' : ''}" key=${s.key} data-policy=${s.outcome.policy}>
          <span class="o-who"><${Dot} color=${s.color} /><span>${s.label}</span>${s.best && html`<em>best</em>`}</span>${picture([s], tall)}${stat(s)}
        </div>`)}
    </div>`)}
    <div class="o-over"><${Refs} refs=${lines} at=${at} /></div>
    <div class="o-row o-foot"><${Axis} marks=${axis} at=${at} /></div>
    <${Legend} edited=${series.some(s => s.ghost)} mean=${showMean} stems=${series.some(s => s.law.atoms.length && !s.law.stepped)} clipped=${series.some(s => s.law.knots.at(-1).x > range[1] || s.law.knots[0].x < range[0])} median=${series.some(s => !s.law.stepped)} />
  </figure>`;
}

const Legend = ({ edited, mean, stems, clipped, median }) => (edited || mean || stems || clipped) && html`<figcaption class="o-legend">
  ${median && html`<span><i class="k-median"></i>median</span>`}${mean && html`<span><i class="k-mean"></i>mean</span>`}${stems && html`<span><i class="k-stem"></i>share landing on exactly one value</span>`}
  ${edited && html`<span><i class="k-was"></i>before your edits</span>`}${clipped && html`<span>The outermost 1% runs off the chart</span>`}</figcaption>`;

/** Everything the plots need, worked out once a run. */
function shapes(rows, store, ghosts, refs, shade) {
  const { model, base } = store, series = rows.map(outcome => {
    const law = lawOf(outcome), old = ghosts && store.edited ? base?.outcomes.find(o => o.root === outcome.root && o.policy === outcome.policy && o.stratum.join() === outcome.stratum.join()) : null;
    const best = model.rankings(outcome.root, { stratum: stratumName(outcome) || undefined }).some(r => r.best.includes(outcome.policy) && (r.stratum.length || !outcome.stratum.length));
    return { key: `${outcome.stratum}|${outcome.policy}`, outcome, law, stratum: stratumName(outcome), label: outcome.policy == null ? model.label(outcome.root.split('.').pop()) : model.label(outcome.policy), color: tint(model, outcome.root, outcome.policy), best, median: law && !law.names ? quantile(law, 0.5) : null, ghost: old && JSON.stringify(old.distribution) !== JSON.stringify(outcome.distribution) ? lawOf(old) : null };
  }).filter(s => s.law);
  if (!series.length || series[0].law.names) return { series };
  const range = domain(series.flatMap(s => [s.law, s.ghost].filter(l => l?.knots)), [...refs.map(r => place(r.value)), shade && place(shade.below ?? shade.above)]);
  for (const s of series) { s.hill = density(s.law, range); s.was = s.ghost?.knots ? density(s.ghost, range) : []; }
  // Areas compare within a scenario. Scenarios are never weighed against each other.
  for (const [, list] of Map.groupBy(series, s => s.stratum)) {
    const peak = Math.max(...list.flatMap(s => [...s.hill, ...s.was].map(p => p[1])), 0) || 1;
    for (const s of list) s.scale = HILL / peak;
  }
  return { series, range, marks: STEM / Math.max(0.4, ...series.flatMap(s => s.law.atoms.map(a => a.mass))) };
}

function Hill({ s, at, violin, shade, edge }) {
  const put = points => points.map(([x, y]) => [at(x), y * s.scale]), hill = put(s.hill), was = put(s.was);
  if (violin) {
    const both = points => points.length ? [...points.map(([x, y]) => [x, 50 + y / 2]), ...points.toReversed().map(([x, y]) => [x, 50 - y / 2])] : [];
    return html`<g style=${{ '--c': s.color }}><path class="fill" d="${line(both(hill))}Z" /><path class="edge" d="${line(both(hill))}Z" />${was.length > 0 && html`<path class="was" d="${line(both(was))}Z" />`}</g>`;
  }
  const part = shade ? hill.filter(([x]) => shade.below != null ? x <= at(edge) : x >= at(edge)) : [];
  return html`<g style=${{ '--c': s.color }}><path class="fill" d=${area(hill)} />${part.length > 1 && html`<path class="shade" d=${area(part)} />`}<path class="edge" d=${line(hill)} />${was.length > 0 && html`<path class="was" d=${line(was)} />`}</g>`;
}
const Stems = ({ s, at, marks, dim }) => html`${(s.ghost?.atoms ?? []).filter(a => !s.law.atoms.some(b => b.x === a.x && Math.abs(a.mass - b.mass) < 0.005)).map(a => html`<i key=${`was${a.x}`} class="o-stem was" style=${{ left: `${at(a.x)}%`, height: `${a.mass * marks}%` }}></i>`)}
  ${s.law.atoms.map(a => html`<i key=${a.x} class="o-stem ${dim(a.x) ? 'dim' : ''}" style=${{ left: `${at(a.x)}%`, height: `${a.mass * marks}%`, '--c': s.color }}>${named(s.law.atoms, at).has(a) && html`<b class=${at(a.x) > 94 ? 'inward' : ''}>${chance(a.mass)}</b>`}</i>`)}`;

/** The stems with room for a number: the tallest first, and none close beside one already named. */
function named(atoms, at) {
  const kept = new Set();
  for (const a of atoms.toSorted((a, b) => b.mass - a.mass)) if (![...kept].some(k => Math.abs(at(k.x) - at(a.x)) < 9)) kept.add(a);
  return kept;
}

/** An outcome with names for values has only shares. */
const Names = ({ drawn, model, root }) => html`<figure class="o-chart o-names" data-root=${root}>${drawn.series.map(s => html`<div class="o-facet" key=${s.key}>${(s.stratum || s.outcome.policy) && html`<h4>${[s.stratum, s.outcome.policy && s.label].filter(Boolean).join(' · ')}</h4>`}
  ${s.law.names.map(n => html`<div class="o-tally" key=${n.name}><span>${model.label(n.name)}</span><i><u style=${{ width: `${n.mass * 100}%`, background: s.color }}></u></i><b>${chance(n.mass)}</b></div>`)}</div>`)}</figure>`;
