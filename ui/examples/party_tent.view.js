import { html, useState, useStore, useWidth, Page, Verdict, Density, Slider, Knob, Val, Levers, Assumptions, XrayPreview, chance, percent, show } from 'omen-ui';

const FOLLOW = 'false: Open, true: Tent', ALWAYS = 'false: Tent, true: Tent', NEVER = 'false: Open, true: Open', OPPOSITE = 'false: Tent, true: Open';
export const config = {
  title: 'A tent for Saturday',
  labels: { [FOLLOW]: 'Rent if Thursday says rain', [ALWAYS]: 'Rent whatever it says', [NEVER]: 'Never rent', [OPPOSITE]: 'Rent if Thursday says dry', rain: 'Saturday’s weather', party: 'The party' },
};
const COLORS = { [FOLLOW]: 'var(--p3)', [ALWAYS]: 'var(--p1)', [NEVER]: 'var(--p4)', [OPPOSITE]: 'var(--p2)' }, usd = v => show(v, { unit: 'USD' });
const RAIN = 'color-mix(in srgb, var(--fact) 20%, var(--surface))', DRY = 'color-mix(in srgb, var(--scenario) 13%, var(--surface))', RUIN = 'color-mix(in srgb, var(--measure) 24%, var(--surface))';

/** One Saturday, twenty units square: its sky, and a table that is under a tent or is not. */
const Saturday = ({ wet, tent, x = 0, y = 0 }) => html`<g transform="translate(${x},${y})">
  <rect x="0.7" y="0.7" width="18.6" height="18.6" rx="3" style="fill:${wet ? tent ? RAIN : RUIN : DRY}" />
  ${wet ? html`<path d="M5 2.6l-1.2 3M10 2.6l-1.2 3M15 2.6l-1.2 3M17.8 6l-1.2 3" stroke="var(--fact)" stroke-width="1" stroke-linecap="round" />` : html`<circle cx="15.4" cy="4.6" r="1.9" fill="var(--scenario)" />`}
  ${tent && html`<path d="M4 10.5V17M16 10.5V17" stroke="var(--p1)" stroke-width="1" /><path d="M2.4 11Q8.6 9 10 4.2Q11.4 9 17.6 11z" fill="var(--p1)" />`}
  <path d="M6 13.4h8M7.4 13.4V17M12.6 13.4V17" stroke=${wet && !tent ? 'var(--measure)' : 'var(--ink2)'} stroke-width="1.3" stroke-linecap="round" fill="none" /></g>`;

