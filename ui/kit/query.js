// `model`: questions a page may ask of a run, by the short names its author knows.
//
// A question with a wrong name returns null and leaves a line in `problems`, which the page shows. A
// question about a run that has not finished returns null and says nothing.
import { below, lawOf, place, prob, quantile } from './dist.js';
import { moved, resolve } from './knobs.js';
import { humanize } from './format.js';
import { mask, markers } from '../js/source.js';

const list = names => names.map(n => `\`${n}\``).join(', ') || 'none';
/** The members of a row's scenario: `Demand=Soft` is `Soft`. */
export const strata = row => row.stratum.map(s => s.split('=').pop());
export const stratumName = row => strata(row).join(', ');
const within = (row, wanted) => wanted == null || stratumName(row) === wanted || row.stratum.some(s => s === wanted || s.endsWith(`.${wanted}`) || s.split('=').pop() === wanted);
const day = v => typeof v === 'string' ? place(v) ?? v : v;
const KINDS = ['Guess', 'Preference', 'Calibrated', 'Fact'];

export class Model {
  /**
   * `report` is the run on show, `was` the same run of the unedited model, and `full` the last run that was
   * not a draft, which alone has sweeps. `roots` are the names of the reports the source declares.
   */
  constructor({ report = null, was = null, full = report, files = {}, knobs = [], roots = [], labels = {}, hues = {}, draft = false }) {
    Object.assign(this, { report, was, full, files, knobs, roots, labels, hues, draft });
    this.problems = new Set();
    this.quiet = false;
  }
  complain(text) { if (!this.quiet) this.problems.add(text); return null; }

  // ---- Names ----

  /** The full ID of a report, from its short name, `file.name` or the ID itself. */
  id(root) {
    const name = String(root).replace(/^report:/, ''), short = name.split('.').pop();
    if (!this.roots.includes(short)) return this.complain(`No report is called \`${root}\`. This model reports ${list(this.roots)}.`);
    const all = [...this.report?.outcomes ?? [], ...this.report?.trajectories ?? []].map(o => o.root);
    return all.find(id => id === `report:${name}`) ?? all.find(id => id.split('.').pop() === short) ?? null;
  }
  /** What to call a policy, report, scenario or assumption on the page. Policies that tie come joined by "or". */
  label(name) { return this.labels[name] ?? (String(name).includes(' or ') ? name.split(' or ').map(n => this.labels[n] ?? n).join(' or ') : name); }
  /** A fund's name and its share of stocks can share a word, so `knob:Growth` names only the assumption. */
  labelOf(knob) { return this.labels[`knob:${knob.ref}`] ?? this.labels[knob.ref] ?? this.labels[knob.name] ?? (knob.name ? humanize(knob.name) : humanize(knob.note)); }

  // ---- Outcomes ----

  outcomes(root, { stratum, policy } = {}, from = this.report) {
    const id = this.id(root);
    const all = from?.outcomes.filter(o => o.root === id) ?? [], rows = all.filter(o => within(o, stratum));
    if (id && all.length && !rows.length) this.complain(`\`${root}\` has no scenario \`${stratum}\`. It has ${list(this.strata(root))}.`);
    if (policy == null) return rows;
    const picked = rows.filter(o => o.policy === policy || this.labels[o.policy] === policy);
    if (rows.length && !picked.length) this.complain(`\`${root}\` has no policy \`${policy}\`. It has ${list(this.policies(root))}.`);
    return picked;
  }
  /** One outcome. Scenarios are never pooled, so a page must say which it means. */
  outcome(root, options = {}, from = this.report) {
    const rows = this.outcomes(root, options, from);
    if (rows.length < 2) return rows[0] ?? null;
    const missing = [new Set(rows.map(stratumName)).size > 1 && `a \`stratum\` (${list(this.strata(root))})`, new Set(rows.map(o => o.policy)).size > 1 && `a \`policy\` (${list(this.policies(root))})`].filter(Boolean);
    return this.complain(`\`${root}\` has ${rows.length} outcomes. Name ${missing.join(' and ')}.`);
  }
  trajectories(root, { stratum, policy } = {}, from = this.report) {
    const id = this.id(root);
    return from?.trajectories.filter(t => t.root === id && within(t, stratum) && (policy == null || t.policy === policy)) ?? [];
  }
  policies(root) {
    const id = this.id(root);
    return [...new Set([...this.report?.outcomes ?? [], ...this.report?.trajectories ?? []].filter(o => o.root === id && o.policy != null).map(o => o.policy))];
  }
  /** Scenarios of a report in declared order. Empty when there is only one world view. */
  strata(root) {
    const id = this.id(root);
    return [...new Set([...this.report?.outcomes ?? [], ...this.report?.trajectories ?? []].filter(o => o.root === id && o.stratum.length).map(stratumName))];
  }

