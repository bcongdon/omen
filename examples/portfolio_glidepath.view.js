import { html, useState, Page, Verdict, Density, Cdf, Fan, Slider, Knob, Val, Levers, Assumptions, XrayPreview, compact, percent, show, useWidth } from 'omen-ui';

export const config = {
  title: 'Savings over ten years',
  labels: { average: 'On average', bad_decades: 'In a bad decade', start: 'Opening balances', history: 'Market history', 'knob:Cautious': 'Stocks in Cautious', 'knob:Balanced': 'Stocks in Balanced', 'knob:Growth': 'Stocks in Growth' },
};
const MIXES = ['Cautious', 'Balanced', 'Growth'], money = v => `$${compact(v)}`;

/** What each mix gains on average against what it keeps in a bad decade. */
function Tradeoff({ model, baseline }) {
  const [box, W] = useWidth();
  const read = report => MIXES.map(policy => {
    const [y, x] = ['average', 'bad_decades'].map(root => model.ranking(root, {}, report ?? undefined)?.scores.find(s => s.policy === policy)?.score);
    return { policy, x, y };
  }).filter(p => p.x != null && p.y != null);
  const now = read(), was = baseline && now.some((p, i) => Math.abs(p.x - (read(baseline)[i]?.x ?? p.x)) > 1) ? read(baseline) : [];
  if (now.length < 3) return null;
  const H = 300, L = 62, B = 44, all = [...now, ...was];
  const scale = (key, from, to) => { const v = all.map(p => p[key]), lo = Math.min(...v), hi = Math.max(...v), pad = Math.max((hi - lo) * 0.2, 4000); return Object.assign(x => from + (x - lo + pad) / (hi - lo + 2 * pad) * (to - from), { ends: [lo, hi] }); };
  const x = scale('x', L, W - 20), y = scale('y', H - B, 14), path = list => `M${list.map(p => `${x(p.x)},${y(p.y)}`).join('L')}`;
  return html`<figure class="o-chart" ref=${box} data-tradeoff><svg viewBox="0 0 ${W} ${H}" style="display:block;width:100%;height:${H}px;font-size:12.5px;fill:var(--ink2)" role="img"
      aria-label=${now.map(p => `${p.policy}: ${money(p.y)} on average, ${money(p.x)} in a bad decade`).join('. ')}>
    <path d="M${L},8V${H - B}H${W - 12}" fill="none" stroke="var(--line2)" />
    ${x.ends.map(v => html`<text x=${x(v)} y=${H - B + 18} text-anchor="middle">${money(v)}</text>`)}${y.ends.map(v => html`<text x=${L - 8} y=${y(v) + 4} text-anchor="end">${money(v)}</text>`)}
    <text x=${W - 12} y=${H - 6} text-anchor="end">average of the worst ${show(model.knob('tail')?.value, { format: 'percent' })} of decades →</text><text x=${L + 9} y="17">↑ average of all decades</text>
    ${was.length > 0 && html`<path d=${path(was)} fill="none" stroke="var(--ink2)" stroke-dasharray="3 4" />${was.map(p => html`<circle cx=${x(p.x)} cy=${y(p.y)} r="5" fill="var(--surface)" stroke="var(--ink2)" stroke-dasharray="2 2" />`)}`}
    <path d=${path(now)} fill="none" stroke="var(--line2)" stroke-width="2" />
    ${now.map((p, i) => html`<circle cx=${x(p.x)} cy=${y(p.y)} r="8" fill="var(--p${i + 1})" stroke="var(--surface)" stroke-width="2" /><text x=${x(p.x) + (x(p.x) > W * 0.7 ? -14 : 14)} y=${y(p.y) + 5} text-anchor=${x(p.x) > W * 0.7 ? 'end' : 'start'} style="font-size:14px;font-weight:600;fill:var(--ink);paint-order:stroke;stroke:var(--surface);stroke-width:5px">${p.policy}</text>`)}
  </svg>${was.length > 0 && html`<figcaption class="o-legend"><span><i class="k-was"></i>before your edits</span></figcaption>`}</figure>`;
}

