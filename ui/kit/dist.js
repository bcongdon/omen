// What can be asked of one outcome's `distribution`: probabilities, quantiles, and a smooth density.
//
// The engine sends exact masses for values that repeat (`atoms`) and the quantiles at every
// hundredth (`cdf`). Between two different quantiles the law is taken as even, so a probability is
// off by less than a hundredth, and exact at an atom that is the least or the greatest value.
import { isDate } from './format.js';

export const place = v => typeof v === 'number' ? v : isDate(v) ? Date.parse(v) : null;
const clamp = (v, lo, hi) => Math.max(lo, Math.min(hi, v));
const known = new WeakMap();

/** The law behind an outcome, or null where the engine gave none. */
export function lawOf(outcome) {
  const d = outcome?.distribution;
  if (!d) return null;
  if (!known.has(d)) known.set(d, build(d, outcome.completedMass ?? 1));
  return known.get(d);
}

function build({ atoms: given, cdf }, completed) {
  // Enum members have an order but no distance, so they only have masses.
  if (cdf.some(v => typeof v === 'string' && !isDate(v))) return { names: given.map(a => ({ name: String(a.value), mass: a.mass })), completed };
  const atoms = given.map(a => ({ x: place(a.value), mass: a.mass })), q = cdf.map(place), dates = cdf.some(isDate);
  if (q[0] == null) q[0] = q[1];
  if (q[100] == null && completed >= 1) q[100] = q[99];
  const last = q.findLastIndex(v => v != null);
  if (last < 0) return { atoms, knots: [], dates, completed, held: 0, stepped: true };
  const held = atoms.reduce((sum, a) => sum + a.mass, 0), stepped = held >= completed * 0.9;
  const knots = [];
  for (let i = 0, j; i <= last; i = j + 1) {
    for (j = i; j < last && q[j + 1] === q[i];) j++;
    const x = q[i], atom = atoms.find(a => a.x === x), floor = knots.at(-1)?.hi ?? 0, ends = j === last;
    if (!atom) { knots.push({ x, lo: Math.max(floor, i / 100), hi: ends ? completed : Math.max(floor, j / 100) }); continue; }
    // The jump is known; where it starts is known to a hundredth, and exactly at either end.
    const least = Math.max((i - 1) / 100, j / 100 - atom.mass), most = Math.min(i / 100, (j + 1) / 100 - atom.mass);
    const lo = i === 0 ? 0 : ends ? completed - atom.mass : clamp((least + most) / 2, floor, completed);
    knots.push({ x, lo: Math.max(floor, lo), hi: Math.min(completed, Math.max(floor, lo) + atom.mass), mass: atom.mass });
  }
  if (held >= completed - 1e-6) {
    // Nothing but atoms, so their running sum is exact.
    let sum = 0;
    return { atoms, knots: atoms.map(a => ({ x: a.x, lo: sum, hi: sum += a.mass, mass: a.mass })), dates, completed, held, stepped: true };
  }
  return { atoms, knots, dates, completed, held, stepped };
}

/** The mass at or below `x`, or strictly below it. */
export function below(law, x, strictly = false) {
  const { knots, stepped } = law;
  let i = knots.length - 1;
  while (i >= 0 && knots[i].x > x) i--;
  if (i < 0) return 0;
  const a = knots[i], b = knots[i + 1];
  if (a.x === x) return strictly ? a.lo : a.hi;
  return !b || stepped ? a.hi : a.hi + (b.lo - a.hi) * (x - a.x) / (b.x - a.x);
}

/** `P(X op x)` over all worlds. A world still pending counts as later than any date. */
export function prob(law, op, x) {
  if (law.names) {
    const mass = law.names.find(n => n.name === String(x))?.mass ?? 0;
    return op === '==' ? mass : op === '!=' ? 1 - mass : null;
  }
  const at = place(x);
  if (at == null) return null;
  const same = law.atoms.find(a => a.x === at)?.mass ?? 0;
  const value = { '<=': () => below(law, at), '<': () => below(law, at, true), '>': () => 1 - below(law, at), '>=': () => 1 - below(law, at, true), '==': () => same, '!=': () => 1 - same }[op]?.();
  return value == null ? null : clamp(value, 0, 1);
}

