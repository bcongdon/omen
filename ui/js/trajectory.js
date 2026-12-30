// A quantity over time: quantile bands, the median, and a few whole simulated worlds.
// Draws `report.trajectories`, and any outcome that carries `steps`. README.md has the shape.
import { h, s, fill, num, pct, brief, unitOf, tipAt, hideTip } from './dom.js';
import { day, group, isDate, place, ticks, timeTicks, where } from './scale.js';

const LEVELS = [['p05', 0.05], ['p25', 0.25], ['p50', 0.5], ['p75', 0.75], ['p95', 0.95]];
// Panels are rebuilt on every draft, so what the reader chose lives out here.
const chosen = { paths: true }, pinned = new Map();

/** Every trajectory in a report, with times placed on an axis. */
export function trajectories(report) {
  return [...report.trajectories ?? [], ...report.outcomes.filter(o => o.steps?.length)].map(t => ({
    ...t, paths: t.paths ?? [], dates: t.steps.some(p => isDate(p.at)),
    steps: t.steps.map(p => ({
      x: place(p.at), mean: p.mean ?? null, pending: p.pending ?? null,
      ...Object.fromEntries(LEVELS.map(([k, q]) => [k, p[k] ?? p.quantiles?.find(o => o.p === q && !o.conditional)?.value ?? null])),
    })),
  })).filter(t => t.steps.length);
}
export const trajectoryKey = t => ['over time', t.root, t.stratum.join(), t.policy].join('|');

const W = 1000, H = 100;
const compact = new Intl.NumberFormat('en-US', { notation: 'compact', maximumFractionDigits: 1 });
const short = v => Math.abs(v) >= 1e4 ? compact.format(v).replace('-', '−') : num(v);

/** Splits points at missing values, so a gap in the data stays a gap in the drawing. */
function runs(points, known) {
  const out = [[]];
  for (const p of points) if (known(p)) out.at(-1).push(p); else if (out.at(-1).length) out.push([]);
  return out.filter(r => r.length);
}
const line = (points, x, y) => runs(points, p => p[1] != null).map(r => `M${r.map(([a, b]) => `${x(a)},${y(b)}`).join('L')}${r.length > 1 ? '' : 'h0'}`).join('');
const band = (steps, lo, hi, x, y) => runs(steps, p => p[lo] != null && p[hi] != null)
  .map(r => `M${[...r.map(p => `${x(p.x)},${y(p[hi])}`), ...r.toReversed().map(p => `${x(p.x)},${y(p[lo])}`)].join('L')}Z`).join('');
const nearest = (steps, x) => steps.reduce((best, p, i) => Math.abs(p.x - x) < Math.abs(steps[best].x - x) ? i : best, 0);

/** The interval holding every known value, widened by a share of itself. */
function extent(values, pad) {
  let lo = Infinity, hi = -Infinity;
  for (const v of values) if (v != null) { lo = Math.min(lo, v); hi = Math.max(hi, v); }
  if (lo > hi) return [0, 1];
  const by = hi > lo ? (hi - lo) * pad : Math.abs(hi) * 0.05 || 1;
  return [lo - by, hi + by];
}

/** One section per report root: a panel for each scenario and policy, all on the same axes. */
export function fans(report, { baseline }) {
  return [...group(trajectories(report), t => t.root)].map(([root, rows]) => section(root, rows, report, baseline));
}