export default function Savings({ model, baseline }) {
  // One target, shared by the callout, the shading and the odds. Drag it in the chart below.
  const [target, setTarget] = useState(500_000);
  const odds = MIXES.map(policy => [policy, model.prob('average', '>=', target, { policy })]).sort((a, b) => b[1] - a[1]), [safest] = odds;
  const score = (root, policy) => model.ranking(root)?.scores.find(s => s.policy === policy)?.score ?? 0, changes = v => v < 0 ? `takes ${money(-v)} from` : `adds ${money(v)} to`, win = model.delta('average', 'Growth', 'Cautious')?.win, gap = root => score(root, 'Growth') - score(root, 'Cautious');
  return html`<${Page} controls=${html`
    <${Slider} knob="shortfall" label="Stocks trail their record, monthly" format="percent" hint="0.5% a month is about 6% a year." />
    <${Slider} knob="tax_rate" label="Tax on withdrawal" hint="Paid when retirement money comes out." min=${0} max=${0.5} step=${0.01} />
    <${Slider} knob="tail" label="How bad is a bad decade" min=${0.02} max=${0.3} step=${0.01} hint="The share of worst futures to judge by." />
    <${Slider} knob="deferral" label="Into retirement, yearly" hint="Before tax, added at each year’s end." />
    <${Slider} knob="saving" label="Into brokerage, yearly" hint="After tax, added at each year’s end." />
    <h3>Three mixes to choose between</h3>
    <p class="note">Each is a whole portfolio, so these don’t add up to 100%.</p>
    ${MIXES.map(m => html`<${Slider} knob=${m} hint="The other ${percent(1 - (model.knob(m)?.value ?? 0))} is in bonds." />`)}`}>
    <h1>How much of these savings should sit in stocks?</h1>
    <p class="lead">A household has $180k in a retirement account and $60k in a taxed one. It adds <${Knob} name="deferral" /> and <${Knob} name="saving" /> a year for ten years, and expects to pay <${Knob} name="tax_rate" /> tax on the retirement money.</p>
    <${Verdict} roots=${['average', 'bad_decades']} showDeltas />
    ${model.report && html`<p>Going from Cautious to Growth ${changes(gap('average'))} the average and ${changes(gap('bad_decades'))} a bad decade. Growth ends ahead in <${Val} root="average" delta=${['Growth', 'Cautious']} stat="win" /> of matched worlds${gap('average') > 0 && win < 0.5 ? ', so its better average leans on a few very good decades' : ''}.</p>`}
    <${Tradeoff} ...${{ model, baseline }} />

    <h2>Where the money ends up</h2>
    <p>After tax, the middle Growth decade ends at <${Val} root="average" policy="Growth" stat="p50" /> and the middle Cautious one at <${Val} root="average" policy="Cautious" stat="p50" />. The darker part of each hill falls short of the target.</p>
    <${Density} root="average" refs=${[{ value: target, label: `Target ${money(target)}` }]} shade=${{ below: target }} showMean />

    <h2>The odds of reaching a number you care about</h2>
    <${Cdf} root="average" threshold=${target} onThresholdChange=${setTarget} thresholdLabel="Target" />
    ${safest[1] != null && html`<aside class="callout" data-callout><p>${safest[1] < 0.5 ? html`No mix is likely to reach ${money(target)}. ${safest[0]} comes closest, at ${Math.round(safest[1] * 100)}%.` : html`${safest[0]} is the surest way to ${money(target)}, at ${Math.round(safest[1] * 100)}%. ${odds[2][0]} gets there ${Math.round(odds[2][1] * 100)}% of the time.`}</p></aside>`}

    <h2>Ten years, one at a time</h2>
    <p>The three panels share their decades, so a world you click in one is the same market in the others.</p>
    <${Fan} root="fan" />

    <h2>What would change the answer</h2>
    <${Levers} />
    <details class="appendix"><summary>Sources, assumptions and structure</summary><${Assumptions} /><${XrayPreview} root="average" /></details>
  <//>`;
}
