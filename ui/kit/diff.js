// What a reader changed, as text for the agent that wrote the model.
import { strata, stratumName } from './query.js';
import { place } from './dist.js';
import { chance, show, shiftText } from './format.js';

const raw = v => [v].flat().map(x => Number(x.toPrecision(8))).join(', ');

/** The facts of the feedback. `text` is what a person pastes; the rest is for a program. */
export function feedback(store, link = '') {
  const { model, report, base, settings } = store;
  const knobs = store.changes.map(k => ({ name: k.ref, label: model.labelOf(k), file: k.file, kind: k.kind, note: k.note, unit: k.unit || null, from: k.baseline, to: k.value }));
  const pins = Object.entries(store.pins).filter(([, p]) => p.value != null).map(([key, p]) => ({ name: key, label: p.label ?? key, root: p.root ?? null, from: p.initial ?? null, to: p.value }));
  const moved = !store.edited || !report || !base ? [] : model.roots.flatMap(root => {
    const rows = [];
    for (const ranking of model.rankings(root)) {
      const was = model.rankings(root, {}, base).find(r => r.stratum.join() === ranking.stratum.join()), where = strata(ranking).join(', ');
      if (was) rows.push({ root, where, what: 'best', from: was.best.join(' or '), to: ranking.best.join(' or ') });
    }
    for (const o of model.outcomes(root)) {
      const was = base.outcomes.find(b => b.root === o.root && b.policy === o.policy && b.stratum.join() === o.stratum.join()), mid = r => r?.quantiles.find(q => q.p === 0.5 && !q.conditional)?.value ?? null;
      const a = mid(was), b = mid(o), by = place(b) != null && place(a) != null ? place(b) - place(a) : null;
      if (by) rows.push({ root, where: [stratumName(o), o.policy].filter(Boolean).join(', '), what: 'median', from: a, to: b, text: `${show(a, { unit: o.unit })} → ${show(b, { unit: o.unit })} (${shiftText(by, { unit: typeof b === 'string' ? 'Date' : o.unit })})` });
      else if (o.pending != null && was?.pending != null && Math.abs(o.pending - was.pending) >= 0.005) rows.push({ root, where: [stratumName(o), o.policy].filter(Boolean).join(', '), what: 'pending', from: was.pending, to: o.pending, text: `${chance(was.pending)} → ${chance(o.pending)}` });
    }
    return rows;
  });
  const edits = Object.keys(store.files).filter(f => store.files[f] !== store.pristine[f]), beyond = store.edited && !knobs.length;
  const lines = [`# Feedback on ${store.config.title ?? store.entry}`, '', `\`${store.entry}\`, ${settings.worlds.toLocaleString('en-US')} worlds as of ${settings.asOf}, seed ${settings.seed}${report ? `, model ${report.modelDigest.slice(0, 12)}` : ''}`, ''];
  const section = (title, rows) => rows.length && lines.push(`## ${title}`, '', ...rows, '');
  section('Assumptions I changed', knobs.map(k => `- \`${k.name}\`: ${raw(k.from)} → ${raw(k.to)}${k.unit ? ` ${k.unit}` : ''} (${k.kind.toLowerCase()}, "${k.note}")`));
  if (beyond) section('Source I edited', edits.map(f => `- \`${f}\``));
  section('Thresholds I looked at', pins.map(p => `- ${p.label}${p.root ? ` on \`${p.root}\`` : ''}: ${p.from != null && p.from !== p.to ? `${p.from} → ` : ''}${p.to}`));
  section('What moved', moved.map(m => `- \`${m.root}\`${m.where ? ` (${m.where})` : ''} ${m.what}: ${m.text ?? (m.from === m.to ? `still ${m.to}` : `${m.from} → ${m.to}`)}`));
  section('Notes and questions', store.notes.map(n => `- ${n.target ? `\`${n.target}\`` : 'The page'}${n.about ? `, ${n.about}` : ''}: ${n.text.replace(/\s*\n\s*/g, ' ')}`));
  if (!knobs.length && !beyond && !store.notes.length) lines.push('I changed no assumptions.', '');
  if (store.data) lines.push(`Run with data files: ${store.data.label}.`, '');
  if (link) lines.push(`State: \`${link}\``, '');
  return { model: store.entry, title: store.config.title ?? null, modelDigest: report?.modelDigest ?? null, settings, knobs, pins, moved, notes: store.notes.map(({ target, about, text }) => ({ target, about, text })), editedFiles: edits, link, text: `${lines.join('\n').trimEnd()}\n` };
}
