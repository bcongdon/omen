// End-to-end check of the static app in headless Chrome, using the real engine.
//   PLAYWRIGHT=/path/to/playwright-core [ONLY=pattern] node test/verify.mjs [screenshot-dir]
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { extname, join, normalize } from 'node:path';
import { MODEL, patch, trajectories } from './fixture.mjs';

const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT ?? 'playwright-core');
const root = new URL('..', import.meta.url).pathname, shots = process.argv[2];
const types = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm', '.svg': 'image/svg+xml' };
const server = createServer(async (req, res) => {
  const path = normalize(decodeURIComponent(new URL(req.url, 'http://x').pathname));
  const fake = path.startsWith('/fixture/'), file = (fake ? path.slice(8) : path).replace(/\/$/, '/index.html');
  try { let body = await readFile(join(root, file)); if (fake && file === '/js/worker.js') body = patch(String(body)); if (fake && file === '/examples/prediction_market_kelly.omn') body = MODEL; res.writeHead(200, { 'content-type': types[extname(file)] ?? 'text/plain' }).end(body); }
  catch { res.writeHead(404).end(); }
});
await new Promise(ok => server.listen(0, '127.0.0.1', ok));
const base = `http://127.0.0.1:${server.address().port}/`;
const browser = await chromium.launch({ channel: 'chrome' });
let failures = 0;

const only = new RegExp(process.env.ONLY ?? '');
async function session(name, steps) {
  if (!only.test(name)) return;
  const page = await browser.newPage({ viewport: { width: 1512, height: 900 } }), noise = [], lines = [];
  page.on('console', m => { if (m.type() === 'error' || m.type() === 'warning') noise.push(m.text()); });
  page.on('pageerror', e => noise.push(e.stack));
  page.on('requestfailed', r => noise.push(`failed ${r.url()}`));
  page.on('response', r => { if (r.status() >= 400) noise.push(`${r.status()} ${r.url()}`); });
  const ok = (label, pass, seen = '') => { if (!pass) failures++; lines.push(`  ${pass ? 'ok  ' : 'FAIL'} ${label}${seen === '' ? '' : `  [${seen}]`}`); };
  const t = {
    page, ok,
    settled: () => page.waitForFunction(() => /worlds in|error|failed|Ready/.test(document.getElementById('status').textContent), null, { timeout: 180000 }),
    panel: id => page.click(`[data-panel=${id}]`),
    text: sel => page.locator(sel).allInnerTexts().then(a => a.join(' ').replace(/\s+/g, ' ')),
    shot: async n => { if (shots) await page.screenshot({ path: join(shots, `${n}.png`) }); },
    open: async (model, under = '') => { await page.goto(`${base}${under}#${model}?mode=xray`); await t.settled(); },
    /** Waits out the pauses between an edit, its check and its run. */
    rerun: async () => { await page.waitForTimeout(900); await t.settled(); },
    source: () => page.inputValue('.editor textarea'),
    drag: async (knob, from, to) => {
      const box = await knob.boundingBox(), y = box.y + box.height / 2;
      await page.mouse.move(box.x + box.width * from, y); await page.mouse.down();
      for (let i = 1; i <= 6; i++) { await page.mouse.move(box.x + box.width * (from + (to - from) * i / 6), y); await page.waitForTimeout(40); }
    },
    edit: async change => { const src = await page.inputValue('.editor textarea'); await page.fill('.editor textarea', change(src)); },
  };
  try { await steps(t); } catch (e) { ok('ran to the end', false, e.message.split('\n')[0]); }
  ok('no console errors, page errors, failed requests or traps', !noise.length, noise.join(' | ').slice(0, 400));
  await page.close();
  console.log([name, ...lines].join('\n'));
}

