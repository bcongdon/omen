// Dashboard panels, each a pure function from a RunReport to DOM.
import { h, hover, num, pct, brief, clip, unitOf } from './dom.js';
import { day, group, isDate, place, rankingOf, ticks, where } from './scale.js';
import { fans, trajectories, trajectoryKey } from './trajectory.js';

const empty = text => h('p.empty', null, text);
export const chip = kind => h(`span.chip.f-${kind.toLowerCase()}`, null, h('i'), kind);
const times196 = 1.96;

const outcomeKey = o => [o.root, o.stratum.join(), o.policy].join('|');
/** The number a row is compared on: its mean, or its median completion date. */
const centre = o => o.mean ?? place((o.quantiles.find(q => q.p === 0.5 && q.conditional) ?? o.quantiles.find(q => q.p === 0.5))?.value);
/** What to remember of a report on the unedited model, to draw behind later ones. */
export const baseline = report => new Map([
  ...report.outcomes.map(o => [outcomeKey(o), centre(o)]),
  ...trajectories(report).map(t => [trajectoryKey(t), t.steps.map(({ x, p50 }) => ({ x, p50 }))]),
]);

export function outcomes(report, { baseline }) {
  const over = fans(report, { baseline });
  if (!report.outcomes.length) return over.length ? over : [empty('This run reported no outcomes.')];
  return [...over, ...[...group(report.outcomes, o => o.root)].map(([root, rows]) => {
    const unit = unitOf(rows[0].unit);
    const values = rows.flatMap(o => [...o.quantiles.map(q => place(q.value)), o.mean, baseline && baseline.get(outcomeKey(o))]).filter(v => v != null);
    const dates = rows.some(o => o.quantiles.some(q => isDate(q.value)));
    let lo = Math.min(...values), hi = Math.max(...values);
    const pad = (hi - lo || Math.abs(hi) || 1) * 0.04;
    lo -= pad; hi += pad;
    const x = v => `${(v - lo) / (hi - lo) * 100}%`, show = v => v == null ? 'n/a' : dates ? day(v) : num(v);
    const marks = !values.length ? [] : dates ? Array.from({ length: 5 }, (_, i) => lo + (hi - lo) * i / 4) : ticks(lo, hi);
    const strata = group(rows, where);
    return h('section.block', null,
      h('h3', null, brief(root), unit && !dates && h('span.dim', null, ` ${unit}`)),
      h('p.key', null, h('span', null, h('i.k-line'), '5–95%'), h('span', null, h('i.k-box'), '25–75%'), h('span', null, h('i.k-mid'), 'median'), !dates && h('span', null, h('i.k-dot'), 'mean'), baseline && h('span', null, h('i.k-ghost'), 'before your edits')),
      h('div.strata', null, [...strata].map(([name, list]) => h('div.stratum', null,
        name && h('h4', { title: 'A scenario has no probability, so strata are never averaged together' }, name),
        list.map(o => row(o)),
        h('div.orow.axis', null, h('span'), h('div.plot', null, marks.map(t => h('span', { style: `left:${x(t)}` }, dates ? day(t).replace(/, \d+$/, '') : num(t)))), h('span'))))),
      h('details', null, h('summary', null, 'Table'), table(rows, dates)));

    function row(o) {
      const rank = rankingOf(report, o), best = rank?.best.includes(o.policy);
      const bands = o.horizon ? [true, false] : [false];
      const q = c => Object.fromEntries(o.quantiles.filter(k => k.conditional === c).map(k => [k.p, k]));
      const was = baseline?.get(outcomeKey(o));
      return bands.map(conditional => {
        const at = q(conditional), v = p => place(at[p]?.value);
        if (conditional && !Object.keys(at).length) return null;
        const label = o.policy ?? (bands.length > 1 ? (conditional ? 'If completed' : 'All worlds') : 'All worlds');
        const end = v(0.95) ?? (at[0.95]?.pending ? hi : null), top = v(0.75) ?? (at[0.75]?.pending ? hi : null);
        const plot = h('div.plot', null, marks.map(t => h('i.grid', { style: `left:${x(t)}` })),
          v(0.05) != null && end != null && h(`i.whisker${at[0.95]?.pending ? '.open' : ''}`, { style: `left:${x(v(0.05))};right:calc(100% - ${x(end)})` }),
          v(0.25) != null && top != null && h('i.boxy', { style: `left:${x(v(0.25))};right:calc(100% - ${x(top)})` }),
          v(0.5) != null && h('i.median', { style: `left:${x(v(0.5))}` }), o.mean != null && h('i.dot', { style: `left:${x(o.mean)}` }),
          was != null && h('i.ghost', { style: `left:${x(was)}` }));
        hover(plot, () => [h('b', null, `${name(o)}${label}`), ...[0.05, 0.25, 0.5, 0.75, 0.95].filter(p => at[p]).map(p => h('div.pair', null, h('span', null, `p${String(p * 100).padStart(2, '0')}`), h('span', null, at[p].pending ? 'still pending' : show(v(p)) + (dates ? '' : ` ${unit}`)))),
          o.mean != null && h('div.pair', null, h('span', null, 'mean'), h('span', null, `${num(o.mean)} ± ${num(o.se)}`)), was != null && h('div.pair', null, h('span', null, 'before'), h('span', null, show(was)))].filter(Boolean));
        const shift = was != null && centre(o) != null ? centre(o) - was : null;
        return h(`div.orow${best ? '.best' : rank ? '' : '.solo'}`, null, h('span.who', { title: label }, label, best && h('em', null, 'chosen')), plot,
          h('span.stat', null, o.mean != null ? [h('b', null, num(o.mean)), h('small', null, ` ± ${num(o.se)}`)] : h('b', null, show(v(0.5))),
            shift ? h('small.shift', null, dates ? `${shift > 0 ? '+' : '−'}${Math.abs(Math.round(shift / 864e5))} d` : `${shift > 0 ? '+' : ''}${num(shift)}`) : null));
      }).concat(o.pending != null ? h('div.orow', null, h('span.who', null, `Done by ${day(Date.parse(o.horizon))}`),
        h('div.mass', null, h('i', { style: `flex:${o.completedMass}` }), o.pending > 0 && h('i.late', { style: `flex:${o.pending}` })),
        h('span.stat', null, h('b', null, pct(o.completedMass, 1)), o.pending > 0 && h('span.pill.warn', null, `◷ ${pct(o.pending, 1)} pending`))) : []);
    }
    function name(o) { return where(o) ? `${where(o)} · ` : ''; }
  })];
}

