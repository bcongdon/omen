// Which choice wins, what would change that, and what it all rests on.
import { html, useEffect, useMemo, useState } from '../runtime.js';
import { ask, useModel, useStore } from '../store.js';
import { stratumName } from '../query.js';
import { layout, NODE_H, NODE_W } from '../../js/layout.js';
import { describe, family } from '../../js/dag.js';
import { clip } from '../../js/dom.js';
import { chance, humanize, show, shiftText } from '../format.js';
import { onReport } from './controls.js';
import { pulse } from './val-knob.js';
import { Dot, Problem, Skeleton, Swatch, tint, useAnswer } from './parts.js';

/** What a rule's score means, and which way is better. */
const RULES = { EU: ['on average', 1], Maximin: ['by its worst scenario', 1], MinimaxRegret: ['by the most you could regret; less is better', -1], CVaR: ['by the average of its worst outcomes', 1], EAdmissible: ['by being best under some odds', 1] };
const ruleOf = rule => { const [, name, tail] = /^(\w+?)(?:\(([^)]*)\))?$/.exec(rule) ?? [null, rule], [gloss, sign] = RULES[name] ?? ['by score', 1]; return { name, sign, gloss: name === 'CVaR' && Number(tail) ? `by the average of its worst ${Math.round(tail * 1000) / 10}% of worlds` : gloss }; };

/**
 * `<Verdict roots=${['average', 'bad_decades']} labels=${['On average', 'In a bad decade']} showDeltas />`
 * One column for each question. Says so when the answers differ.
 */
export function Verdict({ root, roots = [root], labels = [], stratum, showDeltas = false, showScores = true, limit = 5 }) {
  const [found, missing, model, store] = useAnswer('Verdict', m => roots.flatMap((r, i) => { m.best(r, { stratum }); return m.rankings(r, { stratum }).map(ranking => ({ ranking, r, title: labels[i] ?? m.labels[r] ?? humanize(r) })); }), 190);
  if (missing) return missing;
  const calls = new Set(found.map(f => f.ranking.best.join())), split = calls.size > 1 && new Set(found.map(f => f.r)).size > 1;
  return html`<section class="o-verdict ${split ? 'torn' : ''}" aria-label="Verdict">
    <div class="o-calls">${found.map(({ ranking, r, title }) => {
      const { gloss, sign } = ruleOf(ranking.rule), unit = store.report.outcomes.find(o => o.root === ranking.root)?.unit, was = store.edited && store.base?.rankings.find(o => o.root === ranking.root && o.stratum.join() === ranking.stratum.join()), changed = was && was.best.join() !== ranking.best.join();
      const order = ranking.scores.length > limit ? ranking.scores.toSorted((a, b) => sign * ((b.score ?? -Infinity) - (a.score ?? -Infinity))).slice(0, limit) : ranking.scores, known = ranking.scores.map(s => s.score).filter(v => v != null), lo = Math.min(0, ...known), hi = Math.max(0, ...known), x = v => (v - lo) / (hi - lo || 1) * 100;
      const deltas = showDeltas ? store.report.deltas.filter(d => d.root === ranking.root && d.win != null && (!ranking.stratum.length || d.stratum.join() === ranking.stratum.join()) && (stratum == null || stratumName(d) === stratum)).slice(0, 3) : [];
      return html`<article key=${`${r}|${ranking.stratum}`} data-root=${r}>
        <h3>${title}${ranking.stratum.length > 0 && html`<span> · ${model.label(stratumName(ranking))}</span>`}</h3>
        <p class="o-call"><span aria-hidden="true">▶</span>${ranking.best.length ? ranking.best.map((p, i) => html`${i > 0 && html`<i> or </i>`}<b>${model.label(p)}</b>`) : html`<b>No clear choice</b>`}</p>
        <p class="o-gloss">${ranking.best.length > 1 ? `${ranking.best.length} policies are level, ` : 'Best '}${gloss}.${changed && html` <mark>Was ${was.best.map(p => model.label(p)).join(' or ')} before your edits.</mark>`}</p>
        ${showScores && html`<div class="o-scores">${order.map(s => html`<div key=${s.policy} class=${ranking.best.includes(s.policy) ? 'best' : ''} data-policy=${s.policy}><span class="o-who"><${Dot} color=${tint(model, r, s.policy)} /><span>${model.label(s.policy)}</span></span>
          <i class="o-meter">${s.score != null && html`<u style=${{ left: `${x(Math.min(0, s.score))}%`, width: `${x(Math.max(0, s.score)) - x(Math.min(0, s.score))}%`, background: tint(model, r, s.policy) }}></u>`}</i><b>${show(s.score, { unit })}</b></div>`)}
          ${order.length < ranking.scores.length && html`<small>The top ${order.length} of ${ranking.scores.length} policies</small>`}</div>`}
        ${deltas.map(d => html`<div class="o-wins" key=${`${d.b}|${d.stratum}`}><span>${d.stratum.length > 0 && html`<em>${model.label(stratumName(d))}.</em> `}Beats ${model.label(d.b)} in <b>${chance(d.win)}</b> of matched worlds${d.tie >= 0.005 ? `, ties in ${chance(d.tie)}` : ''}</span>
          <i aria-hidden="true"><u class="win" style=${{ flex: d.win, background: tint(model, r, d.a) }}></u><u style=${{ flex: d.tie }}></u><u class="loss" style=${{ flex: Math.max(0, 1 - d.win - d.tie) }}></u></i></div>`)}
      </article>`;
    })}</div>
    ${split && html`<p class="o-split">These questions have different answers. Which one matters more is yours to say.</p>`}
  </section>`;
}

