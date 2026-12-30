// The X-ray: a pan/zoom SVG of the graph the engine returns, with ancestry tracing.
import { h, s, hover, num, brief, clip, head } from './dom.js';
import { layout, NODE_W, NODE_H } from './layout.js';
import { site } from './source.js';

/** Colour family of a node. Source nodes carry their standing in `unit`. */
export function family(n) {
  if (n.kind === 'source') return n.unit.toLowerCase();
  return {
    data: 'fact', fit: 'calibrated', sample: 'chance', believe: 'chance', scenario: 'scenario', measure: 'measure', oracle: 'measure',
    observation: 'fact', policy: 'decision', shadow: 'decision', decision: 'decision', report: 'report', reducer: 'report',
  }[n.kind] ?? 'plain';
}
const GLYPH = {
  fact: '■', calibrated: '◆', guess: '?', preference: '♥', decision: '▶', chance: '⚄', scenario: '⑂', measure: '◉', report: '★', plain: 'ƒ',
};
const KIND = { source: n => n.unit, measure: () => 'Measure', oracle: () => 'Oracle' };
export const kindLabel = n => KIND[n.kind]?.(n) ?? n.kind[0].toUpperCase() + n.kind.slice(1);
export const glyph = n => n.kind === 'fold' ? '↻' : n.kind === 'shadow' ? '▷' : GLYPH[family(n)];

/** What a person calls this node, and one line on what it holds. */
export function describe(n, files) {
  const at = site(files, n.site);
  if (n.kind === 'source') {
    const call = /^(?:fact|guess|preference)\s*\(([\s\S]*),\s*"([^"]*)"\s*\)$/.exec(at?.text ?? '');
    const plain = /^[A-Za-z_][\w]*$/.test(n.symbol.split('#')[0].split('.').pop()) && (!n.symbol.includes('#') || /#(value|body\/arm:\w+)$/.test(n.symbol));
    const name = plain ? brief(n.symbol) : call?.[2] ?? brief(n.symbol);
    return { title: name, sub: call ? call[1].trim() : n.unit === 'Decision' ? 'policy choice' : brief(n.symbol), note: call?.[2] };
  }
  const title = n.kind === 'report' || n.symbol.includes('.') ? brief(n.symbol) : n.symbol;
  const type = n.unit.replace(/\b[a-z_0-9]+\./g, '');
  return { title, sub: type.startsWith('comparison of') ? 'policy comparison' : type };
}

function reach(start, next) {
  const seen = new Set(), stack = [start];
  while (stack.length) for (const id of next.get(stack.pop()) ?? []) if (!seen.has(id)) { seen.add(id); stack.push(id); }
  return seen;
}
const ruler = document.createElement('canvas').getContext('2d');
/** Shortens `text` to `width` pixels at the given weight and size, in at most nine measurements. */
function fit(text, width, font) {
  ruler.font = `${font} system-ui, -apple-system, "Segoe UI", sans-serif`;
  const { parts, whole } = head(text), fits = t => ruler.measureText(t).width <= width;
  if (whole && fits(text)) return text;
  const cut = n => parts.slice(0, n).join('').trimEnd() + '…';
  let lo = 1, hi = parts.length;
  while (lo < hi) { const mid = (lo + hi + 1) >> 1; if (fits(cut(mid))) lo = mid; else hi = mid - 1; }
  return cut(lo);
}

export class Dag {
  constructor(host, { onSelect }) {
    this.host = host;
    this.onSelect = onSelect;
    this.view = { x: 0, y: 0, k: 1 };
    this.world = s('g');
    this.svg = s('svg.dag', { role: 'group', 'aria-label': 'Causal X-ray graph' },
      s('defs', null, s('marker', { id: 'tip', viewBox: '0 0 8 8', refX: 7, refY: 4, markerWidth: 7, markerHeight: 7, markerUnits: 'userSpaceOnUse', orient: 'auto' }, s('path', { d: 'M0,0.8L7,4L0,7.2z', fill: 'context-stroke' }))),
      this.world);
    this.map = s('svg.minimap', { 'aria-hidden': 'true' });
    host.append(this.svg, this.map);
    this.gestures();
    new ResizeObserver(() => { if (this.graph && !this.touched) this.home(); else this.apply(); }).observe(host);
  }

