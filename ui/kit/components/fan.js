// A quantity over time: the spread of all worlds, and a few whole ones.
import { html, useMemo, useState } from '../runtime.js';
import { useWidth } from '../store.js';
import { stratumName } from '../query.js';
import { trajectories } from '../../js/trajectory.js';
import { moment, ticks, timeTicks } from '../../js/scale.js';
import { chance, show, tick } from '../format.js';
import { Axis, Canvas, Dot, facets, hideTip, tell, tint, useAnswer } from './parts.js';

const W = 1000, H = 100;
/** Joins known points and leaves a gap where a value is missing. */
function path(points) {
  let out = '', pen = false;
  for (const [x, y] of points) { if (y == null) { pen = false; continue; } out += `${pen ? 'L' : 'M'}${x.toFixed(1)},${y.toFixed(2)}`; pen = true; }
  return out;
}
const band = (steps, lo, hi, x, y) => { const known = steps.filter(p => p[lo] != null && p[hi] != null); return known.length > 1 ? `${path([...known.map(p => [x(p.x), y(p[hi])]), ...known.toReversed().map(p => [x(p.x), y(p[lo])])])}Z` : ''; };

/**
 * `<Fan root="cash" refs=${[{ value: 0, label: 'Out of cash' }]} />` draws a panel for each policy and scenario, on one scale.
 * `roots` with `labels` puts several reports side by side instead. World 7 is the same world in every panel.
 */