  /** `mean`, `se`, `p05` or any other percentile, `completed`, `pending`, or `best`. */
  stat(root, stat, options = {}, from = this.report) {
    if (stat === 'best') return from === this.report ? this.best(root, options) : null;
    const o = this.outcome(root, options, from);
    if (!o) return null;
    if (stat === 'mean' || stat === 'se' || stat === 'pending') return o[stat];
    if (stat === 'completed') return o.completedMass ?? 1;
    const p = /^p(\d{1,2}(?:\.\d+)?)$/.exec(stat);
    if (!p) return this.complain(`No statistic is called \`${stat}\`. Use \`mean\`, \`se\`, \`p50\` or another percentile, \`completed\`, \`pending\` or \`best\`.`);
    const share = Number(p[1]) / 100, exact = o.quantiles.find(q => q.p === share && !q.conditional);
    if (exact) return exact.value;
    const law = lawOf(o), at = law && !law.names ? quantile(law, share) : null;
    return at != null && law.dates ? new Date(Math.round(at / 864e5) * 864e5).toISOString().slice(0, 10) : at;
  }
  /** `P(outcome op value)`, over all worlds. */
  prob(root, op, value, options = {}, from = this.report) {
    const o = this.outcome(root, options, from), law = lawOf(o);
    if (!law) return o?.unit === 'Bool' && o.mean != null ? (op === '==') === (value === true || value === 1) ? o.mean : 1 - o.mean : null;
    return prob(law, op, value) ?? this.complain(`\`prob\` cannot compare \`${root}\` ${op} \`${value}\`.`);
  }
  ranking(root, { stratum } = {}, from = this.report) {
    const id = this.id(root), rows = from?.rankings.filter(r => r.root === id) ?? [];
    return rows.find(r => r.stratum.length && within(r, stratum) && stratum != null) ?? rows.find(r => !r.stratum.length) ?? (rows.length === 1 ? rows[0] : null);
  }
  rankings(root, { stratum } = {}, from = this.report) {
    const id = this.id(root);
    return from?.rankings.filter(r => r.root === id && (!r.stratum.length || within(r, stratum))) ?? [];
  }
  /** The chosen policy, or several joined by "or" where they tie. */
  best(root, options = {}, from = this.report) {
    const ranking = this.ranking(root, options, from);
    if (!ranking) return this.report && this.id(root) && !this.rankings(root).length ? this.complain(`\`${root}\` ranks no policies, so it has no best one.`) : null;
    return ranking.best.map(p => this.label(p)).join(' or ') || null;
  }
  /** How `a` does against `b` in the same worlds. */
  delta(root, a, b, { stratum } = {}) {
    const id = this.id(root), rows = this.report?.deltas.filter(d => d.root === id && within(d, stratum)) ?? [];
    for (const name of [a, b]) if (rows.length && !this.policies(root).includes(name)) return this.complain(`\`${root}\` has no policy \`${name}\`. It has ${list(this.policies(root))}.`);
    if (new Set(rows.map(stratumName)).size > 1) return this.complain(`\`${root}\` has scenarios. Name a \`stratum\` (${list(this.strata(root))}).`);
    const as = rows.find(d => d.a === a && d.b === b), back = rows.find(d => d.a === b && d.b === a), flip = v => v == null ? null : -v || 0;
    if (as) return { mean: as.mean, se: as.se, win: as.win, tie: as.tie, loss: as.win == null ? null : Math.max(0, 1 - as.win - as.tie) };
    if (back) return { mean: flip(back.mean), se: back.se, win: back.win == null ? null : Math.max(0, 1 - back.win - back.tie), tie: back.tie, loss: back.win };
    // The engine pairs only the best policy with the others.
    const [x, y] = [a, b].map(policy => this.outcome(root, { stratum, policy })?.mean);
    return x == null || y == null ? null : { mean: x - y, se: null, win: null, tie: null, loss: null };
  }
  /** How far a statistic moved from the model as it was written. Days, for a date. */
  shift(root, stat, options = {}) {
    if (!this.was || stat === 'best') return null;
    const now = day(this.stat(root, stat, options)), then = day(this.stat(root, stat, options, this.was));
    return typeof now === 'number' && typeof then === 'number' ? now - then : null;
  }