const graph = async (t, nodes, edges) => {
  const n = await t.page.locator('.node').count(), e = await t.page.locator('#canvas .edge').count();
  // Parallel edges between one pair share a wire, so `edges` counts distinct pairs.
  t.ok('draws every node and edge', n === nodes && e === edges, `${n} nodes, ${e} wires`);
};
/** Records what each request to the engine asks for, as `sent` in the page. */
const listen = page => page.addInitScript(() => {
  globalThis.sent = [];
  const post = Worker.prototype.postMessage;
  Worker.prototype.postMessage = function (m) { if (m.request) sent.push({ op: m.request.op, weighted: 'asOf' in m.request.options, worlds: m.request.options.worlds, sweeps: !m.request.options.noSweeps, data: m.request.data }); return post.call(this, m); };
});
const stray = async t => t.ok('no stray values on screen', !/\b(undefined|NaN|false false|\[object)\b/.test(await t.text('header, .left .problems, .whatif, .xbar, #inspector, .dash')));

await Promise.all([
  session('power_contract_composed', async t => {
    await t.open('power_contract_composed');
    await graph(t, 43, 71);
    t.ok('weights edges after a run', await t.page.locator('.edge.weighted').count() > 0, await t.page.locator('.edge.weighted').count());
    t.ok('keeps three scenario strata apart', await t.page.locator('.stratum').count() === 3, await t.text('.stratum h4'));
    t.ok('both files have tabs', (await t.text('#files')).includes('offshore_commissioning.omn'));
    await t.shot('power-outcomes');
    await t.panel('decisions');
    t.ok('names the MinimaxRegret policy', /Building: Lock, Online: Float CDT \/ MinimaxRegret/.test(await t.text('.verdict')), await t.text('.verdict'));
    t.ok('paired contrasts', await t.page.locator('.deltas tbody tr').count() === 9 && (await t.page.locator('.deltas .forest').first().boundingBox()).width >= 150);
    await t.shot('power-decisions'); await t.page.locator('.deltas').scrollIntoViewIfNeeded(); await t.page.evaluate(() => { document.getElementById('panel').scrollTop = 260; }); await t.shot('power-deltas');
    await t.panel('leverage'); await t.shot('power-leverage'); await stray(t);
    const ends = await t.page.locator('.sweep').evaluateAll(all => Object.entries(Object.groupBy(all, e => e.dataset.status)).map(([k, v]) => `${v.length} ${k}`).sort().join(', '));
    t.ok('says how every sweep ended', ends === '2 flips, 8 stable', ends);
    const rho = (await t.page.locator('.sweep').allInnerTexts()).find(s => s.includes('rho'))?.replace(/\s+/g, ' ') ?? '';
    t.ok('a persistence is swept only below 1', /no flip from ×0\.5 to ×1\.25$/.test(rho.trim()), rho);
    t.ok('a flip gives the value now', /At 1\.39–1\.41 \(now 1\.5\) the choice moves/.test(await t.text('.sweep[data-status=flips]')), (await t.text('.sweep[data-status=flips]')).slice(0, 130));
    t.ok('regret values the hidden outage rate', /Ignore would not change the choice[^⌕]*outage_rate/.test(await t.text('#panel')) && await t.page.locator('.untold').count() === 0, (await t.text('#panel')).slice(0, 200));
    t.ok('sliders say so too', /Choice: no flip from ×0\.5 to ×2/.test(await t.text('.whatif')));
    await t.panel('sources'); t.ok('ledger', await t.page.locator('.panel tbody tr').count() >= 19, await t.text('.counts'));
    await t.panel('tests'); t.ok('tests pass', /1 pass/.test(await t.text('.tally')), await t.text('.tally'));
    await t.page.locator('.node[data-id^="decision:"]').dispatchEvent('click');
    const up = await t.page.locator('.node.up').count(), down = await t.page.locator('.node.down').count();
    t.ok('traces ancestry and impact', up > 5 && down > 1 && (await t.text('#inspector')).includes(`${up} upstream`), `${up} up, ${down} down`);
    await stray(t); await t.shot('power-ancestry');
    const flips = await t.page.locator('.rail .band').count();
    t.ok('flip points on the sliders', flips > 0, flips);
  }),
  session('prediction_market_kelly', async t => {
    await t.open('prediction_market_kelly');
    await graph(t, 21, 23);
    await t.panel('decisions'); t.ok('ranks stakes', /CDT \/ EU/.test(await t.text('.verdict')), await t.text('.verdict'));
    await t.panel('leverage'); t.ok('value of information', /Value of perfect information/.test(await t.text('.lever')), (await t.text('.lever')).slice(0, 110));
    await t.panel('tests'); t.ok('tests pass', /7 pass/.test(await t.text('.tally')), await t.text('.tally'));
    await t.panel('outcomes');
    const before = await t.text('.stat'), knob = t.page.locator('input[type=range]').first();
    const box = await knob.boundingBox();
    await t.page.mouse.move(box.x + box.width * 0.79, box.y + box.height / 2);
    await t.page.mouse.down();
    for (let i = 1; i <= 8; i++) { await t.page.mouse.move(box.x + box.width * (0.79 - i * 0.05), box.y + box.height / 2); await t.page.waitForTimeout(40); }
    await t.page.waitForTimeout(400);
    const live = await t.text('.stat'), drafted = await t.text('#panels');
    t.ok('updates while dragging', live !== before && /draft/.test(drafted));
    await t.page.mouse.up();
    await t.page.waitForTimeout(150); await t.settled();
    t.ok('patches the source', !(await t.page.inputValue('.editor textarea')).includes('uniform(-0.1, 0.1)'), (await t.page.inputValue('.editor textarea')).match(/uniform\(.*?\)/)[0]);
    t.ok('compares with the original', await t.page.locator('.plot .ghost').count() > 0 && await t.page.locator('.shift').count() > 0, await t.page.locator('.shift').count());
    await stray(t); await t.shot('kelly-whatif');
    await t.page.locator('.node').first().dispatchEvent('click');
    await t.page.click('.roots button >> text=skill_now'); await t.page.waitForTimeout(600); await t.settled();
    t.ok('no fan chart without trajectories', await t.page.locator('.fan').count() === 0);
    t.ok('switches report root', await t.page.locator('.node').count() === 12, await t.page.locator('.node').count());
    await t.page.click('.revert'); await t.settled();
    t.ok('reverts', (await t.page.inputValue('.editor textarea')).includes('uniform(-0.1, 0.1)'));
  }),
  session('01_newcomb', async t => {
    await t.page.emulateMedia({ colorScheme: 'dark' });
    await t.open('01_newcomb');
    await graph(t, 14, 16);
    await t.panel('decisions');
    const v = await t.text('.verdict');
    t.ok('CDT two-boxes, EDT and FDT one-box', /TwoBox CDT.*OneBox EDT.*OneBox FDT/.test(v), v);
    await t.panel('tests'); t.ok('tests pass', /3 pass/.test(await t.text('.tally')), await t.text('.tally'));
    await t.page.locator('.node.k-shadow').first().dispatchEvent('click');
    t.ok('shadow has ancestry', await t.page.locator('.node.up').count() > 0); await t.shot('newcomb');
    t.ok('runs its own reports', await t.page.locator('#xnote button').count() === 0 && /causal evidence functional/.test(await t.text('.roots')));
    // Break it, read the card, repair it.
    await t.edit(s => s.replace('enum Box', 'enum Bix')); await t.page.waitForSelector('.problem.error');
    t.ok('live error with a position', /E-NAME.*:\d+:\d+/.test(await t.text('.problem.error')), (await t.text('.problem.error')).slice(0, 90));
    t.ok('keeps the last valid X-ray', await t.page.locator('.node').count() === 14 && await t.page.locator('#veil').isVisible());
    await t.edit(s => s.replace('enum Bix', 'enum   Box')); await t.page.waitForTimeout(900); await t.settled();
    t.ok('recovers', await t.page.locator('.problem.error').count() === 0);
    await t.page.click('#format'); await t.page.waitForTimeout(900); await t.settled();
    t.ok('formats', (await t.page.inputValue('.editor textarea')).includes('enum Box {'));
  }),
  session('04_ellsberg_knightian', async t => {
    await t.open('04_ellsberg_knightian'); await graph(t, 7, 7);
    await t.panel('tests'); t.ok('tests pass, reject block included', /5 pass/.test(await t.text('.tally')) && (await t.text('.checks')).includes('reject'), await t.text('.tally'));
    await t.panel('decisions'); await stray(t); await t.shot('ellsberg');
    t.ok('admissible is not called tied', /Red or Black or Yellow CDT \/ EAdmissible, all admissible, so no single best/.test(await t.text('.verdict')), await t.text('.verdict'));
    await t.panel('leverage'); t.ok('an untested constant says why', /1 constant not tested: not a constant with multiples/.test(await t.text('.untold')), await t.text('.untold summary')); await t.panel('decisions');
    await t.edit(s => s + '\nreport bad = expected(chance(Black));\n'); await t.page.waitForSelector('[data-code=E-SCENARIO]');
    t.ok('live E-SCENARIO', true, (await t.text('[data-code=E-SCENARIO]')).slice(0, 110));
    await t.page.click('[data-code=E-SCENARIO] .code'); await t.page.waitForSelector('#drawer h2');
    t.ok('guide card', /E-SCENARIO: averaging/.test(await t.text('#drawer h2'))); await t.shot('scenario-error');
  }),
  session('05_clairvoyance_and_real_options', async t => {
    await t.open('05_clairvoyance_and_real_options'); await graph(t, 9, 10);
    t.ok('W-ORACLE and W-DECLASSIFY listed', await t.page.locator('[data-code=W-ORACLE]').count() > 0 && await t.page.locator('[data-code=W-DECLASSIFY]').count() > 0);
    await t.panel('tests'); t.ok('tests pass', /8 pass/.test(await t.text('.tally')), await t.text('.tally'));
    await t.edit(s => s + '\nreport bad = under(CDT, EU, Invest, gain(decide @ now Invest(good())));\n'); await t.page.waitForSelector('[data-code=E-CLAIRVOYANCE]');
    t.ok('live E-CLAIRVOYANCE', /:\d+:\d+/.test(await t.text('[data-code=E-CLAIRVOYANCE]')), (await t.text('[data-code=E-CLAIRVOYANCE]')).slice(0, 130));
    await t.page.click('[data-code=E-CLAIRVOYANCE] .code'); await t.page.waitForSelector('#drawer h2'); t.ok('guide card', /E-CLAIRVOYANCE/.test(await t.text('#drawer h2')));
  }),
  session('08_imp_and_transparent_newcomb and offshore_commissioning', async t => {
    await t.open('08_imp_and_transparent_newcomb'); await graph(t, 15, 18);
    await t.panel('tests'); t.ok('tests pass', /12 pass/.test(await t.text('.tally')), await t.text('.tally'));
    await t.page.selectOption('#model', 'offshore_commissioning.omn'); await t.page.waitForTimeout(100); await t.settled();
    await graph(t, 25, 43);
    await t.panel('outcomes'); t.ok('horizon and pending mass', /pending/.test(await t.text('.pill.warn')), await t.text('.pill.warn')); await stray(t); await t.shot('offshore');
    await t.panel('tests'); t.ok('tests pass', /3 pass/.test(await t.text('.tally')), await t.text('.tally'));
    await t.page.click('#worlds label:last-child'); await t.page.waitForTimeout(200); await t.settled();
    await t.page.setViewportSize({ width: 390, height: 844 }); await t.page.waitForTimeout(200);
    t.ok('fits a phone', await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), await t.page.evaluate(() => document.documentElement.scrollWidth)); await t.shot('phone');
    t.ok('takes a world count', /10,000/.test(await t.text('#status')), await t.text('#status'));
  }),
]);