function table(rows, dates) {
  const ps = [...new Set(rows.flatMap(o => o.quantiles.map(q => q.p)))];
  return h('div.scroll', null, h('table', null, h('thead', null, h('tr', null, ['Scenario', 'Policy', ...(dates ? [] : ['Mean', 'SE']), ...ps.map(p => `p${String(p * 100).padStart(2, '0')}`), 'Pending'].map(t => h('th', null, t)))),
    h('tbody', null, rows.map(o => h('tr', null, h('td', null, where(o) || 'all'), h('td', null, o.policy ?? '–'), !dates && [h('td', null, num(o.mean)), h('td', null, num(o.se))],
      ps.map(p => { const q = o.quantiles.find(k => k.p === p && !k.conditional); return h('td', null, q?.pending ? 'pending' : num(q?.value)); }), h('td', null, o.pending == null ? '–' : pct(o.pending, 1)))))));
}

const RULES = {
  EU: ['expected value', 1], Maximin: ['worst scenario, higher is better', 1], MinimaxRegret: ['largest regret, lower is better', -1],
  EAdmissible: ['best under some admissible prior', 1], CVaR: ['tail average, higher is better', 1],
};

export function decisions(report) {
  if (!report.rankings.length) return [empty('No report here ranks policies. Use `under(...)` or `compare_actions(...)` to compare them.')];
  return [h('div.cards', null, report.rankings.map(r => {
    const [meaning, sign] = RULES[r.rule] ?? ['score', 1], scores = r.scores.map(s => s.score).filter(v => v != null);
    const lo = Math.min(0, ...scores), hi = Math.max(0, ...scores), w = v => (v - lo) / (hi - lo || 1) * 100;
    const unit = unitOf(report.outcomes.find(o => o.root === r.root)?.unit);
    return h('article.decision', null, h('h3', null, brief(r.root), where(r) && h('span.dim', null, ` · ${where(r)}`)),
      h('div.verdict', null, h('span.crown', { 'aria-hidden': 'true' }, '▶'), h('div', null, h('b', null, r.best.length ? r.best.join('  or  ') : 'No policy qualifies'), h('div.dim', null, `${r.theory} / ${r.rule}${r.best.length < 2 ? '' : r.rule === 'EAdmissible' ? ', all admissible, so no single best' : ', tied'}`))),
      h('p.dim', null, `${meaning}${unit ? `, ${unit}` : ''}`),
      [...r.scores].sort((a, b) => sign * ((b.score ?? -Infinity) - (a.score ?? -Infinity))).map(s => h(`div.score${r.best.includes(s.policy) ? '.best' : ''}`, null,
        h('span.who', { title: s.policy }, s.policy, s.dominated && h('em.weak', null, 'dominated')),
        h('div.bar', null, s.score != null && h('i', { style: `left:${w(Math.min(0, s.score))}%;width:${w(Math.max(0, s.score)) - w(Math.min(0, s.score))}%` })), h('span.stat', null, s.score == null ? '–' : num(s.score)))));
  })), report.deltas.length ? [h('h3', null, 'Paired differences'), h('p.note', null, 'Both policies face the same simulated worlds, so shared luck cancels. The bar shows how often the first beats, ties or loses to the second.'),
    [...group(report.deltas, d => d.root)].map(([root, rows]) => {
      const reachOf = Math.max(...rows.map(d => Math.abs(d.mean ?? 0) + times196 * (d.se ?? 0))) || 1, x = v => 50 + v / reachOf * 48;
      const many = new Set(report.rankings.map(r => r.root)).size > 1;
      return h('div.scroll', null, h('table.deltas', null, h('thead', null, h('tr', null, [many && brief(root), 'Scenario', 'Policy', 'against', 'Difference', '', 'Win / tie / loss'].filter(t => t !== false).map(t => h('th', null, t)))),
        h('tbody', null, rows.map((d, i) => h('tr', { class: i && where(rows[i - 1]) !== where(d) ? 'rule' : null }, many && h('td'), h('td', null, i && where(rows[i - 1]) === where(d) ? '' : where(d) || 'all'), h('td', null, d.a), h('td', null, d.b),
          h('td.n', null, h('b', null, d.mean > 0 ? '+' : '', num(d.mean)), h('small', null, ` ± ${num(d.se)}`)),
          h('td', null, h('div.forest', { title: 'Mean difference with a 95% interval' }, h('i.zero'), d.mean != null && [h('i.ci', { style: `left:${x(d.mean - times196 * d.se)}%;right:${100 - x(d.mean + times196 * d.se)}%` }), h('i.dot', { style: `left:${x(d.mean)}%` })])),
          h('td', null, d.win == null ? h('span.dim', null, 'not comparable') : h('div.wtl', { title: `${d.pairs.toLocaleString()} pairs, ${d.method}` },
            h('span', null, pct(d.win)), h('div.seg', null, h('i.win', { style: `flex:${d.win}` }), h('i.tie', { style: `flex:${d.tie}` }), h('i.loss', { style: `flex:${Math.max(0, 1 - d.win - d.tie)}` })), h('span', null, `${pct(d.tie)} / ${pct(Math.max(0, 1 - d.win - d.tie))}`))))))));
    })] : null];
}