/** The least value with at least `p` of the mass at or below it. Null among pending worlds. */
export function quantile(law, p) {
  const { knots, stepped } = law;
  for (let i = 0; i < (knots?.length ?? 0); i++) {
    const b = knots[i], a = knots[i - 1];
    if (p > b.hi + 1e-9) continue;
    return !a || stepped || p >= b.lo ? b.x : b.lo === a.hi ? b.x : a.x + (b.x - a.x) * (p - a.hi) / (b.lo - a.hi);
  }
  return null;
}

/** An interval that shows these laws: all of them if they are compact, else their middle 98%. */
export function domain(laws, extra = []) {
  let lo = Infinity, hi = -Infinity;
  for (const law of laws) {
    const { knots, completed } = law;
    if (!knots?.length) continue;
    const a = quantile(law, 0.01), b = quantile(law, completed * 0.99) ?? knots.at(-1).x, room = (b - a) * 0.2;
    lo = Math.min(lo, knots[0].x >= a - room ? knots[0].x : a);
    hi = Math.max(hi, knots.at(-1).x <= b + room ? knots.at(-1).x : b);
    for (const atom of law.atoms) { lo = Math.min(lo, atom.x); hi = Math.max(hi, atom.x); }
  }
  for (const v of extra) if (v != null) { lo = Math.min(lo, v); hi = Math.max(hi, v); }
  if (lo > hi) return [0, 1];
  const pad = hi > lo ? (hi - lo) * 0.03 : Math.abs(hi) * 0.1 || 1;
  return [lo - pad, hi + pad];
}

/** The normal distribution function, to about 1e-7. */
function phi(z) {
  const t = 1 / (1 + 0.2316419 * Math.abs(z));
  const tail = 0.3989422804014327 * Math.exp(-z * z / 2) * t * (0.31938153 + t * (-0.356563782 + t * (1.781477937 + t * (-1.821255978 + t * 1.330274429))));
  return z > 0 ? 1 - tail : tail;
}

/** The spread of everything that is not an atom, as pieces `[from, to, mass]`. */
function pieces(law) {
  const out = [];
  law.knots.forEach((b, i) => {
    const a = law.knots[i - 1];
    if (!b.mass && b.hi > b.lo) out.push([b.x, b.x, b.hi - b.lo]);
    if (!a || b.lo <= a.hi) return;
    const mass = b.lo - a.hi;
    // Next to an atom the gap is empty, so what lies between belongs to the smooth side.
    if (a.mass && b.mass) out.push([a.x + (b.x - a.x) / 4, b.x - (b.x - a.x) / 4, mass]);
    else out.push(a.mass ? [b.x, b.x, mass] : b.mass ? [a.x, a.x, mass] : [a.x, b.x, mass]);
  });
  return out;
}

/**
 * A smooth density of the part of a law that is not atoms, as `[x, y]` points whose area is its mass.
 * Each even piece is blurred by a normal curve, exactly. Mass that would leak over either end is folded
 * back, so a law that stops short is drawn stopping short.
 */
export function density(law, [from, to], points = 180) {
  const parts = law.stepped || law.names ? [] : pieces(law), mass = parts.reduce((s, p) => s + p[2], 0);
  if (mass < 1e-6) return [];
  const lo = parts[0][0], hi = parts.at(-1)[1], mid = p => (p[0] + p[1]) / 2;
  const mean = parts.reduce((s, p) => s + mid(p) * p[2], 0) / mass, sd = Math.sqrt(parts.reduce((s, p) => s + ((mid(p) - mean) ** 2 + (p[1] - p[0]) ** 2 / 12) * p[2], 0) / mass);
  const inner = share => { let sum = 0; for (const p of parts) if ((sum += p[2]) >= share * mass) return p[1]; return hi; };
  const width = 0.26 * Math.min(sd, (inner(0.75) - inner(0.25)) / 1.349 || sd) || (to - from) / 200;
  const raw = x => parts.reduce((sum, [a, b, m]) => {
    if (x < a - 6 * width || x > b + 6 * width) return sum;
    return sum + (b - a > width * 1e-3 ? m * (phi((x - a) / width) - phi((x - b) / width)) / (b - a) : m * Math.exp(-(((x - a) / width) ** 2) / 2) * 0.3989422804014327 / width);
  }, 0);
  const a = Math.max(lo, from), b = Math.min(hi, to);
  if (!(b > a)) return [];
  return Array.from({ length: points }, (_, i) => { const x = a + (b - a) * i / (points - 1); return [x, raw(x) + raw(2 * lo - x) + raw(2 * hi - x)]; });
}