/** A hundred Saturdays, dry calls on the left and wet calls on the right, with the rain where they meet. */
function Hundred({ model, rain, hit, alarm, price, spoiled }) {
  // Until the reader picks a plan, and after they pick the best one, the picture shows whichever is best.
  const [box, W] = useWidth(), [picked, pick] = useState(null), best = model.ranking('party')?.best ?? [];
  const plan = picked ?? best[0] ?? FOLLOW, tents = [/false: Tent/.test(plan), /true: Tent/.test(plan)], plans = [FOLLOW, ALWAYS, NEVER, ...[OPPOSITE].filter(p => p === plan || best.includes(p))];
  const groups = [[false, 0, (1 - rain) * (1 - alarm)], [true, 0, rain * (1 - hit)], [true, 1, rain * hit], [false, 1, (1 - rain) * alarm]];
  // Whole Saturdays that still add up to a hundred: the largest remainders round up.
  const exact = groups.map(g => Number((g[2] * 100).toFixed(6))), counts = exact.map(Math.floor), order = exact.map((e, i) => [e % 1, i]).sort((a, b) => b[0] - a[0]);
  for (let i = 0, spare = 100 - counts.reduce((a, b) => a + b); i < spare; i++) counts[order[i][1]]++;
  const rows = W < 520 ? 10 : 5, wide = (100 / rows + 1) * 20 + 8, calls = [counts[0] + counts[1], counts[2] + counts[3]], start = [0, wide - Math.ceil(calls[1] / rows) * 20];
  const days = [0, 1].flatMap(call => groups.flatMap(([wet, c], i) => c === call ? Array(counts[i]).fill(wet) : []).map((wet, i) => ({ wet, tent: tents[call], x: start[call] + Math.floor(i / rows) * 20, y: i % rows * 20 })));
  const count = (wet, tent) => days.filter(d => d.wet === wet && d.tent === tent).length, kinds = [[true, true, 'Rain, and a tent', price], [false, true, 'Dry, tent not needed', price], [false, false, 'Dry, no tent', 0], [true, false, 'Rain, no tent', spoiled]];
  const total = kinds.reduce((sum, [wet, tent, , cost]) => sum + count(wet, tent) * cost, 0);
  return html`<div class="o-pick"><span id="plan">Suppose you</span><div class="o-segments" role="radiogroup" aria-labelledby="plan">${plans.map(p => html`<button role="radio" aria-checked=${String(p === plan)} onClick=${() => pick(p === best[0] ? null : p)}>${model.label(p).replace(/^./, c => c.toLowerCase())}</button>`)}</div></div>
  <figure class="o-chart" ref=${box} data-saturdays=${counts.join()} data-total=${Math.round(total)}>
    <div style="display:flex;justify-content:space-between;margin-bottom:7px;line-height:1.35">${['dry', 'rain'].map((call, i) => html`<span style="text-align:${i ? 'right' : 'left'}"><b>Thursday says ${call}</b><br /><small style="font-size:12.5px">${calls[i]} times, and you ${tents[i] ? 'rent' : 'don’t'}</small></span>`)}</div>
    <svg viewBox="0 0 ${wide} ${rows * 20}" style="display:block;width:100%" role="img" aria-label="A hundred Saturdays: ${kinds.map(([wet, tent, what]) => `${count(wet, tent)} ${what.toLowerCase()}`).join('; ')}">${days.map(d => html`<${Saturday} ...${d} />`)}</svg>
    <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(250px,1fr));gap:8px 44px;margin-top:18px;font-size:14px">${kinds.map(([wet, tent, what, cost]) => { const n = count(wet, tent); return html`<div style="display:grid;grid-template-columns:22px 26px 1fr auto;gap:9px;align-items:center;opacity:${n ? 1 : 0.45}"><svg viewBox="0 0 20 20" aria-hidden="true"><${Saturday} ...${{ wet, tent }} /></svg><b>${n}</b><span>${what}</span><span style="color:var(--ink2)">${cost ? `${usd(cost)} each` : 'free'}</span></div>`; })}</div>
  </figure>
  <p>That comes to about ${usd(total)} over a hundred Saturdays, or ${usd(total / 100)} for each.</p>`;
}