  gestures() {
    const points = new Map();
    let moved = 0, pinch = 0;
    this.svg.addEventListener('wheel', e => {
      e.preventDefault();
      this.touched = true;
      if (e.ctrlKey || e.metaKey) this.zoom(Math.exp(-e.deltaY * 0.01), e.offsetX, e.offsetY);
      else if (e.deltaMode === 0 && (e.deltaX || !Number.isInteger(e.deltaY) || Math.abs(e.deltaY) < 60)) { this.view.x -= e.deltaX; this.view.y -= e.deltaY; this.apply(); }
      else this.zoom(Math.exp(-e.deltaY * 0.0015), e.offsetX, e.offsetY);
    }, { passive: false });
    this.svg.addEventListener('pointerdown', e => { points.set(e.pointerId, e); moved = 0; pinch = 0; });
    this.svg.addEventListener('pointermove', e => {
      const last = points.get(e.pointerId);
      if (!last) return;
      if (points.size === 2) {
        const other = [...points.values()].find(p => p.pointerId !== e.pointerId), box = this.svg.getBoundingClientRect();
        const gap = Math.hypot(e.clientX - other.clientX, e.clientY - other.clientY);
        if (pinch) this.zoom(gap / pinch, (e.clientX + other.clientX) / 2 - box.left, (e.clientY + other.clientY) / 2 - box.top);
        pinch = gap;
      } else {
        this.view.x += e.clientX - last.clientX; this.view.y += e.clientY - last.clientY;
        this.apply();
      }
      moved += Math.abs(e.clientX - last.clientX) + Math.abs(e.clientY - last.clientY);
      if (moved > 4) { this.touched = true; this.svg.classList.add('dragging'); if (!this.svg.hasPointerCapture(e.pointerId)) this.svg.setPointerCapture(e.pointerId); }
      points.set(e.pointerId, e);
    });
    const up = e => { points.delete(e.pointerId); pinch = 0; this.svg.classList.remove('dragging'); };
    this.svg.addEventListener('pointerup', up);
    this.svg.addEventListener('pointercancel', up);
    this.svg.addEventListener('click', e => { if (moved <= 4 && !e.target.closest('.node')) this.select(null); });
    const jump = e => {
      if (e.type === 'pointermove' && !e.buttons) return;
      const p = new DOMPoint(e.clientX, e.clientY).matrixTransform(this.map.getScreenCTM().inverse());
      this.touched = true;
      this.view.x = this.host.clientWidth / 2 - p.x * this.view.k; this.view.y = this.host.clientHeight / 2 - p.y * this.view.k;
      this.apply();
    };
    this.map.addEventListener('pointerdown', jump);
    this.map.addEventListener('pointermove', jump);
  }

  zoom(by, x = this.host.clientWidth / 2, y = this.host.clientHeight / 2) {
    const v = this.view, k = Math.min(2.5, Math.max(0.12, v.k * by));
    v.x = x - (x - v.x) * k / v.k; v.y = y - (y - v.y) * k / v.k; v.k = k;
    this.apply();
  }

  apply() {
    const { x, y, k } = this.view;
    this.world.setAttribute('transform', `translate(${x},${y}) scale(${k})`);
    const b = this.box, w = this.host.clientWidth, ht = this.host.clientHeight;
    this.map.classList.toggle('idle', !b || (x > -8 && y > -8 && x + b.width * k < w + 8 && y + b.height * k < ht + 8));
    this.frame?.setAttribute('x', -x / k); this.frame?.setAttribute('y', -y / k);
    this.frame?.setAttribute('width', this.host.clientWidth / k); this.frame?.setAttribute('height', this.host.clientHeight / k);
  }

  fit() {
    const w = this.host.clientWidth, ht = this.host.clientHeight, pad = 34;
    const k = Math.max(0.12, Math.min(1.15, (w - 2 * pad) / this.box.width, (ht - 2 * pad) / this.box.height));
    this.view = { k, x: (w - this.box.width * k) / 2, y: (ht - this.box.height * k) / 2 };
    this.apply();
  }

