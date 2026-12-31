// Text-level helpers for .omn source. The compiler stays the only authority on
// meaning; this file finds things to highlight, slide and lift.

const TOKEN = /(\/\/[^\n]*)|("(?:[^"\\\n]|\\.)*"?)|(\d+(?:\.\d+)?)|([A-Za-z_][A-Za-z0-9_]*)|([^\sA-Za-z0-9_"]+?)/g;
const KEYWORDS = new Set(('import as let fn pub stochastic policy struct linear enum unit data provide require report check reject xray ' +
  'facts sensor credal because needs introduces if else match return exact always possible estimate now latent').split(' '));
const SOURCES = new Set(['fact', 'guess', 'preference', 'believe', 'update']);
const EPISTEMIC = new Set(['sample', 'scenario', 'decide', 'shadow', 'measure', 'oracle', 'under', 'compare_actions', 'fold',
  'expected', 'probability', 'convert', 'by_scenario', 'assume_prior', 'hidden_at', 'ar1', 'by', 'reached']);

/** Tokens as [start, end, class]. Whitespace and plain names are omitted. */
export function tokens(text) {
  const out = [];
  for (const m of text.matchAll(TOKEN)) {
    let cls = null;
    if (m[1]) cls = 'comment';
    else if (m[2]) cls = 'string';
    else if (m[3]) cls = 'number';
    else if (m[4]) {
      if (KEYWORDS.has(m[4])) cls = 'keyword';
      else if (SOURCES.has(m[4])) cls = 'source';
      else if (EPISTEMIC.has(m[4])) cls = 'epistemic';
      else if (/^[A-Z]/.test(m[4])) cls = 'type';
    }
    if (cls) out.push([m.index, m.index + m[0].length, cls]);
  }
  return out;
}

/** Same length as the source, with comments and strings blanked. */
export function mask(text) {
  return text.replace(/\/\/[^\n]*|"(?:[^"\\\n]|\\.)*"?/g, s => ' '.repeat(s.length));
}

/** Index just past the bracket matching the one at `open`, or -1. */
function closing(masked, open) {
  let depth = 0;
  for (let i = open; i < masked.length; i++) {
    if ('([{'.includes(masked[i])) depth++;
    else if (')]}'.includes(masked[i]) && --depth === 0) return i + 1;
  }
  return -1;
}

/** Spans of the top-level comma-separated arguments of the bracket at `open`. */
function args(masked, open) {
  const end = closing(masked, open);
  if (end < 0) return [];
  const spans = [];
  let depth = 0, from = open + 1;
  for (let i = open; i < end; i++) {
    const c = masked[i];
    if ('([{'.includes(c)) depth++;
    else if (')]}'.includes(c)) depth--;
    if ((c === ',' && depth === 1) || i === end - 1) {
      spans.push([from, i]);
      from = i + 1;
    }
  }
  return spans;
}

/** Report names declared in a file, and the one it asks to draw. */
export function reports(text) {
  const masked = mask(text);
  return {
    names: [...masked.matchAll(/(?:^|[\n;}])\s*report\s+([A-Za-z_]\w*)\s*=/g)].map(m => m[1]),
    drawn: masked.match(/(?:^|[\n;}])\s*xray\s+([A-Za-z_]\w*)\s*;/)?.[1] ?? null,
  };
}

/**
 * A file with checks but no reports has nothing to run or draw. Lift each distinct
 * `under(...)` / `compare_actions(...)` out of its checks into a report, appended after
 * the author's text so that every original byte offset still holds.
 */