/** What each plan costs at every chance of rain. The lines are arithmetic, the dots are the simulation, and the reader can drag the day. */
function Break({ model, rain, hit, alarm, price, spoiled }) {
  const store = useStore(), [box, width] = useWidth(), [held, hold] = useState(false), W = Math.max(240, width), H = 280, L = 48, R = W - 14, B = H - 58, top = price * 2.2 || 1;
  const cost = { [NEVER]: p => p * spoiled, [FOLLOW]: p => (p * hit + (1 - p) * alarm) * price + p * (1 - hit) * spoiled, [ALWAYS]: () => price }, plans = Object.keys(cost);
  const x = p => L + p * (R - L), y = v => B - Math.min(v, top * 1.2) / top * (B - 14), steps = Array.from({ length: 201 }, (_, i) => i / 200), cheapest = p => plans.reduce((a, b) => cost[b](p) < cost[a](p) - 1e-9 ? b : a);
  // The stretches of the axis where one plan is cheapest.
  const bands = steps.reduce((out, p) => { const plan = cheapest(p), last = out.at(-1); if (last?.plan === plan) last.to = p; else out.push({ plan, from: last ? last.to : 0, to: p }); return out; }, []);
  const move = (e, commit) => { const b = e.currentTarget.getBoundingClientRect(); store.setKnob('rain', Math.round(Math.max(0.01, Math.min(0.99, ((e.clientX - b.left) / b.width * W - L) / (R - L))) * 100) / 100, { commit }); };
  const ends = { [NEVER]: 'Never', [FOLLOW]: 'Listen', [ALWAYS]: 'Always' };
  return html`<figure class="o-chart" ref=${box} data-break=${bands.map(b => `${ends[b.plan]} to ${b.to}`).join()}><svg viewBox="0 0 ${W} ${H}" style="display:block;width:100%;height:${H}px;font-size:12.5px;fill:var(--ink2);cursor:ew-resize;touch-action:pan-y" role="img"
      aria-label="Average cost by chance of rain. ${bands.map(b => `${model.label(b.plan)} is cheapest from ${percent(b.from)} to ${percent(b.to)}`).join('. ')}"
      onPointerDown=${e => { e.preventDefault(); e.currentTarget.setPointerCapture(e.pointerId); hold(true); move(e, false); }} onPointerMove=${e => held && move(e, false)} onPointerUp=${e => { if (held) { hold(false); move(e, true); } }} onPointerCancel=${() => { if (held) { hold(false); store.setKnob('rain', rain); } }}>
    <clipPath id="party-plot"><rect x=${L} y="0" width=${R - L} height=${B} /></clipPath><rect width=${W} height=${H} fill="transparent" />
    ${[0, 1, 2].map(k => html`<path d="M${L},${y(price * k)}H${R}" stroke="var(--line)" /><text x=${L - 8} y=${y(price * k) + 4} text-anchor="end">${usd(price * k)}</text>`)}
    <g clip-path="url(#party-plot)" fill="none">${plans.map(plan => html`<path d="M${steps.map(p => `${x(p).toFixed(1)},${y(cost[plan](p)).toFixed(1)}`).join('L')}" stroke=${COLORS[plan]} stroke-width="1.5" opacity="0.5" />`)}
      ${bands.map(b => html`<path d="M${steps.filter(p => p >= b.from && p <= b.to).map(p => `${x(p).toFixed(1)},${y(cost[b.plan](p)).toFixed(1)}`).join('L')}" stroke=${COLORS[b.plan]} stroke-width="4" stroke-linecap="round" />`)}</g>
    ${bands.map(b => html`<rect x=${x(b.from) + 1} y=${B + 4} width=${Math.max(1, x(b.to) - x(b.from) - 2)} height="5" rx="2.5" fill=${COLORS[b.plan]} />${x(b.to) - x(b.from) > 52 && html`<text x=${(x(b.from) + x(b.to)) / 2} y=${B + 25} text-anchor="middle" style="font-weight:600;fill:var(--ink)">${ends[b.plan]}</text>`}`)}
    <text x=${L} y=${H - 6}>0%</text><text x=${R} y=${H - 6} text-anchor="end">100%</text><text x=${(L + R) / 2} y=${H - 6} text-anchor="middle">chance of rain</text>
    <path d="M${x(rain)},6V${B + 11}" stroke="var(--ink)" stroke-dasharray=${held ? 'none' : '3 3'} />
    ${plans.map(plan => { const mean = model.stat('party', 'mean', { policy: plan }); return mean != null && -mean <= top && html`<circle cx=${x(rain)} cy=${y(-mean)} r="5.5" fill=${COLORS[plan]} stroke="var(--surface)" stroke-width="2" data-plan=${ends[plan]} data-mean=${-mean} data-exact=${cost[plan](rain).toFixed(2)} />`; })}
    <text x=${x(rain) + (rain > 0.8 ? -8 : 8)} y="16" text-anchor=${rain > 0.8 ? 'end' : 'start'} style="font-weight:600;fill:var(--ink);paint-order:stroke;stroke:var(--surface);stroke-width:5px">${percent(rain)}</text>
  </svg><figcaption class="o-legend">${plans.map(p => html`<span><i class="o-dot" style="background:${COLORS[p]}"></i>${model.label(p)}</span>`)}<span>Lines are exact. Dots are this run.</span></figcaption></figure>`;
}