/** `<Levers root="hunch" />`: what is worth finding out, and which constants sit near a change of mind. `kind` is `all`, `evpi` or `flips`. */
export function Levers({ root, stratum, kind = 'all', limit = 5, onSelectKnob }) {
  const [rows, missing, model, store] = useAnswer('Levers', m => m.levers(root), 150);
  if (missing) return missing;
  if (!store.swept && !rows.some(l => l.evpi != null || l.flips.length)) return html`<div class="o-levers"><p class="o-gloss">Trying each constant higher and lower…</p><${Skeleton} height=${90} /></div>`;
  const worth = rows.filter(l => l.action === 'Research' && l.evpi > 0).slice(0, limit), flips = rows.filter(l => l.flips.length).slice(0, limit), top = Math.max(...worth.map(l => l.upper ?? l.evpi)), still = [...new Set(rows.filter(l => !worth.includes(l) && !worth.some(w => w.label === l.label) && !l.flips.length && (l.evpi != null || l.sweep?.lo != null)).map(l => l.label.toLowerCase()))];
  const go = l => { if (onSelectKnob) return onSelectKnob(l.knob?.ref ?? l.source); if (!(l.knob && pulse(l.knob.ref))) store.driver.trace?.(root, l.source); };
  const name = l => html`<button class="o-lever-name" onClick=${() => go(l)}><${Swatch} kind=${l.kind} /><span>${l.label}</span></button>`;
  const many = new Set(rows.flatMap(l => l.flips.map(f => f.root))).size > 1;
  return html`<section class="o-levers ${store.swept ? '' : 'aging'}">
    ${kind !== 'flips' && worth.length > 0 && html`<div><h4>Worth finding out before you choose</h4>${worth.map(l => html`<div class="o-lever" key=${l.source}>${name(l)}
      <i class="o-meter"><u style=${{ width: `${l.evpi / top * 100}%` }}></u>${l.lower != null && html`<s style=${{ left: `${Math.max(0, l.lower) / top * 100}%`, width: `${(l.upper - Math.max(0, l.lower)) / top * 100}%` }}></s>`}</i><span>up to <b>${show(l.evpi, { unit: l.unit })}</b></span></div>`)}</div>`}
    ${kind !== 'evpi' && flips.length > 0 && html`<div><h4>Would change the choice</h4>${flips.map(l => {
      const near = l.flips.toSorted((a, b) => Math.abs(a.at - a.value) - Math.abs(b.at - b.value)).slice(0, 2), as = { unit: l.knob?.unit, format: !l.knob?.unit && l.knob?.max <= 1 ? 'percent' : undefined }, now = near[0].value, half = Math.max(1, ...near.map(f => Math.abs(Math.log2(f.at / now)))), at = v => 50 + Math.log2(v / now) / half * 46;
      return html`<div class="o-lever" key=${l.source}>${name(l)}<i class="o-reach" title="Now ${show(now, as)}, on a scale from half to double"><s></s>${near.map(f => html`<u style=${{ left: `${at(f.lo)}%`, width: `max(4px, ${at(f.hi) - at(f.lo)}%)` }}></u>`)}<b></b></i>
        <span>${near.map((f, i) => html`<span class="line" key=${i}><b>${f.at > now ? 'above' : 'below'} ${show(f.at, as)}</b>, ${model.label(f.to)}${many ? ` ${onReport(model, f.root)}` : ''}${f.stratum ? ` in ${model.label(f.stratum)}` : ''}</span>`)}<small>now ${show(now, as)}</small></span></div>`; })}</div>`}
    ${!worth.length && !flips.length && html`<p class="o-gloss">Nothing here is both uncertain and able to change the choice, at least from half to double of what the model says.</p>`}
    ${still.length > 0 && html`<p class="o-gloss">${still.length} other ${still.length > 1 ? 'inputs do' : 'input does'} not change the choice on ${still.length > 1 ? 'their' : 'its'} own: ${still.join(', ')}.</p>`}
  </section>`;
}

