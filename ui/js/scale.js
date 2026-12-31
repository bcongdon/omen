// What the panels share: grouping rows, placing values on an axis, and choosing ticks.
import { num } from './dom.js';

const DAY = 864e5;

export const group = (rows, key) => {
  const out = new Map();
  for (const r of rows) (out.get(key(r)) ?? out.set(key(r), []).get(key(r))).push(r);
  return out;
};
/** A row's scenario, or nothing when there is only one. */
export const where = r => r.stratum.length ? r.stratum.map(x => x.split('.').pop()).join(', ') : '';
/** The ranking behind a row: its own scenario's, or the one a robust rule makes across scenarios. */
export const rankingOf = (report, row) => report.rankings.find(r => r.root === row.root && (!r.stratum.length || r.stratum.join() === row.stratum.join()));
export const isDate = v => typeof v === 'string' && /^\d{4}-\d\d-\d\d$/.test(v);
export const place = v => typeof v === 'number' ? v : isDate(v) ? Date.parse(v) : null;
const format = options => ms => new Date(ms).toLocaleDateString('en-US', { ...options, timeZone: 'UTC' });
export const day = format({ month: 'short', day: 'numeric', year: 'numeric' });
const dayMonth = format({ month: 'short', day: 'numeric' }), month = format({ month: 'short' }), monthYear = format({ month: 'short', year: 'numeric' });

export function ticks(lo, hi, most = 7) {
  const raw = (hi - lo || 1) / most, p = 10 ** Math.floor(Math.log10(raw)), step = [1, 2, 5, 10].find(m => m * p >= raw) * p, out = [];
  for (let i = Math.ceil(lo / step - 1e-9); i * step <= hi + step * 1e-6; i++) out.push(i * step || 0);
  return out;
}

/** Whether whole numbers are calendar years, which take no thousands separator. */
export const years = (lo, hi) => Number.isInteger(lo) && Number.isInteger(hi) && lo >= 1500 && hi <= 2500 && hi - lo <= 400;
/** A time on an axis from `lo` to `hi`, in words. */
export const moment = (v, dates, lo, hi) => dates ? day(v) : years(lo, hi) ? String(v) : num(v);

/** Ticks for a time axis as [position, label], on calendar boundaries when the times are dates. */
export function timeTicks(lo, hi, dates, most) {
  if (!dates) return years(lo, hi) ? ticks(lo, hi, Math.min(most, hi - lo)).map(t => [t, String(t)]) : ticks(lo, hi, most).map(t => [t, num(t)]);
  const days = (hi - lo) / DAY, out = [];
  if (days < 62) {
    const step = [1, 2, 7, 14, 28].find(d => days / d <= most) ?? 28;
    for (let t = lo; t <= hi; t += step * DAY) out.push([t, dayMonth(t)]);
    return out;
  }
  const step = [1, 2, 3, 6, 12, 24, 60, 120, 240].find(m => days / 30.44 / m <= most) ?? 600, from = new Date(lo);
  for (let i = Math.ceil((from.getUTCFullYear() * 12 + from.getUTCMonth() + (from.getUTCDate() > 1)) / step) * step; ; i += step) {
    const t = Date.UTC(Math.floor(i / 12), i % 12, 1);
    if (t > hi) return out;
    out.push([t, step >= 12 ? String(Math.floor(i / 12)) : i % 12 && out.length ? month(t) : monthYear(t)]);
  }
}