const ACTION = { Research: ['⌕', 'worth measuring'], Reflect: ['♥', 'worth thinking through'], Ignore: ['–', 'would not change the choice'], Unresolved: ['?', 'too close to call'] };

const SWEEP = { flips: '⇄', stable: '✓', failed: '!', disagreed: '≈', skipped: '–' };
/** How a constant's sweep ended. Only runs that finished count as tested. */
export function swept({ sweep: { status, lo, hi, reason }, flips }) {
  if (lo == null) return `not tested: ${reason ?? status}`;
  const range = `×${num(lo)} to ×${num(hi)}`;
  if (status === 'failed') return `${flips.length ? 'flips' : 'no flip'} from ${range}, and a run beyond that stopped with ${reason}`;
  return status === 'flips' ? `flips within ${range}` : status === 'stable' ? `no flip from ${range}` : `${status}, ${range}${reason ? `: ${reason}` : ''}`;
}
/** Text with its error codes turned into links to their guide cards. */
const coded = (text, guide) => text.split(/\b(E-[A-Z]+)\b/).map((part, i) => i % 2 ? h('button.link', { onclick: () => guide(part) }, part) : part);

/** The tested factors on a doubling scale, with a mark where each flip sits. */
function reachBar({ sweep, flips }) {
  const marks = flips.map(f => [f.lo / f.value, f.hi / f.value].sort((a, b) => a - b)), all = [0.5, 2, sweep.lo, sweep.hi, ...marks.flat()].filter(f => f > 0).map(Math.log2);
  const lo = Math.min(...all), hi = Math.max(...all), x = f => `${(Math.log2(f) - lo) / (hi - lo) * 100}%`;
  return h('div.reach', { 'aria-hidden': 'true' }, h('i.tested', { style: `left:${x(sweep.lo)};right:calc(100% - ${x(sweep.hi)})` }), h('i.now', { style: `left:${x(1)}` }), marks.filter(([a]) => a > 0).map(([a, b]) => h('i.turn', { style: `left:${x(a)};width:max(4px, calc(${x(b)} - ${x(a)}))` })));
}