// A die whose lowest face passes its highest when doubled.
const DIE = `let lowest = guess(3, "lowest face");
policy Bet(view: Unit) -> Bool { false }
fn face() -> Int { sample("face", UniformInt(lowest, fact(5, "die")), latent) }
report choice = compare_actions(EU, Bet, if decide @ now Bet(()) && face() > 0 { 1 } else { 0 });
`;
const json = value => ({ name: 'outages.json', mimeType: 'application/json', buffer: Buffer.from(typeof value === 'string' ? value : JSON.stringify(value)) });
const OUTAGES = { hook: 'offshore_commissioning.Outages', schema: 'List<Bool>', standing: 'Fact', source_uri: 'urn:fixture:harbor-log', synced_at: '2029-12-31T00:00:00Z', max_age_days: 7, n: null, value: Array(8).fill(true) };

// This one times the page, so it has the machine to itself.
await session('long labels', async t => {
  await t.page.addInitScript(() => {
    globalThis.seen = { calls: 0, longest: 0, task: 0 };
    const measure = CanvasRenderingContext2D.prototype.measureText;
    CanvasRenderingContext2D.prototype.measureText = function (text) { seen.calls++; seen.longest = Math.max(seen.longest, text.length); return measure.call(this, text); };
    new PerformanceObserver(list => { for (const e of list.getEntries()) seen.task = Math.max(seen.task, e.duration); }).observe({ type: 'longtask' });
  });
  await t.open('prediction_market_kelly');
  const list = Array.from({ length: 10000 }, (_, i) => (1 + (i * 7919 % 997) / 1000).toFixed(3)).join(', '), note = 'e\u0301👩‍🚀🌊'.repeat(8000);
  // What this browser on this machine takes to lay out a text that long once. A slow runner gets a longer budget, in proportion.
  const yard = await t.page.evaluate(text => [1, 2, 3].map(() => {
    const box = document.createElement('div'), began = performance.now(); box.style.cssText = 'position:absolute;visibility:hidden;white-space:pre;font:12px/18px var(--mono)';
    box.append(...text.split(' ').map(w => Object.assign(document.createElement('span'), { textContent: `${w} ` }))); document.body.append(box); box.getBoundingClientRect(); box.remove();
    return performance.now() - began;
  }).sort((a, b) => a - b)[1], list), budget = Math.max(1000, yard * 45);
  for (const [what, source, node, size] of [
    ['literal', `let table = fact([${list}], "generic table");\nreport r = fold(table, 0.0, |a, x| a + x);\n`, 'prediction_market_kelly.table#value', list.length],
    ['note', `report r = guess(2, "${note}") * 2;\n`, null, note.length],
  ]) {
    await t.page.evaluate(() => Object.assign(seen, { calls: 0, longest: 0, task: 0 }));
    await t.edit(() => source); await t.rerun();
    const nodes = await t.page.locator('.node').count(), seen = await t.page.evaluate(() => globalThis.seen);
    // Nine measurements for each of two lines of text, over at most four redraws.
    t.ok(`a ${Math.round(size / 1000)} KB ${what} costs few measurements`, nodes > 1 && nodes < 9 && seen.calls >= nodes * 2 && await t.page.locator('.problem.error').count() === 0 && seen.calls <= nodes * 2 * 9 * 4 && seen.longest < 1700, `${seen.calls} calls over ${nodes} nodes, longest ${seen.longest}`);
    t.ok(`a ${what} that long never holds the page up`, seen.task < budget, `longest task ${Math.round(seen.task)} of ${Math.round(budget)} ms`);
    t.ok('labels are cut between characters', await t.page.evaluate(() => [...document.querySelectorAll('.node text, .node')].every(n => (n.getAttribute('aria-label') ?? n.textContent).isWellFormed())) && (await t.page.locator('.node .title, .node .sub').allTextContents()).some(s => s.endsWith('…')));
    await (node ? t.page.locator(`.node[data-id="${node}"]`) : t.page.locator('.node.k-source')).first().dispatchEvent('click');
    const more = t.page.locator('#inspector .more').last(), short = (await t.page.locator('#inspector').textContent()).length;
    await more.click();
    const whole = (await t.page.locator('#inspector').textContent()).length;
    t.ok('the inspector holds the whole text behind a button', short < 2500 && whole > size, `${short} then ${whole} characters`);
    if (node) await t.shot('long-label');
    await more.click(); t.ok('and folds it away again', (await t.page.locator('#inspector').textContent()).length === short);
  }
});
await Promise.all([
  session('a file with checks and no report', async t => {
    await t.open('01_newcomb');
    await t.edit(s => s.replace(/^report .*$/gm, '')); await t.rerun();
    t.ok('lifts each ranking into a report', await t.page.locator('.node').count() === 14 && /causal evidence functional/.test(await t.text('.roots')) && await t.page.locator('.problem.error').count() === 0, await t.text('.roots'));
    await t.panel('decisions'); t.ok('and ranks them', /TwoBox CDT.*OneBox EDT.*OneBox FDT/.test(await t.text('.verdict')), await t.text('.verdict'));
    await t.page.click('text=lifted from checks'); t.ok('explains the lifted reports', (await t.text('#drawer')).includes('report causal')); await t.page.keyboard.press('Escape');
    t.ok('leaves the source alone', !(await t.source()).includes('report '));
  }),
  session('a sweep that stops', async t => {
    await t.open('prediction_market_kelly');
    await t.edit(() => DIE); await t.rerun(); await t.panel('leverage');
    const failed = t.page.locator('.sweep[data-status=failed]');
    t.ok('names the range that ran and the error', await failed.count() === 1 && /no flip from ×0\.667 to ×1\.33, and a run beyond that stopped with E-NUMERIC/.test(await t.text('.sweep[data-status=failed]')), await t.text('.sweeps'));
    await failed.locator('.ends .link').click(); await t.page.waitForSelector('#drawer h2');
    t.ok('and the code opens its guide card', /E-NUMERIC/.test(await t.text('#drawer h2')));
  }),
  session('the top bar', async t => {
    await t.open('prediction_market_kelly');
    const mark = await t.page.locator('h1 img').evaluate(i => ({ drawn: i.complete && i.naturalWidth > 0, size: i.getBoundingClientRect().width }));
    t.ok('shows the icon beside the name', mark.drawn && mark.size === 22 && await t.text('h1') === 'Omen', JSON.stringify(mark));
    t.ok('and in the tab', await t.page.evaluate(async () => { const r = await fetch(document.querySelector('link[rel=icon]').href); return r.ok && (await r.text()).startsWith('<svg'); }));
    for (const width of [1280, 1366, 1440, 1512]) {
      await t.page.setViewportSize({ width, height: 800 });
      // Every height the bar has while it works, and then with the longest texts it can show.
      const seen = await t.page.evaluate(async () => {
        const bar = document.querySelector('body > header'), box = document.getElementById('status'), heights = new Set(), texts = new Set();
        const look = () => { heights.add(bar.offsetHeight); texts.add(box.textContent.replace(/[\d.,]+/g, '#')); };
        const watch = new MutationObserver(look); watch.observe(box, { childList: true, characterData: true, subtree: true });
        document.getElementById('run').click();
        await new Promise(ok => { const wait = () => { look(); /worlds in/.test(box.textContent) && texts.size > 2 ? ok() : setTimeout(wait, 20); }; wait(); });
        watch.disconnect();
        const was = box.textContent;
        box.textContent = 'Simulating 10,000 worlds 12.3 s';
        const whole = box.scrollWidth <= box.clientWidth;
        for (const text of ['Ready', 'Simulating 10,000 worlds 12.3 s', 'Edited since the last run', 'x'.repeat(300), was]) { box.textContent = text; look(); }
        return { heights: [...heights], texts: texts.size, whole };
      });
      t.ok(`is one steady row at ${width}`, seen.heights.length === 1 && seen.heights[0] < 60 && seen.whole, JSON.stringify(seen));
    }
  }),
  session('a slider inside a node', async t => {
    await t.open('forecast_sizing'); await t.settled(); await t.page.waitForTimeout(500);
    const ids = await t.page.locator('.node.k-source').evaluateAll(all => all.map(n => n.dataset.id));
    for (const id of ids) { await t.page.locator(`.node[data-id="${id}"]`).dispatchEvent('click'); if (await t.page.locator('#inspector .inline input[type=range]').count()) break; }
    const bar = t.page.locator('#inspector .inline input[type=range]'); await bar.scrollIntoViewIfNeeded();
    const box = await bar.boundingBox(), y = box.y + box.height / 2;
    await bar.evaluate(e => { const pane = document.getElementById('inspector'); globalThis.track = { bar: e, tops: new Set(), heights: new Set() }; const look = () => { const at = e.getBoundingClientRect(); track.tops.add(`${Math.round(at.left)},${Math.round(at.top)}`); track.heights.add(pane.offsetHeight); track.frame = requestAnimationFrame(look); }; look(); });
    const from = await bar.inputValue();
    await t.page.mouse.move(box.x + box.width * .5, y); await t.page.mouse.down();
    for (let i = 1; i <= 12; i++) { await t.page.mouse.move(box.x + box.width * (.5 + i * .03), y); await t.page.waitForTimeout(60); }
    await t.page.waitForTimeout(400);
    const live = await t.page.evaluate(() => ({ same: track.bar.isConnected, tops: [...track.tops], heights: [...track.heights], value: track.bar.value }));
    t.ok('stays in place under the pointer', live.same && live.tops.length === 1 && live.heights.length === 1 && live.value !== from, JSON.stringify(live));
    t.ok('and still drafts as it moves', /draft/.test(await t.text('#panels')));
    await t.page.mouse.up(); await t.page.waitForTimeout(150); await t.settled(); await t.page.waitForTimeout(300);
    t.ok('is up to date once the run is done', await bar.inputValue() === live.value && await t.page.evaluate(() => { cancelAnimationFrame(track.frame); return !track.bar.isConnected; }) && await bar.evaluate(e => e === document.activeElement), await bar.inputValue());
    // Another node's slider, with a drawn node open: its numbers change without its text coming and going.
    await t.page.locator('.node.k-believe').first().dispatchEvent('click');
    await t.page.evaluate(() => { const pane = document.getElementById('inspector'); globalThis.seen = new Set(); new MutationObserver(() => seen.add(/Run the model for|No pooled/.test(pane.textContent) ? 'bare' : /Across [\d,]+ draws/.exec(pane.textContent)?.[0])).observe(pane, { childList: true, subtree: true }); });
    await t.drag(t.page.locator('#whatif input[type=range]').first(), .5, .7); await t.page.waitForTimeout(500);
    const seen = await t.page.evaluate(() => [...globalThis.seen]); await t.page.mouse.up(); await t.page.waitForTimeout(150); await t.settled();
    t.ok('an open node never loses its summary to a drag', seen.length > 0 && !seen.includes('bare'), seen.join());
    await stray(t);
  }),
  session('a slider used while a run ends', async t => {
    await t.open('port_buffer'); await t.settled(); await t.page.waitForTimeout(500);
    const ids = await t.page.locator('.node.k-source').evaluateAll(all => all.map(n => n.dataset.id)), wide = []; let sliders = 0;
    for (const id of ids) {
      await t.page.locator(`.node[data-id="${id}"]`).dispatchEvent('click');
      const over = await t.page.evaluate(() => { const pane = document.getElementById('inspector'), top = pane.querySelector('.inline .top'); return top && [pane.scrollWidth - pane.clientWidth, top.scrollWidth - top.clientWidth, top.offsetHeight > 26]; });
      if (over) { sliders++; if (over.some(Boolean)) wide.push(id); }
    }
    t.ok('no slider is wider than its panel', sliders > 5 && !wide.length, wide.join());
    await t.page.evaluate(id => document.querySelector(`.node[data-id="${id}"]`).dispatchEvent(new MouseEvent('click', { bubbles: true })), ids.find(id => id.includes('air_premium')));
    const finish = async () => { await t.settled(); await t.page.waitForTimeout(500); }, pick = type => t.page.locator(`#inspector .inline input[type=${type}]`), kept = () => t.page.evaluate(() => globalThis.kept.isConnected);
    // Where the runs find their control: pressed but not moved, then half typed.
    await pick('range').evaluate(e => { globalThis.kept = e; e.scrollIntoView(); e.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true })); document.getElementById('run').click(); }); await t.page.waitForTimeout(50); await finish();
    t.ok('a pressed slider is not replaced', await kept());
    await pick('range').evaluate(e => e.dispatchEvent(new PointerEvent('pointerup', { bubbles: true }))); await t.page.waitForTimeout(100);
    t.ok('and is brought up to date when released', !await kept() && await pick('range').count() === 1);
    await pick('number').click(); await pick('number').press('ControlOrMeta+a'); await t.page.keyboard.type('13'); await pick('number').evaluate(e => { globalThis.kept = e; document.getElementById('run').click(); }); await t.page.waitForTimeout(50); await finish();
    t.ok('a half typed number survives a run', await kept() && await pick('number').inputValue() === '13');
    await t.page.keyboard.type('00'); await t.page.keyboard.press('Enter'); await t.page.waitForTimeout(150); await finish();
    t.ok('and counts once it is entered', !await kept() && await pick('number').inputValue() === '1300' && /air_premium = guess\(1300\.USD/.test(await t.source()), await pick('number').inputValue());
    await stray(t);
  }),
  session('typed holes', async t => {
    await t.open('05_clairvoyance_and_real_options');
    await t.edit(s => s.replace('fn early() -> Rat { gain(decide @ now Invest(false)) }', 'fn early() -> Rat { gain(decide @ now Invest(?)) }')); await t.page.waitForSelector('[data-code=E-TYPE]');
    t.ok('a hole in a decision view says what it needs', /E-TYPE 05_clairvoyance_and_real_options\.omn:21:46 This hole needs Bool, public by now\./.test(await t.text('[data-code=E-TYPE]')), await t.text('[data-code=E-TYPE]'));
    t.ok('and is marked in the source', (await t.page.locator('.paint .mark-error').allTextContents()).includes('?')); await t.shot('hole');
    await t.edit(() => 'let price = guess(7.USD, "ask");\nlet fee = guess(1.USD, "fee");\nfn total() -> USD { price + ? }\nreport r = total();\n'); await t.page.waitForSelector('.use');
    t.ok('offers what fits', /could be fee.*could be price/.test(await t.text('[data-code=E-TYPE] ul')), await t.text('[data-code=E-TYPE] ul'));
    await t.page.locator('.use').first().click(); await t.rerun();
    t.ok('and writes it in', (await t.source()).includes('{ price + fee }') && await t.page.locator('.problem.error').count() === 0 && /^8/.test(await t.text('.orow .stat b')), await t.text('.orow .stat'));
  }),
  session('rankings per scenario', async t => {
    await t.open('prediction_market_kelly');
    await t.edit(() => `enum Season { Dry, Wet }
enum Crop { Rice, Maize }
policy Plant(view: Unit) -> Crop { Rice }
let rice = guess(9, "rice yield in a wet season");
let maize = guess(5, "maize yield");
fn grow() -> Rat {
    let season = scenario(Season);
    let crop = decide @ now Plant(());
    if crop == Maize { maize } else if season == Wet { rice } else { 1 }
}
report plan = by_scenario(Season, compare_actions(EU, Plant, grow()));
`); await t.rerun();
    const best = await t.page.locator('.stratum').evaluateAll(all => all.map(s => `${s.querySelector('h4').textContent}: ${[...s.querySelectorAll('.orow.best .who')].map(w => w.title)}`).join(', '));
    t.ok('marks the best choice of each scenario', best === 'Season=Dry: Maize, Season=Wet: Rice', best);
    await t.panel('decisions'); const cards = await t.text('.decision'); t.ok('a card names its scenario', /plan · Season=Dry ▶ Maize .*plan · Season=Wet ▶ Rice /.test(cards), cards); await t.shot('strata-decisions');
    await t.panel('leverage'); const sweeps = await t.text('.sweeps'); t.ok('sweeps stay apart too', /plan · Season=Dry rice.*no flip.*plan · Season=Wet rice.*At 5–6 \(now 9\)/.test(sweeps), sweeps.slice(0, 200)); t.ok('a slider names the scenario its flip belongs to', /Choice flips near 5\.5 \(Season=Wet\)/.test(await t.text('.whatif'))); await stray(t); await t.shot('strata-leverage');
  }),
  session('compound units', async t => {
    await t.open('prediction_market_kelly');
    await t.edit(() => `let price = guess(200.USD / 1.Share, "test");
let toll = preference(2.5.USD / 1.Share, "decimal");
let share = guess(1/4, "plain rational");
let third = guess(1/3.USD, "one over three dollars");
let pair = guess(200.USD / 2.Share, "not one share");
let sum = guess(200.USD / 1.Share + 1.USD / 1.Share, "an expression");
let order = guess(3.crate, "a declared unit");
unit Share;
unit crate = 12 * Share;
report r = (price + toll + pair + sum) * order * share * third;
`); await t.rerun();
    const knobs = await t.page.locator('.knob').evaluateAll(all => all.map(k => [k.querySelector('.name').textContent, k.querySelector('.value').value, k.querySelector('.unit').textContent].join(' ').trim()));
    t.ok('one slider per plain or compound literal, none for expressions', knobs.join('|') === 'price 200 USD/Share|toll 2.5 USD/Share|share 0.25|order 3 crate', knobs.join(', '));
    t.ok('the model is valid', await t.page.locator('.problem.error').count() === 0, await t.text('.problems'));
    const before = await t.text('.stat');
    await t.drag(t.page.getByRole('slider', { name: 'price', exact: true }), 0.4, 0.7);
    await t.page.waitForTimeout(300); t.ok('updates while dragging', await t.text('.stat') !== before);
    await t.page.mouse.up(); await t.rerun();
    const line = (await t.source()).split('\n')[0], moved = Number(/guess\(([\d.]+)\.USD \/ 1\.Share, "test"\)/.exec(line)?.[1]);
    t.ok('moves only the coefficient', moved > 250, line);
    await t.page.getByRole('spinbutton', { name: 'toll value' }).fill('3.75'); await t.page.keyboard.press('Enter'); await t.rerun();
    t.ok('takes a typed decimal', (await t.source()).includes('preference(3.75.USD / 1.Share, "decimal")') && await t.page.locator('.problem.error').count() === 0);
    await t.shot('compound-units');
  }),
  session('data file', async t => {
    await listen(t.page);
    const load = async (file, wait = true) => { await t.page.evaluate(() => { sent.length = 0; }); await t.page.setInputFiles('#data-file', file); if (wait) await t.rerun(); else await t.page.waitForTimeout(400); };
    const state = async () => { await t.panel('sources'); const ledger = await t.text('#panel'); await t.panel('tests'); const checks = await t.text('.checks'); await t.panel('outcomes'); return { ledger, checks, outcome: await t.text('.orow .stat') }; };
    await t.open('offshore_commissioning');
    const first = await state();
    t.ok('starts on the fixture', first.ledger.includes('urn:fixture:offshore_commissioning.Outages') && await t.page.locator('#data-badge').isHidden(), first.outcome);
    const text = JSON.stringify([OUTAGES], null, 2);
    await load(json(text));
    const second = await state(), sent = await t.page.evaluate(() => globalThis.sent);
    t.ok('names the file and counts its hooks', (await t.text('#data-badge')) === '1 hook · outages.json', await t.text('#data-badge'));
    t.ok('the ledger cites the snapshot', second.ledger.includes('urn:fixture:harbor-log') && !second.ledger.includes('urn:fixture:offshore'));
    t.ok('the simulation reads it', second.outcome !== first.outcome, second.outcome);
    t.ok('the file reaches runs, drafts and the weighted X-ray, not checks, tests or the outline', ['run', 'xray'].every(op => sent.some(m => m.op === op && m.weighted)) && sent.some(m => m.worlds === 250)
      && sent.every(m => m.data === (m.weighted && m.op !== 'test' ? text : '[]')), sent.map(m => `${m.op}${m.weighted ? '*' : ''}:${m.data.length}`).join(' '));
    t.ok('tests keep the fixture by default', second.checks === first.checks);
    await t.shot('data-loaded');
    await t.page.check('#data-tests input'); await t.rerun();
    t.ok('tests use it when asked', (await state()).checks !== first.checks, (await state()).checks.slice(0, 160));
    await t.page.uncheck('#data-tests input'); await t.rerun(); t.ok('and stop when asked', (await state()).checks === first.checks);
    // Dragging compares against the unedited model on the same data.
    await t.drag(t.page.getByRole('slider', { name: 'swell_limit', exact: true }), 0.6, 0.9); await t.page.waitForTimeout(500);
    const drafts = await t.page.evaluate(() => sent.filter(m => m.worlds === 250 && m.op === 'run'));
    t.ok('what-if drafts use the file', drafts.length > 1 && drafts.every(m => m.data === text));
    await t.page.mouse.up(); await t.rerun(); t.ok('with a baseline from the same data', await t.page.locator('.plot .ghost').count() > 0);
    await t.page.click('.revert'); await t.rerun(); t.ok('reverting keeps the file', (await state()).outcome === second.outcome);
    await t.page.selectOption('#model', '01_newcomb.omn'); await t.rerun(); t.ok('another model starts without it', await t.page.locator('#data-badge').isHidden() && await t.page.locator('.problem.error').count() === 0);
    await t.page.selectOption('#model', 'offshore_commissioning.omn'); await t.rerun(); t.ok('coming back restores it', (await state()).outcome === second.outcome);
    await t.page.click('#data-clear'); await t.rerun();
    const last = await state(); t.ok('clearing returns to the fixture', last.outcome === first.outcome && last.ledger === first.ledger && await t.page.locator('#data-clear').isHidden());
    await stray(t);
  }),
  session('data file, refusals', async t => {
    const load = async (file, wait = true) => { await t.page.setInputFiles('#data-file', file); if (wait) await t.rerun(); else await t.page.waitForTimeout(400); };
    await t.open('offshore_commissioning'); await load(json([OUTAGES]));
    const kept = await t.text('.orow .stat');
    await load(json('[{"hook": 1,}]'), false);
    t.ok('broken JSON is refused in place', /E-DATA.*outages\.json is not valid JSON: /.test(await t.text('.problem.error')) && await t.text('.orow .stat') === kept && await t.text('#data-badge') === '1 hook · outages.json', await t.text('.problem.error'));
    await load(json({ not: 'a list' }), false); t.ok('so is anything but an array', /does not hold an array/.test(await t.text('.problem.error')));
    await load(json([{ ...OUTAGES, value: [true, 3] }]));
    t.ok('a bad value names its place in the file', /E-DATA Expected a Boolean\. offshore_commissioning\.Outages, at \/0\/value\/1/.test(await t.text('.problem.error')), await t.text('.problem.error'));
    t.ok('and no old result stays on screen', await t.page.locator('.orow').count() === 0);
    await load(json([OUTAGES, { ...OUTAGES, hook: 'elsewhere.Prices' }])); t.ok('a hook the model never reads is refused', /E-DATA Nothing here reads a hook elsewhere\.Prices/.test(await t.text('.problem.error')), await t.text('.problem.error'));
    await t.page.check('#data-extra input'); await t.rerun(); t.ok('unless extra hooks are allowed', await t.page.locator('.problem.error').count() === 0 && await t.text('.orow .stat') === kept && await t.text('#data-badge') === '2 hooks · outages.json', await t.text('#data-row'));
    await t.page.check('#data-tests input'); await t.rerun(); await t.panel('tests'); t.ok('in tests as well', /3 pass/.test(await t.text('.tally')) && await t.page.locator('.problem.error').count() === 0, await t.text('.tally')); await t.panel('outcomes'); await t.shot('data-extra');
    await t.page.uncheck('#data-tests input'); await t.page.uncheck('#data-extra input'); await t.rerun(); t.ok('off refuses it again', await t.page.locator('[data-code=E-DATA]').count() === 1);
    await load(json('[\n {"hook": "a",\n  "hook": "b"}\n]')); t.ok('a repeated key reaches the engine, with its line', /E-REQUEST.*the key hook appears twice at line 3/.test(await t.text('.problem.error')), await t.text('.problem.error'));
    await load(json(`[${' '.repeat((16 << 20) - 100)}]`)); t.ok('source and data together stay under 16 MiB', /E-REQUEST.*at most 16 MiB/.test(await t.text('.problem.error')), await t.text('.problem.error'));
    await load(json(`[${' '.repeat(16 << 20)}]`), false); t.ok('a larger file is not read', /E-DATA.*outages\.json is 16\.0 MiB/.test(await t.text('.problem.error')), await t.text('.problem.error'));
    await t.page.click('#data-clear'); await t.rerun(); t.ok('clearing recovers', await t.page.locator('.problem.error').count() === 0 && await t.page.locator('.orow').count() > 2);
  }),
  session('data file, tables', async t => {
    const load = async (files, wait = true) => { await t.page.setInputFiles('#data-file', files); if (wait) await t.rerun(); else await t.page.waitForTimeout(400); };
    const file = (name, text) => ({ name, mimeType: 'text/plain', buffer: Buffer.from(text) });
    const ledger = async () => { await t.panel('sources'); const text = await t.text('#panel'); await t.panel('outcomes'); return text; };
    const days = OUTAGES.value.map(String);
    await t.open('offshore_commissioning');
    const fixture = await t.text('.orow .stat');
    await load(json([OUTAGES]));
    const wire = await t.text('.orow .stat');
    for (const [name, eol] of [['outages.csv', '\r\n'], ['Outages.tsv', '\n']]) {
      await t.page.click('#data-clear'); await t.rerun();
      await load(file(name, ['down', ...days].join(eol)));
      const seen = await t.text('.orow .stat');
      t.ok(`${name} gives what the JSON gives`, seen === wire && seen !== fixture && await t.page.locator('.problem.error').count() === 0, seen);
      t.ok('and is cited by name', (await ledger()).includes(`urn:omen:file:${name}`) && (await t.text('#data-badge')) === `1 file · ${name}`, await t.text('#data-badge'));
    }
    await t.shot('data-table');
    await load(file('outages.csv', ['down', 'true', 'n/a'].join('\n')));
    t.ok('a bad cell names file, row and column', /E-DATA outages\.csv row 3, column down: n\/a is not a Bool\./.test(await t.text('.problem.error')), await t.text('.problem.error'));
    await load([json([OUTAGES]), file('outages.csv', 'down\ntrue')]);
    t.ok('several files are read together', /supplied twice/.test(await t.text('.problem.error')) && (await t.text('#data-badge')) === '2 files · outages.json, outages.csv', await t.text('#data-badge'));
    await stray(t);
  }),
  // The fan chart from the engine itself, on a model that declares it.
  session('endowment_trajectory', async t => {
    await listen(t.page);
    await t.page.addInitScript(() => localStorage.setItem('omen-top', '18'));
    await t.open('endowment_trajectory');
    const count = sel => t.page.locator(sel).count(), panel = name => t.page.locator(`figure[data-stratum="GrantDemand=${name}"]`);
    t.ok('a panel for each scenario', await count('.fan figure') === 2 && await count('.fan .stratum') === 2, await t.text('.fan h4'));
    const shapes = await t.page.locator('.fan figure').evaluateAll(all => all.map(f => ['.outer', '.inner', '.mid'].map(c => (f.querySelector(c).getAttribute('d').match(/,/g) ?? []).length)));
    t.ok('bands and median cover all 72 months', JSON.stringify(shapes) === JSON.stringify([[144, 144, 72], [144, 144, 72]]), JSON.stringify(shapes));
    t.ok('25 sample worlds in each panel', await count('.fan .paths path') === 50);
    t.ok('the horizon is on the axis', /2030.*2035/.test(await t.text('.fan .times')), await t.text('.fan .times'));
    await t.page.locator('.fan').scrollIntoViewIfNeeded(); await t.shot('endowment-fan');
    // Low demand leaves more money than high demand, in the summary and in one world.
    const ends = await t.page.locator('.fan figcaption').allInnerTexts(), last = s => Number(/ends at (-?[\d,.]+)/.exec(s.replace('\u2212', '-'))?.[1].replaceAll(',', ''));
    t.ok('high demand ends far lower', last(ends[0]) > 20000 && last(ends[1]) < 5000, ends.join(' / ').replace(/\s+/g, ' '));
    const plot = panel('Low').locator('.fanplot'), box = await plot.boundingBox();
    const spot = await plot.evaluate(p => { const d = p.querySelector('[data-world="3"]').getAttribute('d').slice(1).split('L')[60].split(',').map(Number); return [d[0] / 1000 * p.clientWidth, d[1] / 100 * p.clientHeight]; });
    await t.page.mouse.move(box.x + spot[0] - 1, box.y + spot[1]); await t.page.mouse.move(box.x + spot[0], box.y + spot[1]);
    const lit = () => t.page.locator('.fan figure').evaluateAll(all => all.map(f => { const d = f.querySelector('.lit').getAttribute('d'); return d && [...f.querySelectorAll('.paths path')].find(p => p.getAttribute('d') === d)?.dataset.world; }));
    const seen = await lit(); t.ok('one world lights in both scenarios', seen.length === 2 && seen[0] != null && seen[0] === seen[1], seen.join());
    t.ok('the tooltip reads dates and money', /Jan 1, 2035.*p95 [\d,.]+ USD.*median [\d,.]+ USD.*world \d+ [\d,.]+ USD/.test(await t.text('.tip')), await t.text('.tip')); await t.shot('endowment-world');
    await t.page.mouse.move(5, 5);
    await t.page.click('.fan summary'); await t.page.waitForSelector('.fan tbody tr', { timeout: 5000 }); t.ok('a table holds every step', await count('.fan tbody tr') === 144); await t.page.click('.fan summary');
    await t.panel('decisions'); t.ok('and the same file ranks the mixes', /Balanced CDT \/ MinimaxRegret/.test(await t.text('.verdict')), await t.text('.verdict')); await t.shot('endowment-decisions');
    await t.panel('leverage'); t.ok('the full run sweeps the constants', await count('.sweep[data-status=flips]') > 0, await t.text('.sweep[data-status=flips] .flip'));
    await t.panel('tests'); t.ok('tests pass', /7 pass/.test(await t.text('.tally')), await t.text('.tally'));
    await t.panel('outcomes');
    // A drag shows drafts, and drafts never sweep.
    await t.page.evaluate(() => { sent.length = 0; });
    await t.drag(t.page.getByRole('slider', { name: 'base_grants', exact: true }), 0.4, 0.7);
    await t.page.waitForFunction(() => document.querySelectorAll('.fan .was').length === 2, null, { timeout: 20000 });
    t.ok('dragging redraws the fan over the old median', /draft/.test(await t.text('#panels')) && await count('.fan .shift') > 0, await t.text('.fan .shift')); await t.shot('endowment-drag');
    const drafts = await t.page.evaluate(() => sent.filter(m => m.worlds === 250 && m.weighted));
    t.ok('drafts skip the sweeps', drafts.length > 0 && drafts.every(m => !m.sweeps), `${drafts.length} drafts`);
    await t.page.mouse.up(); await t.rerun();
    t.ok('the full run after it does not', await t.page.evaluate(() => sent.some(m => m.op === 'run' && m.worlds === 5000 && m.sweeps)) && !/draft/.test(await t.text('#panels')), await t.text('#status'));
    await t.page.click('.revert'); await t.page.waitForTimeout(900); t.ok('reverting removes the old median', await count('.fan .was') === 0);
    await stray(t);
  }),
  session('no information value', async t => {
    await t.open('power_contract_composed'); await t.edit(s => s.replace('MinimaxRegret', 'Maximin')); await t.rerun(); await t.panel('leverage');
    t.ok('an input with no value says why', /1 input not valued: information value needs EU, CVaR or MinimaxRegret/.test((await t.text('.untold')).replaceAll('`', '')), await t.text('.untold summary'));
    await stray(t);
  }),
  session('saas_runway', async t => {
    await t.open('saas_runway');
    const count = sel => t.page.locator(sel).count();
    t.ok('two plans in three scenarios, each a fan', await count('.fan figure') === 6, await t.text('.fan h4'));
    const fans = await t.page.locator('.fan figure').evaluateAll(all => all.map(f => [f.dataset.stratum, f.dataset.policy, f.querySelectorAll('.paths path').length].join(' ')));
    t.ok('one report gives every plan in every scenario', new Set(fans).size === 6 && ['Bootstrap', 'HireEarly'].every(p => fans.filter(f => f.includes(` ${p} 25`)).length === 3), fans.join(', '));
    t.ok('cash is in dollars over 24 months', /2030.*2031/.test(await t.text('.fan .times')) && /USD/.test(await t.text('.fan')));
    await t.page.locator('.fan').first().scrollIntoViewIfNeeded(); await t.shot('saas-fan');
    t.ok('a slider keeps the unit of its bounds', await t.page.locator('.knob .unit', { hasText: 'Seat' }).count() > 0, await t.text('.knob .unit'));
    await t.panel('decisions'); const verdict = await t.text('.verdict');
    t.ok('regret and the hunch pick different plans', /HireEarly CDT \/ MinimaxRegret/.test(verdict) && /Bootstrap CDT \/ EU/.test(verdict), verdict); await t.shot('saas-decisions');
    await t.panel('leverage'); t.ok('the hunch prices what to learn', /signups/.test(await t.text('#panel')));
    t.ok('regret prices it too', /(lift|signups) no_odds Value of perfect information [\d,.]+ USD/.test(await t.text('#panel')), await t.text('#panel').then(a => a.slice(0, 300))); await t.shot('saas-leverage');
    await t.panel('tests'); t.ok('tests pass', /5 pass/.test(await t.text('.tally')), await t.text('.tally'));
    await stray(t);
  }),
  session('portfolio_glidepath', async t => {
    await listen(t.page); await t.open('portfolio_glidepath');
    const figures = t.page.locator('.fan figure');
    t.ok('a fan for each fund', (await figures.evaluateAll(all => all.map(f => f.dataset.policy).join())) === 'Cautious,Balanced,Growth', await t.text('.fan h4'));
    await t.page.locator('.fan').first().scrollIntoViewIfNeeded(); await t.shot('glidepath-fan');
    // One world is the same months of returns in every fund.
    const plot = figures.first().locator('.fanplot'), box = await plot.boundingBox();
    const spot = await plot.evaluate(p => { const d = p.querySelector('[data-world="3"]').getAttribute('d').slice(1).split('L').at(-3).split(',').map(Number); return [d[0] / 1000 * p.clientWidth, d[1] / 100 * p.clientHeight]; });
    await t.page.mouse.move(box.x + spot[0] - 1, box.y + spot[1]); await t.page.mouse.move(box.x + spot[0], box.y + spot[1]);
    const lit = await figures.evaluateAll(all => all.map(f => { const d = f.querySelector('.lit').getAttribute('d'); return d && [...f.querySelectorAll('.paths path')].find(p => p.getAttribute('d') === d)?.dataset.world; }));
    t.ok('one world lights in all three', lit.length === 3 && lit[0] != null && new Set(lit).size === 1, lit.join()); await t.page.mouse.move(5, 5);
    await t.panel('leverage'); t.ok('the tail prices what to learn', /shortfall/.test(await t.text('#panel')), (await t.text('#panel')).slice(0, 200)); await t.shot('glidepath-leverage');
    await stray(t);
  }),
  session('port_buffer', async t => {
    await t.open('port_buffer');
    t.ok('declared units are highlighted as declarations', await t.page.locator('.editor .t-keyword', { hasText: /^unit$/ }).count() === 3);
    await t.panel('decisions'); const verdict = await t.text('.verdict');
    t.ok('the bulletin decides', /Clear: Wait.*Busy: Buffer.*Jammed: Air/.test(verdict), verdict); await t.shot('port-decisions');
    await t.panel('tests'); t.ok('tests pass', /6 pass/.test(await t.text('.tally')), await t.text('.tally'));
    await t.edit(s => s.replace('convert(on_hand, Ton)', 'on_hand + 1.Container')); await t.page.waitForTimeout(900);
    t.ok('mixing units is an error in the page', /E-UNIT/.test(await t.text('.problems')), await t.text('.problems')); await t.shot('port-unit-error');
    await stray(t);
  }),
  session('the other worked examples', async t => {
    for (const [model, checks] of [['portfolio_glidepath', 6], ['forecast_sizing', 8], ['used_van', 0], ['party_tent', 2]]) {
      await t.page.goto('about:blank'); await t.open(model);
      t.ok(`${model} runs`, /worlds in/.test(await t.text('#status')) && await t.page.locator('.problem.error').count() === 0, await t.text('#status'));
      if (checks) { await t.panel('tests'); t.ok(`${model} passes its tests`, new RegExp(`${checks} pass`).test(await t.text('.tally')), await t.text('.tally')); await t.panel('outcomes'); }
      await stray(t);
    }
  }),
  session('the small decision-theory models', async t => {
    for (const [model, checks] of [['02_smoking_lesion', 3], ['03_twin_prisoners_dilemma', 2], ['06_bayesian_update', 2], ['07_linear_conservation_and_coupling', 5]]) {
      await t.page.goto('about:blank'); await t.open(model); await t.panel('tests'); await t.page.waitForSelector('.tally');
      t.ok(`${model} runs and passes its tests`, new RegExp(`${checks} pass`).test(await t.text('.tally')) && /worlds in/.test(await t.text('#status')) && await t.page.locator('.node').count() > 2 && await t.page.locator('.problem.error').count() === 0, `${await t.text('.tally')}; ${await t.text('#status')}`);
      await t.panel('outcomes'); await stray(t);
    }
  }),
  session('fan chart', async t => {
    const rows = trajectories('r', 4), short = v => v.toLocaleString('en-US', { maximumFractionDigits: v >= 100 ? 1 : 2 });
    await t.page.addInitScript(() => localStorage.setItem('omen-top', '18'));
    await t.open('prediction_market_kelly', 'fixture/');
    const count = sel => t.page.locator(sel).count(), figure = (rain, policy) => t.page.locator(`figure[data-stratum="Rain=${rain}"][data-policy=${policy}]`);
    t.ok('a panel for each scenario and policy', await count('.fan figure') === 4 && await count('.fan .stratum') === 2, await t.text('.fan h4'));
    const shapes = await t.page.locator('.fan figure').evaluateAll(all => all.map(f => ['.outer', '.inner', '.mid'].map(c => (f.querySelector(c).getAttribute('d').match(/,/g) ?? []).length)));
    t.ok('bands and median cover every known step', JSON.stringify(shapes) === JSON.stringify([[72, 72, 36], [72, 72, 36], [58, 72, 36], [58, 72, 36]]), JSON.stringify(shapes));
    t.ok('24 sample worlds in each panel, and nothing to compare with yet', await count('.fan .paths path') === 96 && await count('.fan .was') === 0);
    t.ok('pending share has its own strip', await count('.fan .waiting') === 4);
    await t.page.locator('.fan').scrollIntoViewIfNeeded(); await t.shot('fan');
    // The crosshair reads exact values.
    const plot = figure('Dry', 'Hold').locator('.fanplot'), box = await plot.boundingBox(), i = 18, step = rows[0].steps[i], x = box.x + box.width * (Date.parse(step.at) - Date.parse(rows[0].steps[0].at)) / (Date.parse(rows[0].steps[35].at) - Date.parse(rows[0].steps[0].at));
    await t.page.mouse.move(x, box.y + 2); await t.page.mouse.move(x, box.y + 3);
    const tip = await t.text('.tip'), want = ['Jul 1, 2031', `p95 ${short(step.p95)}`, `p75 ${short(step.p75)}`, `median ${short(step.p50)}`, `p25 ${short(step.p25)}`, `p05 ${short(step.p05)}`, `mean ${short(step.mean)}`];
    t.ok('the tooltip gives the date and every quantile', want.every(w => tip.includes(w)), tip);
    t.ok('one crosshair across all panels', await count('.fan .cross:not([hidden])') === 4);
    // One world is the same world everywhere.
    const y = await plot.evaluate((p, i) => { const d = p.querySelector('[data-world="7"]').getAttribute('d').slice(1).split('L')[i].split(','); return Number(d[1]) / 100 * p.clientHeight; }, i);
    await t.page.mouse.move(x, box.y + y);
    const lit = () => t.page.locator('.fan figure').evaluateAll(all => all.map(f => { const d = f.querySelector('.lit').getAttribute('d'); return d && [...f.querySelectorAll('.paths path')].find(p => p.getAttribute('d') === d)?.dataset.world; }));
    const hovered = await lit(); t.ok('hovering a path lights that world in every panel', hovered.every(w => w === '7'), hovered.join());
    t.ok('and reads its value', (await t.text('.tip')).includes(`world 7 ${short(rows[0].paths[7].values[i])}`));
    await t.page.mouse.click(x, box.y + y); await t.page.mouse.move(5, 5);
    t.ok('a click keeps it lit', (await lit()).every(w => w === '7') && /World 7/.test(await t.text('.pin')) && await count('.tip') === 0); await t.shot('fan-world');
    // Dragging a slider draws the old median behind the new one.
    await t.drag(t.page.getByRole('slider', { name: 'inflow', exact: true }), 0.33, 0.6); await t.page.waitForTimeout(500);
    t.ok('dragging leaves the old median as a dotted line', await count('.fan .was') === 4 && /draft/.test(await t.text('#panels')) && await count('.fan .shift') === 4, await t.text('.fan .shift'));
    t.ok('the kept world survives the redraw', (await lit()).every(w => w === '7'));
    await t.page.mouse.up(); await t.rerun();
    const now = await figure('Dry', 'Hold').locator('.fanplot').boundingBox(); await t.page.mouse.move(x, now.y + 3);
    t.ok('the tooltip gives the median before', (await t.text('.tip')).includes(`median before ${short(step.p50)}`), await t.text('.tip')); await t.shot('fan-ghost');
    await t.page.click('.pin .link'); t.ok('clears the kept world', (await lit()).every(w => !w));
    await t.page.uncheck('.fan .toggle input'); t.ok('hides the sample worlds', !(await t.page.locator('.fan .paths').first().isVisible())); await t.page.check('.fan .toggle input');
    // The same reading without a pointer.
    await t.page.mouse.move(5, 5); await figure('Wet', 'Release').locator('.fanplot').focus();
    for (const k of ['End', 'ArrowLeft', 'ArrowUp']) await t.page.keyboard.press(k);
    const spoken = await figure('Wet', 'Release').locator('.fanplot').getAttribute('aria-valuetext');
    t.ok('arrow keys read it too', /^Nov 1, 2032, median .*, world 0 /.test(spoken) && /p95 n\/a/.test(await t.text('.tip')) && /pending 11\.0%/.test(await t.text('.tip')), spoken);
    await t.page.click('.fan summary'); await t.page.waitForSelector('.fan tbody tr', { timeout: 5000 }); t.ok('a table holds every step', await count('.fan tbody tr') === 144); await t.page.click('.fan summary');
    await t.page.click('.revert'); await t.rerun(); t.ok('reverting removes the old median', await count('.fan .was') === 0);
    await stray(t);
    await t.page.emulateMedia({ colorScheme: 'dark' }); await t.drag(t.page.getByRole('slider', { name: 'inflow', exact: true }), 0.33, 0.2); await t.page.mouse.up(); await t.rerun(); await t.shot('fan-dark');
    await t.page.setViewportSize({ width: 390, height: 844 }); await t.page.waitForTimeout(200); t.ok('fits a phone', await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)); await t.page.locator('.fan').evaluate(e => e.scrollIntoView()); await t.shot('fan-phone');
  }),
]);
// Chrome sometimes never answers the close. Leaving ends it either way.
await Promise.race([browser.close(), new Promise(ok => setTimeout(ok, 5000))]);
server.close();
console.log(failures ? `\n${failures} failed` : '\nAll checks passed');
process.exit(failures ? 1 : 0);
