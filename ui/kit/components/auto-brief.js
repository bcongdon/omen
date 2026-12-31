// A page for a model that has none: what wins, the shape of each result, what would change it.
import { html, useState } from '../runtime.js';
import { useModel, useStore } from '../store.js';
import { mask } from '../../js/source.js';
import { chance, humanize } from '../format.js';
import { lawOf } from '../dist.js';
import { Page } from './page.js';
import { ScenarioPick, Slider } from './controls.js';
import { Assumptions, Levers, Verdict, XrayPreview } from './decision.js';
import { Density } from './density.js';
import { Cdf } from './cdf.js';
import { Fan } from './fan.js';
import { Val } from './val-knob.js';
import { Skeleton } from './parts.js';

/** The author's opening comment. Its first sentence makes the title when it asks something. */
export function opening(text, entry) {
  const words = /^\s*((?:\/\/[^\n]*\n?)+)/.exec(text)?.[1].replace(/^\/\/ ?/gm, '').replace(/\s*\n/g, ' ').trim() ?? '', question = /^[^.?!]*\?/.exec(words)?.[0];
  return question ? { title: question, lead: words.slice(question.length).trim() } : { title: humanize(entry.replace(/\.omn$/, '').replace(/^\d+_/, '')), lead: words };
}

export function AutoBrief() {
  const store = useStore(), model = useModel(), [scenario, setScenario] = useState(null), { report } = store, { title, lead } = opening(store.files[store.entry] ?? '', store.entry ?? '');
  if (!store.roots.length) return html`<${Page}><h1>${title}</h1>${lead && html`<p class="lead">${lead}</p>`}<p>This model reports nothing, so there is nothing to show yet. Add a line such as <code>report outcome = …;</code>.</p><//>`;
  // Assumptions that can change the choice go first, then those worth learning about, then the order of the source.
  const levers = model.levers().filter(l => l.knob), rank = k => { const i = levers.findIndex(l => l.knob.ref === k.ref && (l.flips.length || l.action === 'Research')); return i < 0 ? 1e3 : i; };
  const order = store.knobs.map((k, i) => [rank(k), i, k]).sort((a, b) => a[0] - b[0] || a[1] - b[1]).map(o => o[2]), shown = useSteady(order), first = shown.slice(0, 6), rest = shown.slice(6);
  const controls = store.knobs.length > 0 && html`${first.map(k => html`<${Slider} key=${k.ref} knob=${k.ref} />`)}${rest.length > 0 && html`<details class="o-more"><summary>${rest.length} more</summary>${rest.map(k => html`<${Slider} key=${k.ref} knob=${k.ref} />`)}</details>`}`;
  const rows = root => model.outcomes(root), ranked = store.roots.filter(r => model.rankings(r).length), fans = store.roots.filter(r => model.trajectories(r).length), split = store.roots.find(r => model.strata(r).length > 1), names = report ? store.roots.filter(r => rows(r).length) : [];
  const dull = o => o.unit === 'Bool' || !lawOf(o) || lawOf(o).atoms?.some(a => a.mass > 0.999), single = names.filter(r => rows(r).every(dull)), shapes = names.filter(r => !single.includes(r)), seen = new Set();
  // Two rules over one outcome give the same shapes. Draw them once.
  const once = list => list.filter(r => { const key = JSON.stringify(rows(r).map(o => [o.policy, o.stratum, o.distribution])); return !seen.has(key) && seen.add(key); }), fresh = once(shapes);
  // A few exact payouts are all on the first chart already, each with its share.
  const plain = own => own.every(o => lawOf(o)?.stepped && lawOf(o).atoms.length <= 4);
  const title2 = root => model.labels[root] ?? humanize(root);
  return html`<${Page} controls=${controls}>
    <h1>${title}</h1>${lead && html`<p class="lead">${lead}</p>`}
    ${!report ? html`<${Skeleton} height=${200} /><${Skeleton} height=${260} />` : html`
      ${ranked.length > 0 && html`<${Verdict} roots=${ranked} showDeltas />`}
      ${once(single).map(root => html`<div class="o-figures" key=${root}><h2>${title2(root)}</h2><dl>${rows(root).map(o => { const at = { policy: o.policy ?? undefined, stratum: o.stratum.length ? o.stratum.map(s => s.split('=').pop()).join(', ') : undefined }; return html`<div key=${`${o.policy}${o.stratum}`}><dt>${[at.stratum, o.policy && model.label(o.policy)].filter(Boolean).join(', ') || 'All worlds'}</dt><dd>${o.unit === 'Bool' ? chance(o.mean) : o.mean == null && !o.quantiles.length ? 'no single number' : html`<${Val} root=${root} ...${at} stat=${o.mean != null ? 'mean' : 'p50'} />`}</dd></div>`; })}</dl></div>`)}
      ${split && html`<${ScenarioPick} root=${split} value=${scenario} onChange=${setScenario} /><p class="note">Nobody has put odds on these, so nothing here averages over them.</p>`}
      ${fresh.map(root => { const own = rows(root), dated = own[0].horizon != null || own.some(o => lawOf(o)?.dates), best = model.rankings(root).flatMap(r => r.best), names = model.policies(root), few = names.length > 6 ? topOf(model, root, best) : undefined, pick = model.strata(root).includes(scenario) ? scenario : undefined;
        return html`<section key=${root}><h2>${title2(root)}</h2>${few && html`<p class="note">The best ${few.length} of ${names.length} policies.</p>`}
          ${!dated && html`<${Density} root=${root} policies=${few} stratum=${pick} showMean />`}${(dated || !plain(own)) && html`<${Cdf} root=${root} policies=${few} stratum=${pick} mode=${dated ? 'cdf' : 'exceedance'} />`}</section>`; })}
      ${fans.map(root => html`<section key=${root}><h2>${title2(root)}</h2><${Fan} root=${root} stratum=${model.strata(root).includes(scenario) ? scenario : undefined} /></section>`)}
      ${ranked.length > 0 && html`<h2>What would change the answer</h2><${Levers} />`}
      <details class="appendix"><summary>Sources, assumptions and structure</summary><${Assumptions} /><${XrayPreview} root=${ranked[0] ?? store.roots[0]} height=${280} /></details>`}
  <//>`;
}
/** The highest scoring policies, best first. */
function topOf(model, root, best) {
  const [ranking] = model.rankings(root), sign = /^MinimaxRegret/.test(ranking?.rule ?? '') ? -1 : 1;
  return ranking ? ranking.scores.toSorted((a, b) => best.includes(b.policy) - best.includes(a.policy) || sign * ((b.score ?? -Infinity) - (a.score ?? -Infinity))).slice(0, 4).map(s => s.policy) : model.policies(root).slice(0, 4);
}
/** Keeps the rail in one order once the first full run has set it, so nothing jumps under a finger. */
function useSteady(order) {
  const store = useStore(), [held] = useState({ key: null, refs: [] }), key = `${store.entry}|${store.knobs.length}|${!!store.full}`;
  if (held.key !== key && !(held.key?.endsWith('true') && key.startsWith(`${store.entry}|${store.knobs.length}|`))) Object.assign(held, { key, refs: order.map(k => k.ref) });
  return held.refs.map(r => order.find(k => k.ref === r)).filter(Boolean);
}
export { mask };