export function leverage(report, { name, open, guide }) {
  const out = [];
  // Inputs are valued by what knowing them is worth. Constants are swept: scaled up and down to see if the choice moves.
  const inputs = report.leverage.filter(l => !l.sweep), constants = report.leverage.filter(l => l.sweep);
  const valued = inputs.filter(l => l.evpi != null).sort((a, b) => (a.rank ?? 1e9) - (b.rank ?? 1e9) || b.evpi - a.evpi);
  const link = l => h('button.link', { onclick: () => open(l.source) }, name(l.source));
  /** Rows with no number, gathered under the reason the engine gave. */
  const untold = (rows, noun, verb, reason) => [...group(rows, reason)].map(([why, list]) => h('details.untold', null, h('summary', null, h('b', null, `${list.length} ${noun}${list.length > 1 ? 's' : ''}`), ` ${verb}: ${why}`), h('ul.plain', null, list.map(l => h('li', null, link(l))))));
  out.push(h('h3', null, 'What is worth finding out'));
  if (!inputs.length) out.push(empty('No uncertain input feeds a report in this run.'));
  out.push(h('div.cards', null, valued.map(l => {
    const [icon, gloss] = ACTION[l.action], unit = unitOf(l.unit), reachOf = Math.max(Math.abs(l.lower ?? 0), Math.abs(l.upper ?? 0), Math.abs(l.evpi)) || 1, x = v => 50 + v / reachOf * 46;
    return h(`article.lever.a-${l.action.toLowerCase()}`, null, h('header', null, h('span.verb', null, h('i', null, icon), l.action), h('span.dim', null, gloss)),
      h('button.link.big', { onclick: () => open(l.source) }, name(l.source)), h('div.dim', null, brief(l.root), where(l) && ` · ${where(l)}`),
      h('div.pair', null, h('span', null, 'Value of perfect information'), h('b', null, `${num(l.evpi)} ${unit}`)), l.lower != null && [h('div.forest', null, h('i.zero'), h('i.ci', { style: `left:${x(l.lower)}%;right:${100 - x(l.upper)}%` }), h('i.dot', { style: `left:${x(l.evpi)}%` })), h('div.dim', null, `interval ${num(l.lower)} to ${num(l.upper)}`)]);
  })), untold(inputs.filter(l => l.evpi == null), 'input', 'not valued', l => l.reason ?? 'no reason given'));

  if (constants.length) {
    const tested = constants.filter(l => l.sweep.lo != null), worlds = Math.max(...constants.map(l => l.sweep.worlds)), cells = group(constants, l => `${l.root}|${where(l)}`);
    out.push(h('h3', null, 'What would change the choice'), tested.length > 0 && h('p.note', null, `Each constant was scaled on its own, in runs of ${worlds.toLocaleString()} worlds. Bars show how far those runs went, from half to double. Marks show where the best choice changes.`));
    for (const rows of cells.values()) {
      out.push(h('section.sweeps', null, cells.size > 1 && h('h4', null, brief(rows[0].root), where(rows[0]) && ` · ${where(rows[0])}`),
        rows.filter(l => l.sweep.lo != null).map(l => h('div.sweep', { 'data-status': l.sweep.status }, link(l), reachBar(l), h('div', null, h('span.ends', null, h('i', null, SWEEP[l.sweep.status] ?? '?'), ...coded(swept(l), guide)),
          l.flips.map(f => h('p.flip', null, 'At ', h('b', null, f.lo === f.hi ? num(f.lo) : `${num(f.lo)}–${num(f.hi)}`), `${unitOf(f.unit) && ` ${unitOf(f.unit)}`} (now ${num(f.value)}) the choice moves between `, h('b', null, f.a), ' and ', h('b', null, f.b), '.'))))),
        untold(rows.filter(l => l.sweep.lo == null), 'constant', 'not tested', l => l.sweep.reason ?? 'no reason given')));
    }
  }
  if (report.variance.length) {
    out.push(h('h3', null, 'What drives the spread'));
    for (const [, rows] of group(report.variance, v => `${v.root}|${v.policy}`)) {
      const top = Math.max(...rows.map(v => v.estimate ?? 0)) || 1, unit = report.outcomes.find(o => o.root === rows[0].root)?.unit;
      out.push(h('div.spread', null, h('p.dim', null, `${brief(rows[0].root)}${rows[0].policy ? ` · ${rows[0].policy}` : ''} · ${rows[0].method}${unitOf(unit) && unit !== 'Date' ? `, ${unit}²` : ''}`), rows.map(v => h('div.score', null, h('span.who', null, h('button.link', { onclick: () => open(v.group) }, name(v.group)), where(v) && h('em.weak', null, where(v))),
        h('div.bar', null, v.estimate != null && h('i', { style: `left:0;width:${Math.max(0, v.estimate) / top * 100}%` })), h('span.stat', null, num(v.estimate), h('small', null, ` ± ${num(v.se)}`))))));
    }
  }
  return out;
}

