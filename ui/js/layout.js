// Layered left-to-right layout of an acyclic graph: longest-path layers, sources pulled
// up against their first reader, barycenter ordering, then alignment under no-overlap.

export const NODE_W = 172, NODE_H = 46;
const GAP_X = 62, GAP_Y = 16, LANE = 12;

export function layout(nodes, edges) {
  const ids = new Set(nodes.map(n => n.id));
  const pairs = [...new Map(edges.filter(e => ids.has(e.from) && ids.has(e.to)).map(e => [e.from + '\0' + e.to, e])).values()];
  const outs = new Map(nodes.map(n => [n.id, []])), ins = new Map(nodes.map(n => [n.id, []]));
  for (const e of pairs) { outs.get(e.from).push(e.to); ins.get(e.to).push(e.from); }

  // Longest path from the left, in topological order.
  const layer = new Map(), wait = new Map(nodes.map(n => [n.id, ins.get(n.id).length]));
  const queue = nodes.filter(n => !wait.get(n.id)).map(n => n.id), order = [];
  queue.forEach(id => layer.set(id, 0));
  for (let i = 0; i < queue.length; i++) {
    const id = queue[i];
    order.push(id);
    for (const to of outs.get(id)) {
      layer.set(to, Math.max(layer.get(to) ?? 0, layer.get(id) + 1));
      wait.set(to, wait.get(to) - 1);
      if (!wait.get(to)) queue.push(to);
    }
  }
  if (order.length !== nodes.length) throw new Error('The X-ray has a cycle.');
  // Entry points sit right before whoever reads them first.
  for (const id of [...order].reverse()) {
    if (!ins.get(id).length && outs.get(id).length) layer.set(id, Math.min(...outs.get(id).map(t => layer.get(t))) - 1);
  }
  const low = Math.min(...layer.values());
  for (const [id, l] of layer) layer.set(id, l - low);

  // Long edges pass through a lane in every layer they cross.
  const cells = new Map(nodes.map(n => [n.id, { id: n.id, h: NODE_H, up: [], down: [] }]));
  const layers = [];
  const put = (cell, l) => { cell.layer = l; (layers[l] ??= []).push(cell); };
  for (const id of order) put(cells.get(id), layer.get(id));
  const routes = new Map();
  for (const e of pairs) {
    let prev = cells.get(e.from);
    const route = [prev];
    for (let l = layer.get(e.from) + 1; l < layer.get(e.to); l++) {
      const lane = { lane: true, h: LANE, up: [], down: [] };
      put(lane, l);
      prev.down.push(lane); lane.up.push(prev);
      route.push(prev = lane);
    }
    const last = cells.get(e.to);
    prev.down.push(last); last.up.push(prev);
    route.push(last);
    routes.set(e.from + '\0' + e.to, route);
  }

  const index = () => layers.forEach(row => row.forEach((c, i) => { c.i = i; }));
  const mean = (list, key, fallback) => list.length ? list.reduce((s, c) => s + c[key], 0) / list.length : fallback;
  const crossings = () => {
    let total = 0;
    for (const row of layers.slice(0, -1)) {
      const ends = row.flatMap(c => c.down.map(d => d.i).sort((a, b) => a - b));
      for (let i = 0; i < ends.length; i++) for (let j = i + 1; j < ends.length; j++) if (ends[i] > ends[j]) total++;
    }
    return total;
  };
  index();
  let best = { n: crossings(), rows: layers.map(r => [...r]) };
  for (let pass = 0; pass < 24 && best.n; pass++) {
    const forward = pass % 2 === 0;
    for (const row of forward ? layers : [...layers].reverse()) {
      row.forEach(c => { c.key = mean(forward ? c.up : c.down, 'i', c.i); });
      row.sort((a, b) => a.key - b.key || a.i - b.i);
      row.forEach((c, i) => { c.i = i; });
    }
    const n = crossings();
    if (n < best.n) best = { n, rows: layers.map(r => [...r]) };
  }
  best.rows.forEach((r, i) => { layers[i] = r; });

  // Pull each cell towards its neighbours, then push apart what overlaps.
  for (const row of layers) {
    let y = 0;
    for (const c of row) { c.y = y + c.h / 2; y += c.h + GAP_Y; }
    row.forEach(c => { c.y -= y / 2; });
  }
  for (let pass = 0; pass < 30; pass++) {
    for (const row of pass % 2 ? [...layers].reverse() : layers) {
      const want = row.map(c => mean([...c.up, ...c.down], 'y', c.y));
      const sep = (a, b) => (a.h + b.h) / 2 + GAP_Y;
      const down = [], up = [];
      row.forEach((c, i) => { down[i] = i ? Math.max(want[i], down[i - 1] + sep(row[i - 1], c)) : want[i]; });
      for (let i = row.length - 1; i >= 0; i--) up[i] = i < row.length - 1 ? Math.min(want[i], up[i + 1] - sep(row[i], row[i + 1])) : want[i];
      row.forEach((c, i) => { c.y = (down[i] + up[i]) / 2; });
    }
  }

  const x = l => l * (NODE_W + GAP_X);
  const top = Math.min(...layers.flat().map(c => c.y - c.h / 2));
  const at = new Map([...cells].map(([id, c]) => [id, { x: x(c.layer), y: c.y - top - NODE_H / 2 }]));
  const path = new Map();
  for (const [key, route] of routes) {
    let d = '', px = 0, py = 0;
    route.forEach((c, i) => {
      const y = c.y - top, left = x(c.layer), right = left + NODE_W;
      if (i) {
        const mid = (px + left) / 2;
        d += `C${mid},${py} ${mid},${y} ${left},${y}`;
        if (c.lane) d += `L${right},${y}`;
      } else d = `M${right},${y}`;
      px = right; py = y;
    });
    path.set(key, d);
  }
  return {
    at, path, crossings: best.n,
    width: x(layers.length - 1) + NODE_W,
    height: Math.max(...layers.flat().map(c => c.y + c.h / 2)) - top,
  };
}