export function lens(text) {
  if (reports(text).names.length) return null;
  const masked = mask(text);
  const seen = new Set(), found = [];
  for (const m of masked.matchAll(/\bcheck\s+\w+\s+([A-Za-z_]\w*)\s*\{/g)) {
    const open = m.index + m[0].length - 1, end = closing(masked, open);
    if (end < 0) continue;
    const calls = /\b(?:under|compare_actions)\s*\(/g;
    calls.lastIndex = open;
    let nth = 0;
    for (let c; (c = calls.exec(masked)) && c.index < end;) {
      const stop = closing(masked, c.index + c[0].length - 1);
      if (stop < 0) break;
      calls.lastIndex = stop;
      const expr = text.slice(c.index, stop).replace(/\s+/g, ' ');
      if (seen.has(expr)) continue;
      seen.add(expr);
      found.push({ name: nth++ ? `${m[1]}_${nth}` : m[1], expr });
    }
  }
  if (!found.length) return null;
  const added = found.map(f => `report ${f.name} = ${f.expr};`).join('\n');
  return { reports: found, added, text: `${text.replace(/\n?$/, '\n')}\n${added}\n` };
}

// `0.65`, `1/3`, `14.Days` or `200.USD / 1.Seat`. Not `1/3.USD`, which divides by three dollars.
const NUMBER = String.raw`^\s*(-?\s*\d+(?:\.\d+)?)`;
const PLAIN = new RegExp(String.raw`${NUMBER}(\s*\/\s*\d+(?:\.\d+)?)?\s*$`);
const MEASURED = new RegExp(String.raw`${NUMBER}\s*\.\s*([A-Za-z]\w*)(?:\s*\/\s*1(?:\.0+)?\s*\.\s*([A-Za-z]\w*))?\s*$`);

/** Every marked source: its kind, its words, the `let` or match arm it fills, and the function around it. */
export function markers(text) {
  const masked = mask(text), scopes = [];
  // `needs { Data<Calls> }` in a signature is not where the body starts.
  const plain = masked.replace(/\b(?:needs|introduces)\s*\{[^}]*\}/g, s => ' '.repeat(s.length));
  for (const m of plain.matchAll(/\b(?:fn|sensor|policy)\s+([A-Za-z_]\w*)[^{;]*\{/g)) scopes.push([m.index, closing(masked, m.index + m[0].length - 1), m[1]]);
  for (const m of masked.matchAll(/\breport\s+([A-Za-z_]\w*)\s*=[^;]*/g)) scopes.push([m.index, m.index + m[0].length, m[1]]);
  return [...masked.matchAll(/\b(fact|guess|preference)\s*\(/g)].flatMap(m => {
    const open = m.index + m[0].length - 1, spans = args(masked, open);
    if (spans.length < 2) return [];
    const before = masked.slice(0, m.index).match(/(?:let\s+([A-Za-z_]\w*)(?:\s*:[^=;]*)?\s*=\s*|([A-Z]\w*)\s*=>\s*)$/);
    return [{
      kind: m[1], name: before?.[1] ?? before?.[2] ?? null, scope: scopes.findLast(([a, b]) => a < m.index && m.index < b)?.[2] ?? null,
      note: text.slice(...spans[1]).trim().replace(/^"|"$/g, ''), call: [m.index, closing(masked, open)], body: spans[0], text: text.slice(...spans[0]).trim(),
    }];
  });
}

/** `guess(simplex([0.3, 0.7]), "why")`: weights that must keep summing to one. */
export function simplexes(file, text) {
  const masked = mask(text);
  return markers(text).filter(m => m.kind !== 'fact').flatMap(m => {
    const head = /^\s*simplex\s*\(\s*\[/.exec(masked.slice(...m.body));
    if (!head) return [];
    const open = m.body[0] + head[0].length - 1, spans = args(masked, open), lits = spans.map(s => PLAIN.exec(masked.slice(...s)));
    if (lits.length < 2 || lits.some(l => !l)) return [];
    const values = lits.map(l => Number(l[1]) / (l[2] ? Number(l[2].replace(/[\s/]/g, '')) : 1));
    return [{ file, kind: m.kind, name: m.name, scope: m.scope, note: m.note, call: m.call, span: [open + 1, spans.at(-1)[1]], values }];
  });
}

/** What the arguments of a law mean, in order. */
const PARTS = { uniform: ['lo', 'hi'], lognormal90: ['lo', 'hi'], normal: ['mean', 'variance'] };

/** Numeric `guess(...)` and `preference(...)` literals that a slider can move. */
export function knobs(file, text) {
  const masked = mask(text), out = [];
  for (const m of markers(text)) {
    if (m.kind === 'fact') continue;
    const { name, scope, note, call } = m, spans = [m.body];
    const law = masked.slice(...spans[0]).match(/^\s*(uniform|lognormal90|normal|triangular)\s*\(/i);
    const add = (span, part, nth) => {
      const body = masked.slice(...span), plain = PLAIN.exec(body), lit = plain ?? MEASURED.exec(body);
      if (!lit) return;
      const over = plain?.[2] ?? '', unit = plain ? '' : [lit[2], lit[3]].filter(Boolean).join('/');
      const value = Number(lit[1].replace(/\s/g, '')) / (over ? Number(over.replace(/[\s/]/g, '')) : 1);
      const from = span[0] + body.length - body.trimStart().length;
      out.push({ file, kind: m.kind, name, scope, part, law: law?.[1].toLowerCase() ?? null, role: law ? PARTS[law[1].toLowerCase()]?.[nth] ?? String(nth + 1) : null, whole: !law, note, unit, value, call, span: [from, from + (lit[1] + over).length], ...range(value, unit, !over && !lit[1].includes('.')) });
    };
    if (law) {
      args(masked, spans[0][0] + law[0].length - 1).forEach((s, i) => add(s, `${law[1].toLowerCase()} ${i + 1}`, i));
    } else add(spans[0], name ? null : slot(masked, call[0]));
  }
  return out.map((k, nth) => ({ ...k, nth }));
}

/** For an unnamed argument of a law or grid, which one it is: `Beta 2`. */
function slot(masked, at) {
  let depth = 0, nth = 1;
  for (let i = at - 1; i >= 0; i--) {
    const c = masked[i];
    if (')]}'.includes(c)) depth++;
    else if ('([{'.includes(c)) {
      if (depth--) continue;
      const callee = c === '(' && /([A-Z]\w*)\s*$/.exec(masked.slice(0, i))?.[1];
      return callee && callee !== 'Bernoulli' ? `${callee} ${nth}` : null;
    } else if (c === ',' && !depth) nth++;
  }
  return null;
}

export function range(value, unit, whole) {
  if (!unit && value > 0 && value < 1) return { min: 0.01, max: 0.99, step: 0.01 };
  if (value < 0) return { min: nice(value * 3), max: 0, step: nice(-value / 50) };
  if (whole && !unit) return { min: value ? 1 : 0, max: Math.max(10, nice(value * 3)), step: 1 };
  if (whole) return { min: 0, max: nice(Math.max(value * 3, 10)), step: value >= 1000 ? nice(value / 100) : 1 };
  return { min: nice(value / 10), max: nice(value * 3), step: nice(value / 100) };
}

/** Rounds to 1, 2 or 5 times a power of ten, keeping the sign. */
export function nice(x) {
  if (!x) return 0;
  const p = 10 ** Math.floor(Math.log10(Math.abs(x)) + 1e-9), r = Math.abs(x) / p;
  return Math.sign(x) * Number(((r <= 1.01 ? 1 : r <= 2.01 ? 2 : r <= 5.01 ? 5 : 10) * p).toPrecision(3));
}

export function setKnob(text, knob, value) {
  return text.slice(0, knob.span[0]) + String(Number(Number(value).toPrecision(8))) + text.slice(knob.span[1]);
}

// Diagnostics and graph sites count UTF-8 bytes; the editor counts UTF-16 units.
const encoder = new TextEncoder();
export function charAt(text, byte) {
  if (encoder.encode(text).length === text.length) return byte;
  let b = 0, i = 0;
  while (i < text.length && b < byte) {
    const c = text.codePointAt(i);
    b += c < 0x80 ? 1 : c < 0x800 ? 2 : c < 0x10000 ? 3 : 4;
    i += c > 0xffff ? 2 : 1;
  }
  return i;
}

/** `file.omn:12..40` to a character span in that file. */
export function site(files, text) {
  const m = /^(.*):(\d+)\.\.(\d+)$/.exec(text ?? '');
  if (!m || files[m[1]] == null) return null;
  const src = files[m[1]], start = charAt(src, +m[2]), end = charAt(src, +m[3]);
  return start >= src.length ? null : { file: m[1], start, end, text: src.slice(start, end) };
}