const STANDING = { Fact: 'cited', Calibrated: 'fitted to data', Guess: 'assumed', Preference: 'chosen values', Decision: 'yours to make' };

export function sources(report, { name, open }) {
  const kinds = group(report.sources, r => r.kind);
  if (!report.sources.length) return [empty('This run used no marked sources.')];
  return [h('div.counts', null, Object.keys(STANDING).filter(k => kinds.has(k)).map(k => h('div', null, h('b', null, String(kinds.get(k).length)), chip(k), h('span.dim', null, STANDING[k])))),
    h('div.scroll', null, h('table', null, h('thead', null, h('tr', null, ['Standing', 'Source', 'Says', 'n', 'Snapshot'].map(t => h('th', null, t)))),
      h('tbody', null, Object.keys(STANDING).flatMap(k => kinds.get(k) ?? []).map(r => h('tr', null, h('td', null, chip(r.kind)), h('td', { title: r.id }, h('button.link', { onclick: () => open(r.id) }, name(r.id))), h('td', null, clip(r.detail)), h('td.n', null, r.n ?? '–'),
        h('td', null, r.sourceUri ? [h('span', null, r.sourceUri), h('span.dim', null, ` ${r.syncedAt?.slice(0, 10) ?? ''}`)] : '–', r.stale && h('span.pill.warn', null, '! stale'))))))),
    report.inference.length ? [h('h3', null, 'Inference'), h('div.scroll', null, h('table', null, h('thead', null, h('tr', null, ['Site', 'Scenario', 'Method', 'Log evidence', 'Effective samples', 'Particles'].map(t => h('th', null, t)))),
      h('tbody', null, report.inference.map(r => h('tr', null, h('td', { title: r.site }, brief(r.site)), h('td', null, where(r) || 'all'), h('td', null, r.method), h('td.n', null, num(r.logEvidence)), h('td.n', null, num(r.ess)), h('td.n', null, r.particles || '–'))))))] : null,
    h('p.dim.mono', null, `${report.engine} · model ${report.modelDigest.slice(0, 12)}${report.dataDigest ? ` · data ${report.dataDigest.slice(0, 12)}` : ''} · seed ${report.seed} · ${report.worlds.toLocaleString()} worlds`)];
}