function section(root, rows, report, baseline) {
  const unit = unitOf(rows[0].unit), dates = rows[0].dates, best = report.rankings.find(r => r.root === root)?.best ?? [];
  const before = new Map(rows.map(t => [t, baseline?.get(trajectoryKey(t)) ?? null])), edited = [...before.values()].some(Boolean);
  const [x0, x1] = extent(rows.flatMap(t => [...t.steps, ...before.get(t) ?? []].map(p => p.x)), 0);
  const [y0, y1] = extent(rows.flatMap(t => [...t.steps.flatMap(p => [...LEVELS.map(([k]) => p[k]), p.mean]), ...t.paths.flatMap(p => p.values), ...(before.get(t) ?? []).map(p => p.p50)]), 0.04);
  const x = v => (v - x0) / (x1 - x0) * W, y = v => H - (v - y0) / (y1 - y0) * H;
  const strata = group(rows, where), across = Math.max(...[...strata.values()].map(l => l.length));
  const waiting = rows.some(t => t.steps.some(p => p.pending > 0)), sampled = rows.some(t => t.paths.length);
  const time = v => dates ? day(v) : num(v), value = v => v == null ? 'n/a' : `${num(v)}${unit ? ` ${unit}` : ''}`;
  const panels = [], pin = h('span.pin', { 'aria-live': 'polite' });

  /** Puts the crosshair at a time and lights one world, in every panel at once. */
  const point = (at, world) => panels.forEach(p => p.mark(at, world));
  function choose(world) {
    pinned.set(root, world);
    fill(pin, ...(world == null ? [] : [`World ${world}, in every panel `, h('button.link', { onclick: () => choose(null) }, 'clear')]));
    point(null, world);
  }
  const toggle = h('label.toggle', null, h('input', { type: 'checkbox', checked: chosen.paths, onchange: e => {
    chosen.paths = e.target.checked;
    box.classList.toggle('bare', !chosen.paths);
    if (!chosen.paths) choose(null);
  } }), 'Sample worlds');

  const details = h('details', { ontoggle: () => { if (details.open && details.children.length === 1) details.append(table()); } }, h('summary', null, 'Table'));
  const box = h(`section.block.fan${chosen.paths ? '' : '.bare'}`, { 'data-root': root },
    h('h3', null, brief(root), h('span.dim', null, `${unit ? ` ${unit}` : ''} over time`)),
    h('p.key', null, h('span', null, h('i.k-outer'), '5–95%'), h('span', null, h('i.k-inner'), '25–75%'), h('span', null, h('i.k-line'), 'median'),
      sampled && h('span', null, h('i.k-path'), 'one simulated world'), edited && h('span', null, h('i.k-dots'), 'median before your edits'),
      waiting && h('span', null, h('i.k-late'), 'share still pending'), sampled && toggle, pin),
    [...strata].map(([name, list]) => h('div.stratum', null, name && h('h4', { title: 'A scenario has no probability, so strata are never averaged together' }, name),
      h('div.facets', { style: `--across:${across}` }, list.map(facet)))),
    details);
  choose(chosen.paths && rows.some(t => t.paths.some(p => p.world === pinned.get(root))) ? pinned.get(root) : null);
  return box;

  function facet(t) {
    const { steps, paths } = t, was = before.get(t), worlds = new Map(paths.map(p => [p.world, p.values]));
    const track = values => line(steps.map((p, i) => [p.x, values[i]]), x, y);
    const last = steps.at(-1), old = was?.at(-1)?.p50, moved = last.p50 != null && old != null ? last.p50 - old : 0;
    const lit = s('path.lit'), halo = s('path.halo'), cross = h('i.cross', { hidden: true }), dot = h('i.dot', { hidden: true });
    let at = null, near = null;
    const svg = s('svg', { viewBox: `0 0 ${W} ${H}`, preserveAspectRatio: 'none', 'aria-hidden': 'true' },
      ticks(y0, y1, 5).map(v => s('path.rule', { d: `M0,${y(v)}H${W}` })),
      s('path.outer', { d: band(steps, 'p05', 'p95', x, y) }), s('path.inner', { d: band(steps, 'p25', 'p75', x, y) }),
      s('g.paths', null, paths.map(p => s('path', { d: track(p.values), 'data-world': p.world }))),
      was && s('path.was', { d: line(was.map(p => [p.x, p.p50]), x, y) }), s('path.mid', { d: line(steps.map(p => [p.x, p.p50]), x, y) }), halo, lit);
    const label = [where(t), t.policy].filter(Boolean).join(', ') || 'All worlds';
    const plot = h('div.fanplot', {
      tabindex: 0, role: 'slider', 'aria-label': `${brief(root)}, ${label}. Left and right move through time, up and down through sample worlds.`,
      'aria-valuemin': 0, 'aria-valuemax': steps.length - 1, 'aria-valuenow': 0, 'aria-valuetext': `${time(steps[0].x)}, median ${value(steps[0].p50)}`,
      onpointermove: aim, onpointerdown: aim, onpointerleave: leave, onblur: leave, onkeydown: press, onclick: pick,
    }, svg, cross, dot);

    panels.push({ mark(when, world) {
      const p = when == null ? null : steps[nearest(steps, when)], d = worlds.has(world) ? track(worlds.get(world)) : '';
      cross.hidden = !p; dot.hidden = p?.p50 == null;
      if (p) cross.style.left = dot.style.left = `${x(p.x) / W * 100}%`;
      if (p?.p50 != null) dot.style.top = `${y(p.p50)}%`;
      lit.setAttribute('d', d); halo.setAttribute('d', d);
      svg.classList.toggle('one', !!d);
    } });

    function show(i, world, left, top) {
      at = i; near = world;
      const p = steps[i], seen = world ?? pinned.get(root), then = was?.find(o => o.x === p.x)?.p50, theirs = worlds.get(seen)?.[i];
      const row = (name, text) => h('div.pair', null, h('span', null, name), h('b', null, text));
      point(p.x, seen);
      plot.setAttribute('aria-valuenow', i);
      plot.setAttribute('aria-valuetext', `${time(p.x)}, median ${value(p.p50)}, 5 to 95% ${num(p.p05)} to ${num(p.p95)}${worlds.has(seen) ? `, world ${seen} ${value(theirs)}` : ''}`);
      tipAt([h('b', null, time(p.x)), h('div.dim', null, label), ...LEVELS.toReversed().map(([k]) => row(k === 'p50' ? 'median' : k, value(p[k]))), row('mean', value(p.mean)),
        p.pending != null && row('pending', pct(p.pending, 1)), then != null && row('median before', value(then)), worlds.has(seen) && row(`world ${seen}`, value(theirs))].filter(Boolean), left, top);
    }
    function aim(e) {
      const r = plot.getBoundingClientRect(), when = x0 + (e.clientX - r.left) / r.width * (x1 - x0), i = nearest(steps, when);
      // Between two steps a path is drawn straight, so measure the distance to that line.
      const a = Math.max(0, steps[i].x > when ? i - 1 : i), b = Math.min(steps.length - 1, a + 1), share = b > a ? Math.max(0, Math.min(1, (when - steps[a].x) / (steps[b].x - steps[a].x))) : 0;
      let world = null, gap = 12;
      if (chosen.paths) for (const [id, values] of worlds) {
        if (values[a] == null || values[b] == null) continue;
        const off = Math.abs(y(values[a] + (values[b] - values[a]) * share) / H * r.height - (e.clientY - r.top));
        if (off < gap) { gap = off; world = id; }
      }
      show(i, world, e.clientX, e.clientY);
    }
    function pick() { choose(near === pinned.get(root) ? null : near); }
    function leave() { at = near = null; hideTip(); point(null, pinned.get(root)); }
    function press(e) {
      if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); return pick(); }
      const ids = chosen.paths ? [...worlds.keys()] : [], from = ids.indexOf(near);
      const turn = by => ids.length ? ids[(from < 0 ? (by > 0 ? 0 : ids.length - 1) : from + by + ids.length) % ids.length] : null;
      const i = at ?? 0, end = steps.length - 1;
      const [to, world] = { ArrowLeft: [i - 1, near], ArrowRight: [at == null ? 0 : i + 1, near], Home: [0, near], End: [end, near], ArrowUp: [i, turn(1)], ArrowDown: [i, turn(-1)] }[e.key] ?? [];
      if (to == null) return;
      e.preventDefault();
      const j = Math.max(0, Math.min(end, to)), r = plot.getBoundingClientRect();
      show(j, world, r.left + x(steps[j].x) / W * r.width, r.top + r.height / 2);
    }

    return h('figure', { 'data-policy': t.policy, 'data-stratum': where(t) },
      h('figcaption', null, h('b', null, t.policy ?? 'All worlds'), best.includes(t.policy) && h('em', null, 'chosen'),
        last.p50 != null && h('span.dim', null, `ends at ${num(last.p50)}`, last.p05 != null && last.p95 != null && `, 5–95% ${num(last.p05)} to ${num(last.p95)}`),
        moved ? h('small.shift', null, `${moved > 0 ? '+' : ''}${num(moved)}`) : null),
      h('div.scale', { 'aria-hidden': 'true' }, ticks(y0, y1, 5).map(v => h('span', { style: `top:${y(v)}%` }, short(v)))), plot,
      waiting && h('div.waiting', { title: `Up to ${pct(Math.max(...steps.map(p => p.pending ?? 0)), 1)} still pending` },
        s('svg', { viewBox: `0 0 ${W} 1`, preserveAspectRatio: 'none' }, s('path', { d: `M${x(steps[0].x)},1L${steps.map(p => `${x(p.x)},${1 - (p.pending ?? 0)}`).join('L')}L${x(last.x)},1Z` }))),
      h('div.times', { 'aria-hidden': 'true' }, timeTicks(x0, x1, dates, across > 2 ? 3 : across > 1 ? 4 : 7).map(([v, text]) => h('span', { style: `left:${x(v) / W * 100}%` }, text))));
  }

  function table() {
    return h('div.scroll.tall', null, h('table', null,
      h('thead', null, h('tr', null, ['Scenario', 'Policy', dates ? 'Date' : 'Step', ...LEVELS.map(([k]) => k), 'Mean', 'Pending'].map(t => h('th', null, t)))),
      h('tbody', null, rows.map(t => t.steps.map(p => h('tr', null, h('td', null, where(t) || 'all'), h('td', null, t.policy ?? '–'), h('td', null, time(p.x)),
        LEVELS.map(([k]) => h('td', null, num(p[k]))), h('td', null, num(p.mean)), h('td', null, p.pending == null ? '–' : pct(p.pending, 1))))))));
  }
}