  // ---- Assumptions ----

  knob(ref) {
    const { knob, problem } = resolve(this.knobs, ref);
    if (!knob) return this.complain(problem);
    return { ...knob, edited: moved(knob), flips: this.flips(knob) };
  }
  /** The ledger row an assumption feeds. */
  source(knob) {
    const stem = knob.file.replace(/\.omn$/, '').split('/').pop(), owners = [knob.scope, knob.name].filter(Boolean).map(n => `${stem}.${n}`);
    return (this.full ?? this.report)?.sources.find(s => s.detail === knob.note && owners.includes(s.id.split('#')[0]))?.id ?? null;
  }
  knobOf(source) { return this.knobs.find(k => this.source(k) === source) ?? null; }
  /** Where a constant would change the choice, by report. A draft tries none, so these are the last full run's. */
  flips(knob, root) {
    const source = this.source(knob), id = root && this.id(root);
    const rows = (this.full?.leverage ?? []).filter(l => l.source === source && (!id || l.root === id));
    return rows.flatMap(l => l.flips.map(f => {
      const best = this.full.rankings.find(r => r.root === l.root && (!r.stratum.length || r.stratum.join() === l.stratum.join()))?.best ?? [];
      return { root: l.root, stratum: stratumName(l), lo: f.lo, hi: f.hi, at: (f.lo + f.hi) / 2, value: f.value, from: best.includes(f.b) ? f.b : f.a, to: best.includes(f.b) ? f.a : f.b, near: best.includes(f.a) || best.includes(f.b) };
    }));
  }
  /** What a source says in the source text, cut to its literal. */
  literal(source) {
    const [owner] = source.id.split('#'), name = owner.split('.').pop();
    for (const text of Object.values(this.files)) {
      const mark = markers(text).find(m => m.note === source.detail && [m.name, m.scope].includes(name));
      if (mark) return mark.text.replace(/\s+/g, ' ');
      const plain = new RegExp(`\\blet\\s+${name}\\b[^=;]*=\\s*([^;]*);`).exec(mask(text));
      if (plain) return plain[1].trim().replace(/\s+/g, ' ');
    }
    return null;
  }
  /** What a report rests on: its ledger rows, how many of each standing, and what matters most. */
  provenance(root, options = {}) {
    const id = this.id(root), wanted = new Set(this.outcomes(root, options).flatMap(o => o.sources));
    const all = this.report?.sources ?? [], sources = (wanted.size ? all.filter(s => wanted.has(s.id)) : all).filter(s => s.kind !== 'Decision');
    const counts = Object.fromEntries(KINDS.map(k => [k, sources.filter(s => s.kind === k).length]).filter(([, n]) => n));
    return { sources, counts, dominantStanding: KINDS.find(k => counts[k]) ?? null, stale: sources.some(s => s.stale), topLevers: this.levers(id).slice(0, 3) };
  }
  /** Inputs by what knowing them is worth, and constants by how near they are to changing the choice. */
  levers(root) {
    const id = root && this.id(root), rows = (this.full?.leverage ?? []).filter(l => !id || l.root === id), out = [];
    for (const [source, own] of Map.groupBy(rows, l => l.source)) {
      const knob = this.knobOf(source), told = own.filter(l => l.evpi != null), top = told.toSorted((a, b) => b.evpi - a.evpi)[0] ?? null;
      const flips = knob ? own.flatMap(l => this.flips(knob, l.root)).filter((f, i, all) => all.findIndex(o => o.root === f.root && o.lo === f.lo && o.to === f.to) === i) : [];
      const ledger = this.full.sources.find(s => s.id === source), fallback = source.split('#')[0].split('.').pop();
      const near = Math.min(...flips.filter(f => f.near).map(f => Math.abs(Math.log((f.at || 1e-9) / (f.value || 1e-9)))));
      out.push({ source, knob, ledger, label: knob ? this.labelOf(knob) : this.labels[fallback] ?? humanize(fallback), kind: ledger?.kind ?? (source.endsWith('#body') ? 'Chance' : 'Scenario'), root: top?.root ?? flips[0]?.root ?? own[0].root, evpi: top?.evpi ?? null, lower: top?.lower ?? null, upper: top?.upper ?? null, unit: own[0].unit, action: top?.action ?? own[0].action, flips, near, sweep: own.find(l => l.sweep)?.sweep ?? null });
    }
    const worth = l => l.action === 'Research' ? l.evpi : 0;
    return out.sort((a, b) => worth(b) - worth(a) || a.near - b.near);
  }
}
export { below, lawOf };
