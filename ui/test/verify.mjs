// End-to-end check of the static app in headless Chrome, using the real engine.
//   PLAYWRIGHT=/path/to/playwright-core node test/verify.mjs [screenshot-dir]
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { extname, join, normalize } from 'node:path';

const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT ?? 'playwright-core');
const root = new URL('..', import.meta.url).pathname, shots = process.argv[2];
const types = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };
const server = createServer(async (req, res) => {
  const path = normalize(decodeURIComponent(new URL(req.url, 'http://x').pathname));
  try { const body = await readFile(join(root, path === '/' ? 'index.html' : path)); res.writeHead(200, { 'content-type': types[extname(path)] ?? (path === '/' ? 'text/html' : 'text/plain') }).end(body); }
  catch { res.writeHead(404).end(); }
});
await new Promise(ok => server.listen(0, '127.0.0.1', ok));
const base = `http://127.0.0.1:${server.address().port}/`;
const browser = await chromium.launch({ channel: 'chrome' });
let failures = 0;

async function session(name, steps) {
  const page = await browser.newPage({ viewport: { width: 1512, height: 900 } }), noise = [], lines = [];
  page.on('console', m => { if (m.type() === 'error' || m.type() === 'warning') noise.push(m.text()); });
  page.on('pageerror', e => noise.push(e.stack));
  page.on('requestfailed', r => noise.push(`failed ${r.url()}`));
  page.on('response', r => { if (r.status() >= 400) noise.push(`${r.status()} ${r.url()}`); });
  const ok = (label, pass, seen = '') => { if (!pass) failures++; lines.push(`  ${pass ? 'ok  ' : 'FAIL'} ${label}${seen === '' ? '' : `  [${seen}]`}`); };
  const t = {
    page, ok,
    settled: () => page.waitForFunction(() => /worlds in|error|failed|Ready/.test(document.getElementById('status').textContent), null, { timeout: 50000 }),
    panel: id => page.click(`[data-panel=${id}]`),
    text: sel => page.locator(sel).allInnerTexts().then(a => a.join(' ').replace(/\s+/g, ' ')),
    shot: async n => { if (shots) await page.screenshot({ path: join(shots, `${n}.png`) }); },
    open: async model => { await page.goto(`${base}#${model}`); await t.settled(); },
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
    await graph(t, 22, 24);
    await t.panel('decisions'); t.ok('ranks stakes', /CDT \/ EU/.test(await t.text('.verdict')), await t.text('.verdict'));
    await t.panel('leverage'); t.ok('value of information', /Value of perfect information/.test(await t.text('.lever')), (await t.text('.lever')).slice(0, 110));
    await t.panel('tests'); t.ok('tests pass', /4 pass/.test(await t.text('.tally')), await t.text('.tally'));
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
    await t.page.click('text=lifted from checks'); t.ok('explains the lifted reports', (await t.text('#drawer')).includes('report causal')); await t.page.keyboard.press('Escape');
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
await browser.close();
server.close();
console.log(failures ? `\n${failures} failed` : '\nAll checks passed');
process.exit(failures ? 1 : 0);