export function Fan({ root, roots = [root], labels = [], policies, stratum, refs = [], paths = true, showBaseline = true, format, height = 170 }) {
  const [found, missing, model, store] = useAnswer('Fan', m => roots.map(r => m.trajectories(r, { stratum }).filter(t => !policies || policies.includes(t.policy))), 220);
  const [ref, width] = useWidth(), [aim, setAim] = useState(null), [pinned, pin] = useState(null);
  const drawn = useMemo(() => {
    const rows = found?.flatMap((list, r) => trajectories({ trajectories: list, outcomes: [] }).map(t => {
      const old = showBaseline && store.edited ? store.base?.trajectories.find(o => o.root === t.root && o.policy === t.policy && o.stratum.join() === t.stratum.join()) : null;
      return { ...t, was: old ? trajectories({ trajectories: [old], outcomes: [] })[0].steps : null, group: stratumName(t), color: tint(model, roots[r], t.policy), label: labels[r] ?? (t.policy == null ? model.label(roots[r]) : model.label(t.policy)), worlds: new Map(t.paths.map(p => [p.world, p.values])) };
    }));
    if (!rows?.length) return null;
    const xs = rows.flatMap(t => t.steps.map(p => p.x)), ends = [...refs.map(r => r.value)];
    for (const t of rows) { for (const p of t.steps) ends.push(p.p05, p.p95, p.p50); if (paths) for (const w of t.worlds.values()) ends.push(...w); for (const p of t.was ?? []) ends.push(p.p50); }
    const known = ends.filter(v => v != null), [a, b] = known.reduce(([lo, hi], v) => [Math.min(lo, v), Math.max(hi, v)], [Infinity, -Infinity]), pad = (b - a || Math.abs(b) || 1) * 0.04;
    return { rows, x0: Math.min(...xs), x1: Math.max(...xs), y0: a - pad, y1: b + pad };
  }, [store.version, stratum, paths, JSON.stringify([refs, roots, policies])]);
  if (missing) return missing;
  if (!drawn) return html`<div class="o-empty">\`${roots.join(', ')}\` has no values over time. Report a list of (date, number) pairs for a fan.</div>`;

  const { rows, x0, x1, y0, y1 } = drawn, options = { unit: rows[0].unit, format }, dates = rows[0].dates, x = v => (v - x0) / (x1 - x0 || 1) * W, y = v => H - (v - y0) / (y1 - y0) * H;
  const groups = facets(rows, t => t.group), most = Math.max(...groups.map(g => g[1].length)), across = width < 520 ? 1 : Math.min(3, most), one = (width - 52) / across, levels = ticks(y0, y1, 4).map(v => [v, tick(v, options)]);
  const world = aim?.world ?? pinned, waiting = rows.some(t => t.steps.some(p => p.pending > 0));
  const point = t => e => {
    const box = e.currentTarget.getBoundingClientRect(), when = x0 + (e.clientX - box.left) / box.width * (x1 - x0), i = t.steps.reduce((best, p, k) => Math.abs(p.x - when) < Math.abs(t.steps[best].x - when) ? k : best, 0), p = t.steps[i];
    let near = null, gap = 10;
    if (paths) for (const [id, values] of t.worlds) if (values[i] != null) { const off = Math.abs(y(values[i]) / H * box.height - (e.clientY - box.top)); if (off < gap) { gap = off; near = id; } }
    setAim({ x: p.x, world: near });
    const seen = near ?? pinned, value = v => show(v, options);
    tell(e, `${moment(p.x, dates, x0, x1)}`, [[`${t.label}, median`, value(p.p50), t.color], ['Middle half', p.p25 == null || p.p75 == null ? '–' : `${value(p.p25)} to ${value(p.p75)}`], ['5th to 95th', p.p05 == null || p.p95 == null ? '–' : `${value(p.p05)} to ${value(p.p95)}`], ...p.pending > 0 ? [['Still pending', chance(p.pending)]] : [], ...t.worlds.has(seen) ? [[`World ${seen}`, value(t.worlds.get(seen)[i])]] : []]);
  };
  return html`<figure class="o-chart o-fan" ref=${ref} data-root=${roots.join(' ')}>
    ${groups.map(([group, list], g) => html`<div class="o-facet" key=${group}>
      ${group && html`<h4>${model.label(group)}</h4>`}
      <div class="o-facets" style=${{ '--across': across }}>${list.map((t, n) => html`<div class="o-frame ${n % across ? 'after' : ''}" key=${`${t.root}|${t.policy}`} data-policy=${t.policy}>
        <div class="o-title"><${Dot} color=${t.color} />${t.label}<small>ends at <b>${show(t.steps.at(-1).p50, options)}</b></small></div>
        <div class="o-plot" style=${{ height: `${height}px` }} onPointerMove=${point(t)} onPointerLeave=${() => { setAim(null); hideTip(); }} onClick=${() => pin(aim?.world === pinned ? null : aim?.world ?? null)}>
          <div class="o-yaxis" aria-hidden="true">${levels.map(([v, text]) => html`<span style=${{ top: `${y(v)}%` }}>${text}</span>`)}</div>
          ${levels.map(([v]) => html`<i class="o-rule" style=${{ top: `${y(v)}%` }}></i>`)}
          <${Spread} t=${t} x=${x} y=${y} paths=${paths} version=${drawn} />
          ${world != null && t.worlds.has(world) && html`<${Canvas}><path class="halo" d=${path(t.steps.map((p, i) => [x(p.x), t.worlds.get(world)[i] == null ? null : y(t.worlds.get(world)[i])]))} /><path class="lit" d=${path(t.steps.map((p, i) => [x(p.x), t.worlds.get(world)[i] == null ? null : y(t.worlds.get(world)[i])]))} /><//>`}
          ${refs.map(r => html`<div class="o-level" style=${{ top: `${y(r.value)}%` }}>${!g && !n && html`<span>${r.label ?? show(r.value, options)}</span>`}</div>`)}
          ${aim && html`<i class="o-cross" style=${{ left: `${x(aim.x) / 10}%` }}></i>`}
        </div>
        ${g === groups.length - 1 && html`<${Axis} at=${v => x(v) / 10} marks=${timeTicks(x0, x1, dates, Math.max(2, Math.floor(one / 84)))} />`}
      </div>`)}</div></div>`)}
    <figcaption class="o-legend"><span><i class="k-line"></i>median</span><span><i class="k-inner"></i>middle half</span><span><i class="k-outer"></i>5th to 95th</span>${paths && html`<span><i class="k-path"></i>one simulated world${pinned != null ? html`, world ${pinned} lit <button class="link" onClick=${() => pin(null)}>clear</button>` : ', click to follow it'}</span>`}${rows.some(t => t.was) && html`<span><i class="k-was"></i>median before your edits</span>`}${waiting && html`<span>gaps are worlds still pending</span>`}</figcaption>
  </figure>`;
}

function Spread({ t, x, y, paths, version }) {
  return useMemo(() => html`<${Canvas} style=${{ '--c': t.color }}>
    <path class="outer" d=${band(t.steps, 'p05', 'p95', x, y)} /><path class="inner" d=${band(t.steps, 'p25', 'p75', x, y)} />
    ${paths && html`<g class="paths">${[...t.worlds].map(([id, values]) => html`<path key=${id} d=${path(t.steps.map((p, i) => [x(p.x), values[i] == null ? null : y(values[i])]))} />`)}</g>`}
    ${t.was && html`<path class="was" d=${path(t.was.map(p => [x(p.x), p.p50 == null ? null : y(p.p50)]))} />`}
    <path class="edge" d=${path(t.steps.map(p => [x(p.x), p.p50 == null ? null : y(p.p50)]))} /><//>`, [version, paths]);
}
