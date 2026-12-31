import { html, Page, Verdict, Density, Slider, Knob, Val, Levers, Assumptions, XrayPreview, chance } from 'omen-ui';

export const config = {
  title: 'A used van',
  labels: {
    'false: Buy, true: Walk': 'Buy only if it passes', 'false: Buy, true: Buy': 'Buy whatever they say',
    'false: Walk, true: Walk': 'Walk away now', 'false: Walk, true: Buy': 'Buy only if it fails',
    faulty: 'Gearbox is failing', van: 'The van',
  },
};

/** A hundred vans like this one, sorted by how the gearbox is and what the mechanic would say. */
function Hundred({ faulty, hit, alarm }) {
  const groups = [
    ['Sound, and it passes', (1 - faulty) * (1 - alarm), 'var(--p3)', 'You buy a good van'],
    ['Failing, but it passes', faulty * (1 - hit), 'var(--measure)', 'You buy a bad one'],
    ['Failing, and you are warned', faulty * hit, 'var(--p2)', 'You were right to walk'],
    ['Sound, but you are warned', (1 - faulty) * alarm, 'var(--px)', 'You walk from a good van'],
  ];
  // Whole vans that still add up to a hundred: the largest remainders round up.
  const counts = groups.map(g => Math.floor(g[1] * 100)), order = groups.map((g, i) => [g[1] * 100 % 1, i]).sort((a, b) => b[0] - a[0]);
  for (let i = 0, spare = 100 - counts.reduce((a, b) => a + b); i < spare; i++) counts[order[i][1]]++;
  const vans = groups.flatMap((g, i) => Array(counts[i]).fill(g[2]));
  return html`<figure class="o-chart" style="display:flex;flex-wrap:wrap;gap:20px 36px;align-items:center" data-hundred=${counts.join()}>
    <svg viewBox="0 0 400 100" style="flex:1 1 320px;max-width:440px" role="img" aria-label="A hundred vans: ${groups.map((g, i) => `${counts[i]} ${g[0].toLowerCase()}`).join('; ')}">
      ${vans.map((color, i) => html`<g transform="translate(${Math.floor(i / 5) * 20},${i % 5 * 20 + 3})" fill=${color}><path d="M1.5 0H10q1 0 1.6.8L14 4.6l1.6.8q.6.4.6 1.2V10H0V1.5Q0 0 1.5 0z" /><path d="M9 1.6h1.2l1.7 2.9H9z" fill="var(--surface)" /><circle cx="4" cy="10" r="2.2" stroke="var(--surface)" /><circle cx="12.4" cy="10" r="2.2" stroke="var(--surface)" /></g>`)}</svg>
    <div style="flex:1 1 250px;display:grid;gap:9px;font-size:14px">${groups.map(([what, , color, then], i) => html`<div style="display:grid;grid-template-columns:14px 28px 1fr;gap:8px"><i class="o-dot" style="background:${color};margin-top:6px"></i><b>${counts[i]}</b><span>${what}<br /><small style="font-size:12.5px">${then}</small></span></div>`)}</div>
  </figure>`;
}

export default function UsedVan({ model }) {
  const [faulty, hit, alarm] = ['faulty', 'inspection.1', 'inspection.2'].map(k => model.knob(k)?.value ?? 0);
  const passed = (1 - faulty) * (1 - alarm) + faulty * (1 - hit), bad = passed ? faulty * (1 - hit) / passed : 0;
  return html`<${Page} controls=${html`
    <${Slider} knob="faulty" label="Chance the gearbox is failing" format="percent" hint="Judged by its age and mileage." />
    <${Slider} knob="inspection.1" label="Mechanic spots a failing one" format="percent" hint="Of failing gearboxes, the share caught." />
    <${Slider} knob="inspection.2" label="Mechanic warns about a sound one" format="percent" hint="Of sound ones, the share called bad." />
    <${Slider} knob="sound_value" label="Worth, if sound" hint="What similar vans nearby sell for." />
    <${Slider} knob="repair" label="A new gearbox" hint="What you pay if you buy a failing one." />`}>
    <h1>Is it worth having a mechanic look at the van first?</h1>
    <p class="lead">The seller wants $6,000. A sound van like it is worth <${Knob} name="sound_value" />, but there is a <${Knob} name="faulty" /> chance the gearbox is on its way out, and that costs <${Knob} name="repair" /> to put right.</p>
    <${Verdict} root="van" labels=${['Best plan for Friday']} showDeltas />
    <h2>A hundred vans like this one</h2>
    <p>Of the vans that pass, ${chance(bad)} still have a bad gearbox. Without a mechanic it would be ${chance(faulty)}.</p>
    <${Hundred} ...${{ faulty, hit, alarm }} />
    <h2>What you walk away with</h2>
    <p>Each plan has only a few possible endings. Buying only after a pass makes <${Val} root="van" policy="false: Buy, true: Walk" stat="mean" /> on average, and loses money in <${Val} root="van" policy="false: Buy, true: Walk" prob=${{ op: '<', value: 0 }} /> of worlds.</p>
    <${Density} root="van" policies=${['false: Buy, true: Walk', 'false: Buy, true: Buy', 'false: Walk, true: Walk']} refs=${[{ value: 0, label: 'Break even' }]} showMean />
    <h2>What would change the plan</h2>
    <${Levers} root="van" />
    <details class="appendix"><summary>Sources, assumptions and structure</summary><${Assumptions} /><${XrayPreview} root="van" /></details>
  <//>`;
}
