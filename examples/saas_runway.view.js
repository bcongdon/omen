import { html, useState, Page, Verdict, Density, Cdf, Fan, Slider, Simplex, ScenarioPick, Knob, Val, Levers, Assumptions, XrayPreview, chance, show } from 'omen-ui';

export const config = {
  title: 'Hire a sales team?',
  labels: { Bootstrap: 'Stay lean', HireEarly: 'Hire now', no_odds: 'With no odds on demand', hunch: 'With the founder’s hunch', Soft: 'Soft demand', Base: 'Base demand', Boom: 'Boom', Demand: 'Kind of demand', 'knob:Soft': 'Signups if demand is soft', 'knob:Boom': 'Signups in a boom' },
};
const KINDS = ['Soft', 'Base', 'Boom'], PLANS = ['Bootstrap', 'HireEarly'], usd = v => show(v, { unit: 'USD' });

/** Regret, worked in the open: in each kind of demand, how far a plan falls behind the better one. */
function Regret({ model }) {
  const cells = PLANS.map(policy => KINDS.map(stratum => model.stat('no_odds', 'mean', { policy, stratum })));
  if (cells.flat().some(v => v == null)) return null;
  const top = KINDS.map((_, k) => Math.max(...cells.map(row => row[k]))), regret = cells.map(row => row.map((v, k) => top[k] - v)), worst = regret.map(row => Math.max(...row)), most = Math.max(...worst), least = Math.min(...worst);
  return html`<div class="o-chart" style="overflow-x:auto"><table data-regret style="font-size:14px"><thead><tr><th></th>${KINDS.map(k => html`<th style="padding-left:12px">${model.label(k)}</th>`)}<th style="padding-left:14px">Most regret</th></tr></thead>
    <tbody>${PLANS.map((p, i) => html`<tr><th style="color:var(--ink);font-weight:600;font-size:14px"><i class="o-dot" style="background:var(--p${i + 1});margin-right:8px"></i>${model.label(p)}</th>
      ${regret[i].map((r, k) => html`<td style="padding:9px 12px;border-left:3px solid var(--surface);background:color-mix(in srgb, var(--guess) ${Math.round(r / most * 38)}%, var(--surface))"><b>${r < 1 ? 'best here' : usd(r)}</b><br /><small style="font-size:12px;color:var(--ink)">worth ${usd(cells[i][k])}</small></td>`)}
      <td style="padding-left:14px;font-size:18px;font-weight:${worst[i] === least ? 700 : 400}">${usd(worst[i])}</td></tr>`)}</tbody></table></div>`;
}

export default function Runway({ model }) {
  // Null shows every kind of demand side by side. Nothing here averages over them.
  const [demand, setDemand] = useState(null), [by, setBy] = useState('2031-06-01');
  const ruin = PLANS.map(policy => model.prob('no_odds', '==', 0, { policy, stratum: 'Soft' }));
  return html`<${Page} controls=${html`
    <${Slider} knob="signups" label="New seats a month" hint="With only the founders selling." />
    <${Slider} knob="lift" label="A sales team multiplies that by" hint="From four months after you hire." />
    <${Slider} knob="churn" label="Seats lost each month" format="percent" hint="The share of paying seats that cancel." />
    <h3>What the company is worth</h3>
    <${Slider} knob="multiple" label="Months of revenue, once profitable" hint="What it’s worth, besides its cash." />
    <${Slider} knob="unproven" label="Months of revenue, if never" hint="The same, if it still loses money." />
    <h3>Only for the hunch</h3>
    <${Simplex} knob="odds" label="Odds of each kind of demand" hint="Shares of 100%. Drag a divider to trade." labels=${KINDS} />`}>
    <h1>Stay lean, or hire a sales team now?</h1>
    <p class="lead">A small software company has $600k in the bank and 200 seats paying $50 a month. Founders cost $30k a month. A sales team adds $45k from the first day, and takes four months to start selling.</p>
    <${Verdict} roots=${['no_odds', 'hunch']} showDeltas />

    <h2>Why regret picks what it picks</h2>
    <p>Nobody here will put odds on demand. So take each kind of demand in turn, and ask how much worse each plan does than the better one. Then choose the plan whose largest regret is smallest.</p>
    <${Regret} model=${model} />
    ${ruin[1] > 0.02 && html`<aside class="callout warn" data-callout><p>If demand is soft, hiring runs the company out of money in <${Val} root="no_odds" policy="HireEarly" stratum="Soft" prob=${{ op: '==', value: 0 }} /> of worlds. Staying lean does in ${chance(ruin[0])}.</p></aside>`}

    <${ScenarioPick} enum="Demand" label="Show" value=${demand} onChange=${setDemand} />
    <h2>What the company is worth after two years</h2>
    <p>Cash plus <${Knob} name="multiple" /> months of revenue, or <${Knob} name="unproven" /> if it has never turned a profit. A company that runs out of cash is worth exactly nothing, which is the spike on the left.</p>
    <${Density} root="no_odds" stratum=${demand} showMean />

    <h2>Money in the bank</h2>
    <${Fan} root="cash" stratum=${demand} refs=${[{ value: 0, label: 'Out of cash' }]} height=${140} />

    <h2>When does it turn a profit?</h2>
    <p>Each curve stops at the share of worlds that get there before the model ends. The hatching is everyone still waiting.</p>
    <${Cdf} root="profit" mode="cdf" stratum=${demand} threshold=${by} onThresholdChange=${setBy} thresholdLabel="Profitable by" height=${170} />

    <h2>What to find out first</h2>
    <${Levers} root="hunch" />
    <details class="appendix"><summary>Sources, assumptions and structure</summary><${Assumptions} /><${XrayPreview} root="no_odds" /></details>
  <//>`;
}