const STATUS = { pass: ['✓', 'Pass'], fail: ['✕', 'Fail'], inconclusive: ['~', 'Inconclusive'] };
const MODE = { exact: 'every branch, enumerated', always: 'no counterexample in the sample', possible: 'at least one witness', estimate: '95% interval inside the band', reject: 'the compiler must refuse it' };

export function tests(response, { problem }) {
  if (!response) return [empty('Press Test to run this file’s checks.')];
  const checks = response.report?.checks ?? [];
  const bad = response.diagnostics.filter(d => d.severity === 'error');
  if (!checks.length) return [empty('No check ran.'), bad.map(problem)];
  const tally = group(checks, c => c.status);
  return [h('p.tally', null, Object.keys(STATUS).filter(k => tally.has(k)).map(k => h(`span.pill.${k}`, null, `${STATUS[k][0]} ${tally.get(k).length} ${STATUS[k][1].toLowerCase()}`)), h('span.dim', null, ` in ${Math.round(response.ms).toLocaleString()} ms`)),
    h('div.scroll', null, h('table.checks', null, h('thead', null, h('tr', null, ['', 'Check', 'Mode', 'Scenario', 'Eligible', 'Hits', 'Violations'].map(t => h('th', null, t)))),
      h('tbody', null, checks.map(c => h('tr', null, h('td', null, h(`span.pill.${c.status}`, null, `${STATUS[c.status][0]} ${STATUS[c.status][1]}`)), h('td', null, h('b', null, c.mode === 'reject' ? `reject ${c.root.split('.').pop()}` : brief(c.root)), c.policy && h('span.dim', null, ` ${c.policy}`)), h('td', null, c.mode, h('span.dim', null, `  ${MODE[c.mode] ?? ''}`)), h('td', null, where(c) || 'all'),
        h('td.n', null, c.eligible.toLocaleString()), h('td.n', null, c.hits.toLocaleString()), h('td.n', null, c.violations.toLocaleString(), c.replay && h('button.link', { title: c.replay, onclick: e => { navigator.clipboard?.writeText(c.replay); e.target.textContent = ' copied'; } }, ' copy replay'))))))), bad.map(problem)];
}