export default function PartyTent({ model }) {
  const [rain, hit, alarm, spoiled] = ['rain', 'bulletin.1', 'bulletin.2', 'spoiled'].map(k => model.knob(k)?.value ?? 0), mean = policy => model.stat('party', 'mean', { policy });
  // The price is a fact, so it has no slider. The run says what it is, and the source says so until then.
  const price = Math.abs(mean(ALWAYS) ?? 200), wet = rain * hit + (1 - rain) * alarm, ifWet = wet ? rain * hit / wet : rain, ifDry = wet < 1 ? rain * (1 - hit) / (1 - wet) : rain, line = spoiled ? price / spoiled : Infinity, turns = (ifWet > line) !== (ifDry > line);
  const deaf = (mean(ALWAYS) ?? 0) >= (mean(NEVER) ?? 0) ? ALWAYS : NEVER, gain = Math.max(mean(FOLLOW) ?? 0, mean(OPPOSITE) ?? -Infinity) - (mean(deaf) ?? 0), facts = { model, rain, hit, alarm, price, spoiled };
  return html`<${Page} controls=${html`
    <${Slider} knob="rain" label="Chance of rain" format="percent" hint="On any Saturday in June." />
    <${Slider} knob="spoiled" label="Food and chairs" hint="What you lose if it rains with no tent." />
    <h3>How good is Thursday’s forecast?</h3>
    <${Slider} knob="bulletin.1" label="Wet Saturdays it calls" format="percent" hint="When it will rain, how often it says so." />
    <${Slider} knob="bulletin.2" label="Dry Saturdays it calls wet" format="percent" hint="False alarms, when it will stay dry." />`}>
    <h1>Should you rent a tent for Saturday’s garden party?</h1>
    <p class="lead">The tent costs ${usd(price)}. Without one, rain ruins <${Knob} name="spoiled" /> of food and chairs, and it rains on <${Knob} name="rain" /> of June Saturdays. The shop needs an answer on Thursday, just after a forecast that catches <${Knob} name="bulletin.1" /> of wet Saturdays and cries rain before <${Knob} name="bulletin.2" /> of dry ones.</p>
    <${Verdict} root="party" labels=${['Best plan for Thursday']} showDeltas />

    <h2>A hundred Saturdays like this one</h2>
    <p>${line < 1 ? `The tent pays for itself when rain is likelier than ${chance(line)}, which is ${usd(price)} out of ${usd(spoiled)}.` : 'The tent costs at least as much as the rain could ruin, so it never pays for itself.'} Before the forecast, the chance is ${chance(rain)}. If Thursday says rain it becomes ${chance(ifWet)}, and if Thursday says dry, ${chance(ifDry)}.${line < 1 ? turns ? ' Those fall on opposite sides of the line, which is why it pays to listen.' : ' Both fall on the same side of the line, so the forecast can’t change your mind.' : ''}</p>
    <${Hundred} ...${facts} />

    <h2>When is the forecast worth waiting for?</h2>
    ${model.report && html`<p data-worth>With no forecast you would ${deaf === ALWAYS ? 'always rent' : 'never rent'}, and average <${Val} root="party" policy=${deaf} stat="mean" />. ${gain > 0.5 ? `Hearing it first saves about ${usd(Math.round(gain))} a party.` : 'Hearing it first saves nothing at these numbers.'} Drag across the chart to change the chance of rain.</p>`}
    <${Break} ...${facts} />

    <h2>What one Saturday could cost</h2>
    <p>Averages hide the bad days. If you rent only when Thursday says rain, you pay nothing in <${Val} root="party" policy=${FOLLOW} prob=${{ op: '==', value: 0 }} /> of worlds, and more than the tent would have cost in <${Val} root="party" policy=${FOLLOW} prob=${{ op: '<', value: -price }} />.</p>
    <${Density} root="party" policies=${[FOLLOW, ALWAYS, NEVER]} showMean />

    <h2>What would change the plan</h2>
    <p>These come from trying each number in a smaller run, so a turning point can sit a few points from where the lines cross above.</p>
    <${Levers} root="party" />
    <details class="appendix"><summary>Sources, assumptions and structure</summary><${Assumptions} /><${XrayPreview} root="party" /></details>
  <//>`;
}