/** `6000.USD` as $6,000. Anything longer stays as the source has it. */
const stated = text => { const m = /^(-?\d+(?:\.\d+)?)(?:\.([A-Za-z]\w*))?$/.exec(text); return m ? show(Number(m[1]), { unit: m[2] }) : clip(text, 60); };

const STANDING = { Guess: ['Guesses', 'someone’s estimate'], Preference: ['Preferences', 'what you care about'], Calibrated: ['Fits to data', 'measured'], Fact: ['Facts', 'cited'] };
/** `<Assumptions only=${['Guess']} collapsed />`: everything the run used, weakest standing first. */
export function Assumptions({ only, collapsed = false }) {
  const [sources, missing, model, store] = useAnswer('Assumptions', m => m.report?.sources ?? [], 120);
  if (missing) return missing;
  const kinds = Object.keys(STANDING).filter(k => (!only || only.includes(k)) && sources.some(s => s.kind === k)), checks = store.tests?.report?.checks ?? [], bad = checks.filter(c => c.status === 'fail').length;
  const body = html`<div class="o-ledger">${kinds.map(kind => html`<section key=${kind}><h4><${Swatch} kind=${kind} />${STANDING[kind][0]}<small>${STANDING[kind][1]}</small></h4>
    ${sources.filter(s => s.kind === kind).map(s => { const knob = model.knobOf(s.id), as = { unit: knob?.unit, format: knob && !knob.unit && knob.max <= 1 && knob.type !== 'simplex' ? 'percent' : undefined }, words = k => [k].flat().map((v, i, all) => show(v, { ...as, bare: i < all.length - 1 })).join(knob.type === 'simplex' ? ' / ' : '–'), label = knob ? model.labelOf(knob) : humanize(s.id.split('#')[0].split('.').pop());
      return html`<div class="o-entry-row" key=${s.id}><span><b>${label}</b><small>${clip(s.detail, 160)}${s.sourceUri && html` · <span class="o-uri">${s.sourceUri}</span>${s.syncedAt && `, ${s.syncedAt.slice(0, 10)}`}`}${s.n != null && ` · ${s.n} observations`}</small></span>
        <span class="o-says">${s.stale && html`<em class="o-stale">! old snapshot</em>`}${knob ? words(knob.value) : stated(model.literal(s) ?? '')}${knob?.edited && html`<small>was ${words(knob.baseline)}</small>`}</span></div>`; })}</section>`)}
    <p class="o-gloss">${checks.length > 0 && `${bad ? `${bad} of ${checks.length} checks fail` : `All ${checks.length} checks in the model pass`}. `}Model ${store.report.modelDigest.slice(0, 12)}${store.report.dataDigest ? `, data ${store.report.dataDigest.slice(0, 12)}` : ''}, as of ${show(store.report.asOf)}, seed ${store.report.seed}.</p></div>`;
  return collapsed ? html`<details><summary>${kinds.map(k => `${sources.filter(s => s.kind === k).length} ${STANDING[k][0].toLowerCase()}`).join(', ')}</summary>${body}</details>` : body;
}

/** `<XrayPreview root="average" height=${300} />`: the shape of the argument, with a way into the whole of it. */
export function XrayPreview({ root, height = 280 }) {
  const store = useStore(), model = useModel(), [, problems] = ask(model, () => model.id(root)), [graph, set] = useState(null), source = Object.values(store.files).join('\0');
  useEffect(() => { let live = true; if (!problems.length && store.report) store.driver.outline?.(root).then(g => live && g && set(g), () => {}); return () => { live = false; }; }, [root, source, !!store.report]);
  const drawn = useMemo(() => graph && layout(graph.nodes, graph.edges), [graph]);
  if (problems.length) return html`<${Problem} what="XrayPreview" problems=${problems} />`;
  if (!drawn) return html`<${Skeleton} height=${height} />`;
  const open = id => store.driver.trace?.(root, id);
  return html`<figure class="o-xray"><div style=${{ height: `${height}px` }}><svg viewBox="-12 -12 ${drawn.width + 24} ${drawn.height + 24}" role="img" aria-label="The ${graph.nodes.length} steps behind ${root}">
    ${[...drawn.path].map(([key, d]) => html`<path key=${key} class="wire" d=${d} />`)}
    ${graph.nodes.map(n => { const p = drawn.at.get(n.id), { title } = describe(n, store.files); return html`<g key=${n.id} class="node f-${family(n)}" transform="translate(${p.x},${p.y})" onClick=${() => open(n.id)}><title>${title}</title><rect width=${NODE_W} height=${NODE_H} rx="9" /><rect class="tag" width="7" height=${NODE_H} rx="3" /><text x="16" y="28">${clip(title, 20)}</text></g>`; })}</svg></div>
    <figcaption><span>${graph.nodes.length} steps from sources to answer</span>${store.driver.trace && html`<button class="link" onClick=${() => open(null)}>Open full X-Ray →</button>`}</figcaption></figure>`;
}
export { shiftText };