  /** The whole graph when it is readable, else its report end at a readable size. */
  home() {
    this.touched = false;
    this.fit();
    if (this.view.k >= 0.72) return;
    const k = 0.8, w = this.host.clientWidth, ht = this.host.clientHeight, end = this.box.at.get(this.graph.roots[0]);
    const y = this.box.height * k <= ht - 40 ? (ht - this.box.height * k) / 2 : Math.min(30, Math.max(ht - 30 - this.box.height * k, ht / 2 - (end.y + NODE_H / 2) * k));
    this.view = { k, x: w - 40 - this.box.width * k, y };
    this.apply();
  }

  clear() { this.graph = null; this.shape = null; this.world.replaceChildren(); this.map.replaceChildren(); this.selected = null; }

  show(graph, files) {
    const shape = JSON.stringify([graph.nodes.map(n => n.id), graph.edges.map(e => [e.from, e.to])]);
    const fresh = shape !== this.shape, keep = graph.nodes.some(n => n.id === this.selected) ? this.selected : null;
    this.graph = graph; this.files = files; this.shape = shape;
    if (fresh) this.box = layout(graph.nodes, graph.edges);
    this.byId = new Map(graph.nodes.map(n => [n.id, n]));
    this.next = new Map(); this.prev = new Map();
    for (const e of graph.edges) {
      (this.next.get(e.from) ?? this.next.set(e.from, []).get(e.from)).push(e.to);
      (this.prev.get(e.to) ?? this.prev.set(e.to, []).get(e.to)).push(e.from);
    }
    this.draw();
    if (fresh) this.home(); else this.apply();
    this.select(keep);
  }

  /** Explained share of the target's variance, when both are known. */
  share(e) {
    if (e.variance == null) return null;
    const total = this.byId.get(e.to)?.summary?.variance;
    if (total > 0) return Math.min(1, Math.max(0, e.variance / total));
    const all = this.graph.edges.filter(o => o.to === e.to).reduce((t, o) => t + Math.max(0, o.variance ?? 0), 0);
    return all ? Math.max(0, e.variance) / all : 0;
  }

