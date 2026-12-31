// How the kit writes numbers. Pure, so it runs in Node as well.
const minus = text => /[1-9]/.test(text) ? text.replace('-', '−') : text.replace('-', '');
const plain = (x, digits) => minus(x.toLocaleString('en-US', { maximumFractionDigits: digits }));
const DATE = { month: 'short', day: 'numeric', year: 'numeric', timeZone: 'UTC' };
export const isDate = v => typeof v === 'string' && /^\d{4}-\d\d-\d\d$/.test(v);
export const showDate = v => new Date(isDate(v) ? Date.parse(v) : v).toLocaleDateString('en-US', DATE);
export const isoDate = ms => new Date(ms).toISOString().slice(0, 10);

/** `1.84M`, `612k`, `18k`: three digits at most. */
export function compact(x) {
  const a = Math.abs(x), [by, tail] = a >= 999.5e6 ? [1e9, 'B'] : a >= 999.5e3 ? [1e6, 'M'] : a >= 1e3 ? [1e3, 'k'] : [1, ''], v = x / by;
  return plain(v, Math.abs(v) >= 99.95 ? 0 : Math.abs(v) >= 9.995 ? 1 : 2) + tail;
}
export function number(x) {
  const a = Math.abs(x);
  if (a && a < 1e-4) return minus(x.toExponential(1));
  return plain(x, a >= 1000 ? 0 : a >= 100 ? 1 : a >= 1 ? 2 : a >= 0.01 ? 3 : 4);
}
/** A share as the model holds it: 33.5%, 0.25%. */
export const percent = x => `${plain(x * 100, Math.abs(x) >= 0.1 ? 1 : 2)}%`;
/** A probability estimated from worlds, which never deserves a decimal except at the ends. */
export const chance = x => x == null ? '–' : x <= 0 ? '0%' : x >= 1 ? '100%' : x < 0.005 ? '<1%' : x > 0.995 ? '>99%' : `${Math.round(x * 100)}%`;
const money = body => body.startsWith('−') ? `−$${body.slice(1)}` : `$${body}`;
const currency = x => money(Math.abs(x) >= 1e5 ? compact(x) : plain(x, Math.abs(x) < 100 && x % 1 ? 2 : 0));

/** `Seat` to `seats`, `AfterTax<USD>` to nothing, since its values wear a dollar sign. */
export function unitWord(unit, value = 2) {
  if (!unit || /^(Number|Real|Rat|Int|Prob|Date|Bool)$/.test(unit) || /USD/.test(unit) && !unit.includes('/')) return '';
  const [top, bottom] = unit.split('/').map(u => u.replace(/^\w+\./, '').toLowerCase()), one = w => w.replace(/s$/, ''), many = w => /s$/.test(w) ? w : `${w}s`;
  const head = /usd/.test(top) ? '' : value === 1 ? one(top) : many(top);
  return bottom ? `${head}/${one(bottom)}` : head;
}
/** The format a unit asks for when the author names none. */
export const formatOf = (unit, format) => format ?? (/USD/.test(unit ?? '') ? 'currency' : unit === 'Date' ? 'date' : unit === 'Prob' ? 'percent' : 'number');

/** One value in words. `format` is a name, or a function of the value. */
export function show(value, { format, unit, bare = false } = {}) {
  if (value == null) return '–';
  if (typeof format === 'function') return format(value);
  if (isDate(value)) return showDate(value);
  if (typeof value === 'string') return value;
  const kind = formatOf(unit, format), word = bare ? '' : unitWord(unit, value), join = word.startsWith('/') ? word : word && ` ${word}`;
  if (kind === 'date') return showDate(value);
  if (kind === 'percent') return percent(value);
  if (kind === 'currency') return currency(value) + join;
  if (kind === 'compact') return (/USD/.test(unit ?? '') ? money(compact(value)) : compact(value)) + join;
  return number(value) + join;
}
/** An axis label: always short, never with its unit's word. */
export function tick(value, { format, unit } = {}) {
  if (typeof format === 'function') return format(value);
  const kind = formatOf(unit, format);
  return kind === 'currency' ? money(Math.abs(value) >= 1e4 ? compact(value) : plain(value, 0)) : kind === 'percent' ? percent(value) : Math.abs(value) >= 1e4 ? compact(value) : number(value);
}
/** A change, signed. Dates change by days. */
export function shiftText(by, options = {}) {
  if (by == null) return '';
  const sign = by > 0 ? '+' : by < 0 ? '−' : '±', size = Math.abs(by);
  if (options.unit === 'Date' || options.format === 'date') return `${sign}${Math.round(size / 864e5)} days`;
  if (options.format === 'percent' || options.format === 'chance') return `${sign}${plain(size * 100, size < 0.1 ? 1 : 0)} pts`;
  return `${sign}${show(size, options)}`;
}
/** Reads what a person types: `$1.2M`, `35%`, `6k`, `2031-06-01`. NaN when it is none of these. */
export function parse(text, { format, unit } = {}) {
  const raw = text.trim();
  if (formatOf(unit, format) === 'date') return Date.parse(isDate(raw) ? raw : `${raw} UTC`);
  const m = /^([-−+]?)\s*\$?\s*([\d,]*\.?\d+)\s*([kKmMbB%]?)/.exec(raw);
  if (!m) return NaN;
  const by = { k: 1e3, m: 1e6, b: 1e9, '%': 0.01 }[m[3].toLowerCase()] ?? (formatOf(unit, format) === 'percent' ? 0.01 : 1);
  return Number((Number(m[2].replace(/,/g, '')) * by * (/[-−]/.test(m[1]) ? -1 : 1)).toPrecision(12));
}
/** `tax_rate` to `Tax rate`. */
export const humanize = name => { const words = name.replace(/_/g, ' ').replace(/([a-z])([A-Z])/g, (_, a, b) => `${a} ${b.toLowerCase()}`); return words[0].toUpperCase() + words.slice(1); };
