// Names for the assumptions a page can move, and how to write a new value into the source.
import { knobs as literals, mask, nice, setKnob, simplexes } from '../js/source.js';

const tidy = v => Number(v.toPrecision(8));

/**
 * Every movable assumption of a program. `ref` is how a page names it: its `let` or match arm, the
 * function around it when it stands alone there, or `function.name` where that is needed to tell two apart.
 * A law with two ends is one assumption with two values.
 */
export function assumptions(files, pristine = files) {
  // A unit may be a name for another, as `type Deferred = PreTax<USD>;`.
  const alias = new Map(Object.values(files).flatMap(text => [...mask(text).matchAll(/\btype\s+(\w+)\s*=\s*([^;{]+);/g)].map(m => [m[1], m[2].trim()])));
  const found = Object.entries(files).flatMap(([file, text]) => {
    const now = literals(file, text), was = literals(file, pristine[file] ?? text), same = was.length === now.length, out = [];
    for (const [, group] of Map.groupBy(now, k => k.call[0])) {
      const first = group[0], olds = same ? group.map(k => was[k.nth]) : group;
      const pair = first.law && group.length === 2 && group[0].role === 'lo';
      for (const set of pair ? [group] : group.map(k => [k])) {
        const k = set[0], old = pair ? olds : [olds[group.indexOf(k)]];
        const values = set.map(s => s.value), base = old.map(s => s.value);
        out.push({
          ...pick(k), type: pair ? 'range' : 'scalar', law: k.law, role: pair || !k.law ? null : k.role, unit: alias.get(k.unit) ?? k.unit, literals: set,
          value: pair ? values : values[0], baseline: pair ? base : base[0], ...pair ? spanOf(base) : reach(old[0]),
        });
      }
    }
    const old = simplexes(file, pristine[file] ?? text);
    simplexes(file, text).forEach((s, i) => out.push({ ...pick(s), type: 'simplex', unit: '', span: s.span, value: s.values, baseline: old[i]?.values.length === s.values.length ? old[i].values : s.values, min: 0, max: 1, step: 0.01 }));
    return out.sort((a, b) => a.at - b.at);
  });
  const many = Object.keys(files).length > 1, count = key => found.filter(o => key(o) != null && true).reduce((m, o) => m.set(key(o), (m.get(key(o)) ?? 0) + 1), new Map());
  const names = count(o => o.name), alone = count(o => o.name ? null : o.scope), seen = new Map();
  for (const o of found) {
    const base = o.name ? names.get(o.name) > 1 && o.scope ? `${o.scope}.${o.name}` : o.name : o.scope ? alone.get(o.scope) > 1 ? `${o.scope}.${(seen.set(o.scope, (seen.get(o.scope) ?? 0) + 1), seen.get(o.scope))}` : o.scope : `${o.file.replace(/\.omn$/, '')}.${found.filter(p => p.file === o.file).indexOf(o) + 1}`;
    o.ref = base + (o.role ? `.${o.role}` : '');
    if (many && found.some(p => p !== o && p.ref === o.ref)) o.ref = `${o.file.replace(/\.omn$/, '')}.${o.ref}`;
  }
  return found;
}
const pick = k => ({ file: k.file, kind: k.kind === 'guess' ? 'Guess' : 'Preference', name: k.name, scope: k.scope, note: k.note, at: k.call[0] });

/** The next of a few easy numbers at or above `x`. */
function round(x) {
  const p = 10 ** Math.floor(Math.log10(x) + 1e-9);
  return Number(([1, 1.2, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10].find(m => m * p >= x * 0.999) * p).toPrecision(3));
}
/** How far one number may slide: about two and a half times what the model says. */
function reach(k) {
  if (!(k.value > 0) || !k.unit && k.value < 1) return { min: k.min, max: k.max, step: k.step };
  const max = round(k.value * 2.5), whole = Number.isInteger(k.value) && k.value >= 2;
  return { min: whole && !k.unit ? 1 : 0, max, step: whole ? Math.max(1, nice(max / 250)) : nice(max / 250) };
}

/** Room for a range to be moved and widened. A positive one stays positive. */
function spanOf([lo, hi]) {
  const width = hi - lo || Math.abs(hi) || 1, whole = Number.isInteger(lo) && Number.isInteger(hi) && hi > 10;
  const min = lo >= 0 ? 0 : -nice(-(lo - width)), max = hi <= 0 ? 0 : round(hi + Math.max(width, hi * 0.6)), step = nice((max - min) / 250);
  return { min, max, step: whole ? Math.max(1, Math.round(step)) : step };
}

/** The assumption a page means by `ref`: a name, `file.name`, `function.name`, or the words of its note. */
export function resolve(list, ref) {
  const bare = String(ref), stem = o => o.file.replace(/\.omn$/, '').split('/').pop();
  for (const match of [o => o.ref === bare, o => `${stem(o)}.${o.ref}` === bare, o => o.name === bare, o => o.scope && o.name && `${o.scope}.${o.name}` === bare, o => o.note === bare]) {
    const hits = list.filter(match);
    if (hits.length === 1) return { knob: hits[0] };
    if (hits.length) return { problem: `\`${bare}\` could be ${hits.map(o => `\`${o.ref}\``).join(' or ')}.` };
  }
  // One end of a range, as `signups.lo`.
  const end = /^(.*)\.(lo|hi)$/.exec(bare), range = end && list.find(o => o.type === 'range' && (o.ref === end[1] || `${stem(o)}.${o.ref}` === end[1]));
  if (range) {
    const i = end[2] === 'hi' ? 1 : 0;
    return { knob: { ...range, ref: bare, type: 'scalar', whole: range, end: i, value: range.value[i], baseline: range.baseline[i], literals: [range.literals[i]] } };
  }
  return { problem: `No assumption is called \`${bare}\`. This model has ${list.map(o => `\`${o.ref}\``).join(', ') || 'none to move'}.` };
}

/** Weights in whole steps of a hundredth, or a thousandth where the model is finer, that sum to one exactly. */
export function normalize(weights) {
  const total = weights.reduce((a, b) => a + b, 0) || 1, grid = weights.every(w => Math.abs(w * 100 - Math.round(w * 100)) < 1e-9) ? 100 : 1000;
  const exact = weights.map(w => Math.max(0, w) / total * grid), whole = exact.map(Math.floor);
  const order = exact.map((e, i) => [e - whole[i], i]).sort((a, b) => b[0] - a[0]);
  for (let k = 0, left = grid - whole.reduce((a, b) => a + b, 0); k < left; k++) whole[order[k][1]]++;
  return whole.map(w => w / grid);
}

/** The files with one assumption changed. Values that the model would refuse are brought back in range. */
export function write(files, knob, value) {
  const text = files[knob.file];
  if (knob.type === 'simplex') return { ...files, [knob.file]: `${text.slice(0, knob.span[0])}${normalize(value).join(', ')}${text.slice(knob.span[1])}` };
  let values = [value].flat().map(tidy);
  if (knob.type === 'range' || knob.whole) {
    const range = knob.whole ?? knob, pair = knob.whole ? range.value.with(knob.end, values[0]) : values, gap = range.step;
    let [lo, hi] = pair;
    // The end that moved gives way to the one that did not.
    if (!(hi - lo >= gap * 0.999)) { if (lo !== range.value[0]) lo = hi - gap; else hi = lo + gap; }
    if (range.law === 'lognormal90' && lo <= 0) lo = Math.min(gap, hi / 2);
    knob = range; values = [tidy(lo), tidy(hi)];
  }
  // Later literals first, so the earlier spans still hold.
  const out = knob.literals.map((k, i) => [k, values[i]]).sort((a, b) => b[0].span[0] - a[0].span[0]).reduce((t, [k, v]) => setKnob(t, k, v), text);
  return { ...files, [knob.file]: out };
}

export const moved = k => String(k.value) !== String(k.baseline);