  draw() {
    const { at, path, width, height } = this.box, { nodes, edges, flips } = this.graph;
    const rank = { value: 0, control: 0, noise: 1, information: 1, evidence: 2, linkage: 3, intervention: 3 };
    const strongest = new Map();
    for (const e of edges) {
      const key = e.from + '\0' + e.to, best = strongest.get(key);
      if (!best) strongest.set(key, { ...e, all: [e] });
      else { best.all.push(e); if (rank[e.kind] > rank[best.kind]) best.kind = e.kind; if (e.variance != null) { best.variance = Math.max(best.variance ?? 0, e.variance); best.method = e.method; } }
    }
    this.lines = [];
    const wires = s('g');
    for (const [key, e] of strongest) {
      const share = this.share(e), weighted = share != null;
      const d = path.get(key), w = weighted ? 1.4 + 7 * Math.sqrt(share) : null;
      const line = s(`g.edge.e-${e.kind}${weighted ? '.weighted' : ''}`, { 'data-from': e.from, 'data-to': e.to },
        weighted && s('path.glow', { d, style: `stroke-width:${w + 7}` }), s('path.wire', { d, 'marker-end': 'url(#tip)', style: weighted ? `stroke-width:${w}` : null }), s('path.hit', { d }));
      hover(line, () => [
        h('b', null, `${clip(describe(this.byId.get(e.from), this.files).title, 80)} → ${clip(describe(this.byId.get(e.to), this.files).title, 80)}`),
        ...e.all.map(a => h('div', null, `${a.kind} into “${a.port}”${a.causal ? '' : ', not causal'}`)),
        weighted && h('div', null, `explains ${pctOf(share)} of its variance (${num(e.variance)})`), weighted && h('div.dim', null, e.method),
      ].filter(Boolean));
      this.lines.push({ el: line, e });
      wires.append(line);
    }
    const flipping = new Set(flips.map(f => f.source)), roots = new Set(this.graph.roots);
    this.boxes = new Map();
    const cards = s('g');
    for (const n of nodes) {
      const p = at.get(n.id), d = describe(n, this.files), sum = n.summary;
      const stat = sum?.mean != null ? `μ ${num(sum.mean)}` : null;
      const badge = n.kind === 'measure' ? 'declassifies' : n.kind === 'oracle' ? 'oracle' : flipping.has(n.id) ? 'flips' : null;
      const el = s(`g.node.f-${family(n)}.k-${n.kind}${roots.has(n.id) ? '.root' : ''}`, {
        transform: `translate(${p.x},${p.y})`, tabindex: 0, role: 'button', 'data-id': n.id, 'aria-label': `${kindLabel(n)} ${clip(d.title)}`,
        onclick: () => this.select(n.id), onkeydown: e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); this.select(n.id); } },
      },
        n.kind === 'fold' && s('rect.card.behind', { x: 4, y: 4, width: NODE_W, height: NODE_H, rx: 8 }),
        s('rect.card', { width: NODE_W, height: NODE_H, rx: 8 }), s('rect.chip', { x: 7, y: 9, width: 28, height: 28, rx: 6 }),
        s('text.glyph', { x: 21, y: 28 }, glyph(n)), s('text.title', { x: 43, y: 20 }, fit(d.title, NODE_W - 50, '600 12px')),
        s('text.sub', { x: 43, y: 35 }, fit(`${kindLabel(n)} · ${stat ?? d.sub}`, NODE_W - 50, '400 10px')),
        badge && s('g.badge', { transform: `translate(${NODE_W - 8},-6)` }, s('rect', { x: -badge.length * 5.4 - 10, width: badge.length * 5.4 + 12, height: 14, rx: 7 }), s('text', { x: -badge.length * 2.7 - 4, y: 10.2 }, badge)));
      hover(el, () => [h('b', null, clip(d.title)), h('div', null, `${kindLabel(n)} · ${clip(n.unit)}`), h('div.dim', null, n.epoch === 'static' ? 'known from the start' : `epoch ${n.epoch}`)]);
      this.boxes.set(n.id, el);
      cards.append(el);
    }
    this.world.replaceChildren(wires, cards);
    this.frame = s('rect.frame');
    this.map.setAttribute('viewBox', `-40 -40 ${width + 80} ${height + 80}`);
    this.map.replaceChildren(...nodes.map(n => s(`rect.m.f-${family(n)}`, { ...pos(at.get(n.id)), width: NODE_W, height: NODE_H, rx: 8 })), this.frame);
  }

  trace(id) { return { up: reach(id, this.prev), down: reach(id, this.next) }; }

  select(id) {
    if (id && !this.byId?.has(id)) return false;
    this.selected = id;
    this.svg.classList.toggle('tracing', !!id);
    const { up, down } = id ? this.trace(id) : { up: new Set(), down: new Set() };
    for (const [n, el] of this.boxes ?? []) {
      el.classList.toggle('chosen', n === id); el.classList.toggle('up', up.has(n)); el.classList.toggle('down', down.has(n));
    }
    for (const { el, e } of this.lines ?? []) {
      el.classList.toggle('up', id && up.has(e.from) && (up.has(e.to) || e.to === id));
      el.classList.toggle('down', id && down.has(e.to) && (down.has(e.from) || e.from === id));
    }
    this.onSelect(id ? this.byId.get(id) : null, { up, down });
    return true;
  }

  center(id) {
    const p = this.box.at.get(id), k = Math.max(this.view.k, 0.8);
    this.touched = true;
    this.view = { k, x: this.host.clientWidth * 0.4 - (p.x + NODE_W / 2) * k, y: this.host.clientHeight / 2 - (p.y + NODE_H / 2) * k };
    this.apply();
  }
}
const pos = p => ({ x: p.x, y: p.y });
const pctOf = x => x < 0.001 ? 'under 0.1%' : `${(x * 100).toFixed(x < 0.1 ? 1 : 0)}%`;
