// End-to-end check of model pages in headless Chrome, using the real engine.
//   PLAYWRIGHT=/path/to/playwright-core [ONLY=pattern] [LIVE=1] node test/pages.mjs [screenshot-dir]
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, copyFile, readFile, rm, writeFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { extname, join, normalize } from 'node:path';

const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT ?? 'playwright-core');
const root = new URL('..', import.meta.url).pathname, shots = process.argv[2], only = new RegExp(process.env.ONLY ?? '');
const types = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm', '.svg': 'image/svg+xml' };
/** Pages written for this test, served beside the bundled ones. */
const PAGES = {
  '/examples/typos.view.js': `import { html, Page, Density, Slider, Val, Verdict } from 'omen-ui';
    export const config = { model: 'used_van.omn' };
    export default ({ model }) => html\`<\${Page} controls=\${html\`<\${Slider} knob="repiar" />\`}><h1>Typos</h1><\${Density} root="vann" /><p>Worth <\${Val} root="van" policy="Purchase" /> and \${String(model.prob('vam', '>', 0))}.</p><\${Verdict} root="van" /><//>\`;`,
  '/examples/broken.view.js': `import { html } from 'omen-ui';
    export const config = { model: 'used_van.omn' };
    export default () => html\`<h1>\${undefined.length}</h1>\`;`,
  '/examples/thrower.view.js': 'export default 3;',
};
const server = createServer(async (req, res) => {
  const path = normalize(decodeURIComponent(new URL(req.url, 'http://x').pathname)).replace(/\/$/, '/index.html');
  try { res.writeHead(200, { 'content-type': types[extname(path)] ?? 'text/plain' }).end(PAGES[path] ?? await readFile(join(root, path))); } catch { res.writeHead(404).end(); }
});
await new Promise(ok => server.listen(0, '127.0.0.1', ok));
const base = `http://127.0.0.1:${server.address().port}/`;
const browser = await chromium.launch({ channel: 'chrome' });
let failures = 0, checks = 0;

async function session(name, steps, { width = 1280, height = 900, scheme = 'light', expect } = {}) {
  if (!only.test(name)) return;
  const context = await browser.newContext({ viewport: { width, height }, colorScheme: scheme, permissions: ['clipboard-read', 'clipboard-write'] }), page = await context.newPage(), noise = [], lines = [];
  page.on('console', m => { if (['error', 'warning'].includes(m.type())) noise.push(m.text()); });
  page.on('pageerror', e => noise.push(e.stack));
  page.on('response', r => { if (r.status() >= 400) noise.push(`${r.status()} ${r.url()}`); });
  const ok = (label, pass, seen = '') => { checks++; if (!pass) failures++; lines.push(`  ${pass ? 'ok  ' : 'FAIL'} ${label}${seen === '' ? '' : `  [${String(seen).slice(0, 400)}]`}`); if (process.env.LIVE) console.error(lines.at(-1)); };
  const t = {
    page, ok,
    text: sel => page.locator(sel).allInnerTexts().then(a => a.join(' ').replace(/\s+/g, ' ')),
    count: sel => page.locator(sel).count(),
    /** The first whole answer, before the sweeps that look for flip points. */
    ready: () => page.waitForFunction(() => document.querySelector('.brief .o-pill')?.matches('[data-status=ready], [data-status=settled]'), null, { timeout: 120000 }),
    settled: () => page.waitForSelector('.brief .o-pill[data-status=settled]', { timeout: 180000 }),
    draft: () => page.waitForSelector('.brief .o-pill[data-status=draft]', { timeout: 30000 }),
    open: async (hash, where = 'index.html') => { await page.goto('about:blank'); await page.goto(`${base}${where}${hash}`); await t.ready(); },
    shot: async (n, options = {}) => { if (shots) await page.screenshot({ path: join(shots, `${n}.png`), ...options }); },
    /** Presses at one share of an element's width and pulls to another. The button stays down. */
    drag: async (sel, from, to) => {
      const el = page.locator(sel).first(); await el.scrollIntoViewIfNeeded();
      const box = await el.boundingBox(), y = box.y + box.height / 2;
      await page.mouse.move(box.x + box.width * from, y); await page.mouse.down();
      for (let i = 1; i <= 6; i++) { await page.mouse.move(box.x + box.width * (from + (to - from) * i / 6), y); await page.waitForTimeout(40); }
    },
    hash: async () => { await page.waitForTimeout(450); return page.evaluate(() => location.hash); },
    clean: async (label = 'no stray values or wrong names on the page') => {
      const words = await t.text('.brief'), wrong = await page.locator('[data-binding-error]').allInnerTexts(), wide = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
      ok(label, !/\b(undefined|NaN|\[object|null)\b/.test(words) && !wrong.length, wrong.join(' | ') || /.{30}\b(undefined|NaN|\[object|null)\b.{20}/.exec(words)?.[0]);
      ok('nothing runs off the side', wide <= 0, wide);
    },
  };
  try { await steps(t); } catch (e) { ok('ran to the end', false, e.message.split('\n').slice(0, 3).join(' ')); }
  const loud = noise.filter(n => !expect?.test(n));
  ok('no console errors, page errors, failed requests or traps', !loud.length, loud.join(' | '));
  await context.close();
  console.log([name, ...lines].join('\n'));
}
const share = text => Number(/(\d+)%/.exec(text)?.[1]);

const sessions = [
  ['savings page', async t => {
    await t.open('#portfolio_glidepath'); const { page } = t;
    t.ok('every chart is there', await t.count('.o-density .o-row[data-policy]') === 3 && await t.count('.o-cdf .o-canvas .edge') === 3 && await t.count('.o-fan .o-frame') === 3 && await t.count('[data-tradeoff] circle') === 3);
    t.ok('two questions, two answers', /Growth/.test(await t.text('[data-root=average] .o-call')) && /Cautious/.test(await t.text('[data-root=bad_decades] .o-call')) && await t.count('.o-split') === 1);
    t.ok('years read as years', /2030/.test(await t.text('.o-fan .o-axis')) && !/2,03/.test(await t.text('.o-fan')), await t.text('.o-fan .o-axis'));
    await t.clean();

    // One target, held by the page, drives three things.
    const odds = async () => (await page.locator('.o-odds b').allInnerTexts()).map(share), before = await odds(), callout = await t.text('[data-callout]'), ref = await t.text('.o-ref'), below = await t.text('.o-row[data-policy=Growth] .o-stat');
    await t.drag('.o-cdf .o-plot', 0.36, 0.7); await page.mouse.up(); await page.waitForTimeout(80);
    const after = await odds(), entry = await page.inputValue('.o-ask input');
    t.ok('dragging the line lowers every chance', after.every((v, i) => v < before[i]), `${before} to ${after}`);
    t.ok('the density, its shading and the callout follow', await t.text('.o-ref') !== ref && (await t.text('.o-ref')).includes(entry) && await t.text('[data-callout]') !== callout && await t.text('.o-row[data-policy=Growth] .o-stat') !== below, `${await t.text('.o-ref')}; ${await t.text('[data-callout]')}`);
    t.ok('no run was needed', await page.locator('.o-pill').getAttribute('data-status') !== 'draft');
    await page.fill('.o-ask input', '$450k'); await page.keyboard.press('Enter');
    t.ok('typing works too', /Target \$450k/.test(await t.text('.o-ref')), await t.text('.o-ref'));
    t.ok('and the link remembers', /p\.held\.average=450000/.test(await t.hash()), await t.hash());

    await t.settled();
    t.ok('flip points arrive on the sliders', await t.count('.o-rail .o-flip') > 0 && await t.count('.o-levers .o-lever') >= 3, await t.count('.o-rail .o-flip'));
    t.ok('nothing has been changed yet', !/k\./.test(await t.hash()) && await t.count('.o-shift') === 0);

    // An assumption: a draft while it moves, a full run after.
    const median = '.o-val[data-val=p50] >> nth=0', was = await t.text(median);
    await t.drag('[data-knob=tax_rate] input[type=range]', 0.5, 0.8); await t.draft(); await page.waitForTimeout(500);
    t.ok('numbers move during the drag', await t.text(median) !== was && await page.locator('.o-pill').getAttribute('data-status') === 'draft', `${was} to ${await t.text(median)}`);
    await page.mouse.up(); await t.ready(); await page.waitForTimeout(300);
    t.ok('and say how far they moved', /−\$/.test(await t.text('.o-val .o-shift')), await t.text('.o-val .o-shift'));
    t.ok('the old shapes stay behind as ghosts', await t.count('.o-density .was') === 3 && await t.count('.o-fan path.was') === 3 && await t.count('.o-cdf path.was') === 3 && await t.count('[data-tradeoff] path') === 3);
    t.ok('the slider shows where it was', await t.count('[data-knob=tax_rate] .o-base') === 1 && /was 25%/.test(await t.text('[data-knob=tax_rate]')));
    t.ok('the sentence has the same number', (await t.text('.lead .o-knob.edited')) === await page.inputValue('[data-knob=tax_rate] .o-entry'), await t.text('.lead .o-knob.edited'));
    await t.shot('savings-edited', { fullPage: true });

    // The card behind a number, a note, and what goes back to the agent.
    await page.locator('.o-val[data-val=p50]').first().click();
    t.ok('a number says what it rests on', await t.count('.o-card .o-basis .o-swatch') >= 3 && /guess/.test(await t.text('.o-card')), await t.text('.o-card'));
    await t.shot('savings-card');
    await page.click('text=Ask agent about this'); await page.fill('.o-card textarea', 'Is 25% right for a state with income tax?'); await page.click('text=Add note');
    t.ok('a note joins the page', /state with income tax/.test(await t.text('.o-notes')) && await t.count('.o-card') === 0);
    await page.click('text=Copy diff'); await page.waitForSelector('button:has-text("Copied")');
    const diff = await page.evaluate(() => navigator.clipboard.readText()), rate = Number(/`tax_rate`: 0\.25 → ([\d.]+)/.exec(diff)?.[1]);
    t.ok('the diff names the knob with both values', rate > 0.25 && /tax rate when the retirement money comes out/.test(diff), diff.replace(/\n/g, ' / '));
    t.ok('the diff has shifts, the target and the note', /`average` \(Growth\) median: \$\d+k → \$\d+k \(−\$/.test(diff) && /Target on `average`: .*450000/.test(diff) && /state with income tax/.test(diff));

    // Into the workbench and back.
    await page.locator('.o-val[data-val=p50]').first().click(); await page.click('text=Trace in X-Ray');
    await page.waitForFunction(() => /worlds in|checks? failed/.test(document.getElementById('status').textContent), null, { timeout: 120000 });
    t.ok('X-Ray opens with the edit in the source', new RegExp(`guess\\(${rate}, "tax rate`).test(await page.inputValue('.editor textarea')) && await page.locator('.brief').isHidden());
    await page.waitForSelector('#inspector:not([hidden])');
    t.ok('at the node that was asked for', await t.count('.node.chosen') === 1 && /average/.test(await t.text('#inspector')), (await t.text('#inspector')).slice(0, 120));
    await t.shot('savings-xray'); t.ok('the link says so', /mode=xray/.test(await t.hash()) && /k\.tax_rate=/.test(await t.hash()), await t.hash());
    await page.click('[data-to=brief]'); await t.ready();
    t.ok('Brief still has the edit, the note and the target', await t.count('[data-knob=tax_rate].edited') === 1 && await t.count('.o-notes li') === 1 && /450k/.test(await t.text('.o-ref')));
    t.ok('and still says what moved', await t.count('.o-val .o-shift') > 0);
    await page.click('.o-bar >> text=Reset'); await page.waitForTimeout(150); await t.ready();
    t.ok('Reset takes it all back', await t.count('.brief .edited') === 0 && await t.text(median) === was && await t.count('.brief .was') === 0, await t.text(median));
  }],
  ['links', async t => {
    const { page } = t;
    await t.open('#saas_runway?k.multiple=26&k.signups=50,130&p.held.profit=~2031-03-01&worlds=1000');
    t.ok('a link sets one number and a range', await page.inputValue('[data-knob=multiple] .o-entry') === '26' && (await page.locator('[data-knob=signups] .o-entry').evaluateAll(all => all.map(e => e.value).join())) === '50,130');
    t.ok('and the threshold and the worlds', await page.inputValue('.o-ask input') === '2031-03-01' && /1,000 worlds/.test(await t.text('.o-pill')), await t.text('.o-pill'));
    const hash = await t.hash(); t.ok('the address stays the same', /k\.multiple=26/.test(hash) && /k\.signups=50,130/.test(hash) && /worlds=1000/.test(hash), hash);
    // An edit no slider can make.
    await page.click('.o-mode >> text=X-Ray'); await page.waitForSelector('.editor textarea'); await page.waitForTimeout(500);
    await page.fill('.editor textarea', (await page.inputValue('.editor textarea')).replace('let last = date("2031-12-01")', 'let last = date("2031-10-01")')); await page.waitForTimeout(900);
    const packed = await t.hash(); t.ok('a deeper edit travels as source', /src=/.test(packed), packed.length);
    await t.open(packed.replace('mode=xray', 'mode=brief')); t.ok('and comes back', (await t.text('.brief')).includes('not by Oct 2031'), (await t.text('.o-odds')).slice(0, 120));
    await t.open('#used_van?k.nonsense=3&k.repair=4000'); t.ok('a link to something gone says so', /nonsense/.test(await t.text('.o-notice')) && await page.inputValue('[data-knob=repair] .o-entry') === '$4,000', await t.text('.o-notice'));
    await page.goto(`${base}index.html#https://example.com/evil.view.js`); await page.reload(); await page.waitForSelector('.o-problem');
    t.ok('a link cannot load a page from elsewhere', /another site/.test(await t.text('.o-problem')), (await t.text('.o-problem')).slice(0, 160));
  }],
  ['company page', async t => {
    await t.open('#saas_runway'); const { page } = t, read = async root => (await page.locator(`article[data-root=${root}] .o-scores b`).allInnerTexts()).join(' ');
    t.ok('three kinds of demand, never pooled', await t.count('.o-density .o-facet') === 3 && await t.count('.o-cdf .o-facet') === 3 && await t.count('.o-fan > .o-facet') === 3);
    t.ok('ruin is a spike with its share', /\d+%/.test(await t.text('.o-density .o-stem')), await t.text('.o-density .o-stem'));
    t.ok('the regret table agrees with the engine', await page.evaluate(() => { const own = [...document.querySelectorAll('[data-regret] tbody tr')].map(r => r.lastElementChild.innerText), said = [...document.querySelectorAll('article[data-root=no_odds] .o-scores b')].map(b => b.innerText); return own.length === 2 && own.join() === said.join(); }), `${await t.text('[data-regret] td:last-child')} against ${await read('no_odds')}`);
    await t.clean();
    const [regret, hunch] = [await read('no_odds'), await read('hunch')];
    await t.drag('[data-knob=odds] .o-divider >> nth=1', 0.5, -2); await page.mouse.up(); await page.waitForTimeout(150); await t.ready();
    const link = await t.hash(), odds = /k\.odds=([\d.,]+)/.exec(link)?.[1].split(',').map(Number) ?? [];
    t.ok('the odds still sum to one', odds.length === 3 && Math.abs(odds.reduce((a, b) => a + b) - 1) < 1e-9 && odds[0] === 0.35 && odds[2] > 0.2, odds.join());
    t.ok('the hunch moves and regret does not', await read('hunch') !== hunch && await read('no_odds') === regret, `${hunch} to ${await read('hunch')}`);
    await t.shot('company-odds');
    await page.click('.o-pick >> text=Soft demand');
    t.ok('picking one kind of demand shows only it', await t.count('.o-density .o-facet') === 1 && await t.count('.o-cdf .o-facet') === 1 && await t.count('.o-fan > .o-facet') === 1);
    await page.focus('[data-knob=odds] .o-divider'); await page.keyboard.press('ArrowRight'); t.ok('arrow keys move a divider', /k\.odds=0\.36,/.test(await t.hash()), await t.hash());
    // Both ends of a range.
    const top = await page.locator('[data-knob=churn] input[type=range]').nth(1).evaluate(i => (i.value - i.min) / (i.max - i.min)); await t.drag('[data-knob=churn] input[type=range] >> nth=1', top, top + 0.2); await page.mouse.up(); await t.ready();
    const [lo, hi] = await page.locator('[data-knob=churn] .o-entry').evaluateAll(all => all.map(e => parseFloat(e.value)));
    t.ok('the upper end moves alone', lo === 2 && hi > 4, `${lo} to ${hi}`);
  }],
  ['party page', async t => {
    const { page } = t, grid = () => page.locator('[data-saturdays]').evaluate(e => [e.dataset.saturdays, e.dataset.total].join(' ')), dots = () => page.locator('[data-break] circle').evaluateAll(all => all.map(c => ({ ...c.dataset })));
    await t.open(''); await t.settled();
    t.ok('no name in the address opens the party', /garden party/.test(await t.text('h1')) && await page.inputValue('.o-model') === 'party_tent' && /^#party_tent/.test(await t.hash()), await t.hash());
    t.ok('a hundred Saturdays, and what they cost', await t.count('[data-saturdays] > svg > g') === 100 && await grid() === '56,6,24,14 12400', await grid());
    t.ok('the plan and its reason', /Rent if Thursday says rain/.test(await t.text('.o-call')) && /likelier than 25%/.test(await t.text('main')) && /becomes 63%, and if Thursday says dry, 10%/.test(await t.text('main')));
    // The lines are worked out on the page and the dots by the engine. Four standard errors apart at most.
    const near = list => list.length > 0 && list.every(d => Math.abs(d.mean - d.exact) <= 24);
    t.ok('the arithmetic agrees with the engine', (await dots()).length === 3 && near(await dots()), JSON.stringify(await dots()));
    t.ok('the ways to be cheapest, in order', /^Never to 0\.075,Listen to 0\.57,Always to 1$/.test(await page.locator('[data-break]').getAttribute('data-break')), await page.locator('[data-break]').getAttribute('data-break'));
    t.ok('no policy goes by its raw name', !/(true|false): /.test(await t.text('.brief')), /.{20}(true|false): .{20}/.exec(await t.text('.brief'))?.[0]);
    await t.clean();
    await page.click('.o-segments >> text=never rent'); t.ok('another plan redraws the hundred', await grid() === '56,6,24,14 24000' && /30 Rain, no tent/.test(await t.text('[data-saturdays]')), await t.text('[data-saturdays]'));
    await page.click('.o-segments >> text=rent if Thursday says rain');
    // The rail stays where it can be used, however far down the reader is.
    await page.evaluate(() => scrollTo(0, document.documentElement.scrollHeight)); await page.waitForTimeout(150);
    const rail = await page.locator('[data-knob=rain]').boundingBox(); t.ok('the sliders stay in view at the bottom of the page', await page.evaluate(() => scrollY) > 900 && rail.y > 40 && rail.y < 300, `${JSON.stringify(rail)} at ${await page.evaluate(() => scrollY)}`);
    await t.shot('party-scrolled');
    // Dragging the chart moves the assumption, and everything that rests on it.
    await t.drag('[data-break] svg', 0.35, 0.8); await t.draft();
    t.ok('the chart, the prose and the rail move together', await t.text('.lead .o-knob >> nth=1') === await page.inputValue('[data-knob=rain] .o-entry') && parseFloat(await t.text('.lead .o-knob >> nth=1')) > 60, await t.text('.lead .o-knob >> nth=1'));
    await page.mouse.up(); await t.settled();
    t.ok('likely rain means renting whatever Thursday says', /Rent whatever it says/.test(await t.text('.o-call')) && /Both fall on the same side/.test(await t.text('main')) && near(await dots()), `${await t.text('.o-call')}; ${JSON.stringify(await dots())}`);
    t.ok('and the hundred follow the best plan', / 20000$/.test(await grid()) && await page.getAttribute('.o-segments [role=radio] >> nth=1', 'aria-checked') === 'true', await grid());
    await t.clean('no stray values after the drag'); await t.shot('party-edited', { fullPage: true });
    await page.click('.o-bar >> text=Reset'); await page.waitForTimeout(150); await t.settled(); t.ok('Reset takes it back', await grid() === '56,6,24,14 12400', await grid());
    // The odd corners: a tent dearer than the ruin, and a forecast that is wrong more often than right.
    await t.open('#party_tent?k.spoiled=150&k.bulletin.1=0.1&k.bulletin.2=0.9'); await t.settled(); t.ok('a tent that can never pay says so', /never pays for itself/.test(await t.text('main')) && /Never rent/.test(await t.text('.o-call')), await t.text('.o-call')); await t.clean('nor in the corners');
    await t.open('#party_tent?k.bulletin.1=0.1&k.bulletin.2=0.9'); await t.settled(); t.ok('a forecast that is always wrong is worth reversing', /Rent if Thursday says dry/.test(await t.text('.o-call')) && await t.count('.o-segments button') === 4, await t.text('.o-call')); await t.clean('nor when reversed');
    // Provenance.
    await t.open('#party_tent'); await page.locator('.o-val').first().click(); await page.click('text=Trace in X-Ray'); await page.waitForSelector('#inspector:not([hidden])'); t.ok('a number opens at its node in X-Ray', await t.count('.node.chosen') === 1 && /mode=xray/.test(await t.hash()), await t.hash());
  }],
  ['the rail', async t => {
    const { page } = t, top = () => page.locator('.o-rail-box').evaluate(e => Math.round(e.getBoundingClientRect().top)), down = async () => { await page.evaluate(() => scrollTo(0, document.documentElement.scrollHeight)); await page.waitForTimeout(150); };
    for (const [hash, where, knob] of [['#portfolio_glidepath', 'index.html', 'tax_rate'], ['#saas_runway', 'index.html', 'multiple'], ['?view=examples/used_van.view.js', 'page.html', 'repair']]) {
      await page.setViewportSize({ width: 1280, height: 900 }); await t.open(hash, where); await down();
      const far = await page.evaluate(() => scrollY), entry = `[data-knob=${knob}] .o-entry`, was = await page.inputValue(entry);
      t.ok(`${hash} keeps its rail under the bar`, far > 700 && await top() === 46, `top ${await top()} at ${far}`);
      // By hand, because a locator would scroll the page to reach the slider.
      const box = await page.locator(`[data-knob=${knob}] input[type=range]`).boundingBox(), y = box.y + box.height / 2;
      await page.mouse.move(box.x + box.width * 0.4, y); await page.mouse.down(); await page.mouse.move(box.x + box.width * 0.7, y, { steps: 4 }); await page.mouse.up(); await t.ready();
      t.ok('and a slider there still works', box.y > 46 && box.y < 900 && await page.inputValue(entry) !== was && await page.evaluate(() => scrollY) > 700, `${was} to ${await page.inputValue(entry)}`);
      // A rail taller than the window scrolls by itself, to its last slider.
      await page.setViewportSize({ width: 1280, height: 420 }); await down();
      const last = await page.locator('.o-rail-box aside').evaluate(e => { e.scrollTop = e.scrollHeight; const r = [...e.querySelectorAll('.o-slider')].at(-1).getBoundingClientRect(); return { own: e.scrollHeight > e.clientHeight, top: r.top, bottom: r.bottom, foot: e.getBoundingClientRect().bottom }; });
      t.ok('a tall rail scrolls to its end', last.own && last.top > 46 && last.bottom <= 420 && last.foot <= 420, JSON.stringify(last));
      // Headless Chrome hides scrollbars, so this measures the strip kept for one.
      const strip = await page.locator('.o-rail-box aside').evaluate(e => { const box = e.getBoundingClientRect(), end = box.left + e.clientLeft + e.clientWidth; return { gutter: getComputedStyle(e).scrollbarGutter, rule: e.parentElement.getBoundingClientRect().right - box.right, sliders: end - Math.max(...[...e.querySelectorAll('.o-slider')].map(s => s.getBoundingClientRect().right)) }; });
      t.ok('its scrollbar touches neither the rule nor a slider', strip.gutter === 'stable' && strip.rule >= 4 && strip.sliders >= 8, JSON.stringify(strip));
    }
  }],
  ['every slider says what it is', async t => {
    const { page } = t, rail = () => page.locator('.o-slider').evaluateAll(all => all.map(e => { const about = e.querySelector('.about'); return { name: e.querySelector('label').textContent, says: about?.textContent ?? '', lines: about ? Math.round(about.getBoundingClientRect().height / parseFloat(getComputedStyle(about).lineHeight)) : 0, sums: e.classList.contains('o-simplex') }; }));
    for (const [model, count] of [['party_tent', 4], ['used_van', 5], ['saas_runway', 6], ['portfolio_glidepath', 8]]) {
      await t.open(`#${model}?worlds=1000`); const rows = await rail(), poor = rows.filter(r => r.says.length < 12 || r.lines !== 1);
      t.ok(`${model} describes all ${count}, in a line each`, rows.length === count && !poor.length, JSON.stringify(poor));
    }
    // Three funds to choose between, not three slices of one.
    const bonds = () => t.text('[data-knob=Growth] .about'); t.ok('a fund says what the rest of it holds', /other 10% is in bonds/.test(await bonds()) && /don’t add up to 100%/.test(await t.text('.o-rail-box .note')), await bonds());
    await page.fill('[data-knob=Growth] .o-entry', '80%'); await page.keyboard.press('Enter'); await t.ready(); t.ok('and keeps up', /other 20% is in bonds/.test(await bonds()), await bonds());
    // Without a page, the source's own note does it, once.
    await t.open('#port_buffer?worlds=1000'); const rows = await rail(), same = s => s.toLowerCase().replace(/\W+/g, ' ').trim();
    t.ok('the note stands in, and never repeats the name', /while the line is idle/.test(rows.find(r => r.name === 'Idle cost')?.says) && rows.every(r => same(r.says) !== same(r.name)), JSON.stringify(rows.find(r => r.name === 'Idle cost')));
    t.ok('odds that share a whole are one control', rows.filter(r => r.sums).length === 3, rows.filter(r => r.sums).map(r => r.name).join('; '));
  }],
  ['van page', async t => {
    await t.open('#used_van'); const { page } = t; await t.settled();
    t.ok('a hundred vans', await t.count('[data-hundred] svg g') === 100 && await page.locator('[data-hundred]').getAttribute('data-hundred') === '63,3,27,7', await page.locator('[data-hundred]').getAttribute('data-hundred'));
    t.ok('payouts are spikes, not hills', await t.count('.o-density .o-stem') === 6 && !(await page.locator('.o-density .edge').evaluateAll(all => all.some(p => p.getAttribute('d')))), await t.text('.o-stem'));
    await t.clean();
    // The number in the sentence: drag, keys and typing.
    const knob = page.locator('.lead .o-knob').first(), box = await knob.boundingBox();
    await page.mouse.move(box.x + 10, box.y + 8); await page.mouse.down(); for (let i = 1; i <= 5; i++) await page.mouse.move(box.x + 10 - i * 9, box.y + 8); await page.mouse.up(); await t.settled();
    const lower = await knob.innerText(); t.ok('dragging a number in the prose', Number(lower.replace(/\D/g, '')) < 8000, lower);
    await knob.click(); await page.keyboard.type('6200'); await page.keyboard.press('Enter'); await page.waitForTimeout(150); await t.settled();
    t.ok('typing one below the flip changes the plan', /Walk away now/.test(await t.text('.o-call')) && /Was Buy only if it passes/.test(await t.text('.o-verdict mark')), await t.text('.o-call'));
    t.ok('the prose and the rail agree', await knob.innerText() === '$6,200' && await page.inputValue('[data-knob=sound_value] .o-entry') === '$6,200');
    await page.click('.o-lever-name >> nth=1'); await page.waitForTimeout(100); t.ok('a lever leads to its slider', await t.count('.o-slider.pulse') === 1);
    await page.click('.appendix > summary'); await page.waitForSelector('.o-xray .node'); t.ok('the appendix has the ledger and the graph', await t.count('.o-entry-row') >= 6 && await t.count('.o-xray .node') > 5, `${await t.count('.o-entry-row')} sources, ${await t.count('.o-xray .node')} nodes`); await t.clean(); await t.shot('van-appendix', { fullPage: true });
    await page.locator('.o-xray .node').nth(2).dispatchEvent('click'); await page.waitForSelector('#inspector:not([hidden])'); t.ok('a node opens in X-Ray', await t.count('.node.chosen') === 1);
  }],
  ['pages nobody wrote', async t => {
    for (const [model, title] of [['port_buffer', /Port buffer/], ['forecast_sizing', /./]]) {
      await t.open(`#${model}`); await t.settled();
      t.ok(`${model} gets a page`, title.test(await t.text('h1')) && await t.count('.o-verdict article') > 0 && await t.count('.o-chart') > 0 && await t.count('.o-slider') > 0, `${await t.text('.brief main h1')}; ${await t.count('.o-chart')} charts, ${await t.count('.o-slider')} sliders`);
      await t.clean(`${model} has no stray values`); await t.shot(`auto-${model}`, { fullPage: true });
    }
    await t.page.selectOption('.o-model', 'used_van'); await t.page.waitForSelector('[data-hundred]'); t.ok('the menu switches pages', /mechanic/.test(await t.text('h1')) && /^#used_van/.test(await t.hash()));
  }],
  ['every other model has a page', async t => {
    for (const model of ['01_newcomb', '02_smoking_lesion', '03_twin_prisoners_dilemma', '04_ellsberg_knightian', '05_clairvoyance_and_real_options', '06_bayesian_update', '07_linear_conservation_and_coupling', '08_imp_and_transparent_newcomb', 'endowment_trajectory', 'offshore_commissioning', 'power_contract_composed', 'prediction_market_kelly']) {
      await t.open(`#${model}?worlds=1000`); t.ok(model, await t.count('.o-verdict, .o-chart, .o-figures') > 0, `${await t.count('.o-chart')} charts`); await t.clean(`${model} reads cleanly`); await t.shot(`auto-${model}`, { fullPage: true });
    }
  }],
  ['data files', async t => {
    await t.open('#offshore_commissioning'); const { page } = t, before = await t.text('.o-odds b');
    const entry = { hook: 'offshore_commissioning.Outages', schema: 'List<Bool>', standing: 'Fact', source_uri: 'urn:fixture:harbor-log', synced_at: '2029-12-31T00:00:00Z', max_age_days: 7, n: null, value: Array(8).fill(true) };
    const load = text => page.setInputFiles('#data-file', { name: 'outages.json', mimeType: 'application/json', buffer: Buffer.from(text) });
    await load(JSON.stringify([entry])); await page.waitForTimeout(200); await t.ready();
    t.ok('a page runs on the reader\'s data', await t.text('.o-odds b') !== before, `${before} to ${await t.text('.o-odds b')}`);
    await page.click('.o-pill'); t.ok('and names the file', /outages\.json/.test(await t.text('.o-settings')), await t.text('.o-settings')); await t.shot('settings'); await page.keyboard.press('Escape');
    t.ok('a link leaves the data out and says so', /data=left-out/.test(await t.hash()) && !/harbor/.test(await t.hash()), await t.hash());
    await page.click('.o-mode >> text=X-Ray'); await page.waitForTimeout(500); t.ok('X-Ray has the same file', /outages\.json/.test(await t.text('#data-badge'))); await page.click('[data-to=brief]'); await t.ready();
    await load('{'); await page.waitForSelector('.o-notice'); t.ok('a bad file is refused in words', /not valid JSON/.test(await t.text('.o-notice')), await t.text('.o-notice'));
    await page.click('.o-pill'); await page.click('.o-settings >> text=Clear'); await page.keyboard.press('Escape'); await page.waitForTimeout(200); await t.ready(); t.ok('clearing goes back to the model as written', await t.text('.o-odds b') === before);
  }],
  ['mistakes', async t => {
    const { page } = t; await page.goto(`${base}page.html?view=examples/typos.view.js`); await t.ready();
    const said = await page.locator('[data-binding-error]').allInnerTexts(), all = said.join(' ');
    t.ok('a wrong report lists the right ones', /No report is called vann/.test(all) && /reports van/.test(all), all);
    t.ok('a wrong knob lists the right ones', /repiar/.test(all) && /repair/.test(all)); t.ok('a wrong policy lists the right ones', /no policy .?Purchase/.test(all)); t.ok('so does a wrong name in plain code', /vam\b/.test(all));
    t.ok('the rest of the page stands', await t.count('.o-verdict article') === 1); await t.shot('typos');
    await page.goto(`${base}page.html?view=examples/broken.view.js`); await page.waitForSelector('.o-problem.big'); t.ok('a page that throws says where', /TypeError/.test(await t.text('.o-problem')) && /broken\.view\.js/.test(await t.text('.o-problem')) && await t.count('.o-bar') === 1, await t.text('.o-problem')); await t.shot('broken');
    await page.goto(`${base}page.html?view=examples/thrower.view.js`); await page.waitForSelector('.o-problem.big'); t.ok('a page without a view says how to make one', /default export/.test(await t.text('.o-problem')));
    // A number the model refuses keeps the last good answer.
    await t.open('?view=examples/used_van.view.js', 'page.html'); await page.fill('[data-knob=faulty] .o-entry', '99%'); await page.keyboard.press('Enter'); await page.waitForTimeout(150); await t.settled(); t.ok('the page alone runs too', await t.count('[data-knob=faulty].edited') === 1 && /^\?k\.faulty=0\.99/.test((await t.hash()).slice(1)), await t.hash());
    await page.click('.o-mode >> text=X-Ray'); await page.waitForURL(/index\.html/); await page.waitForFunction(() => /worlds in|checks? failed/.test(document.getElementById('status')?.textContent), null, { timeout: 60000 });
    t.ok('and hands its state to the workbench', /guess\(0\.99, "age and mileage"\)/.test(await page.inputValue('.editor textarea')));
  }, { expect: /undefined|reading 'length'/ }],
  ['serve.mjs', async t => {
    const folder = await mkdtemp(join(tmpdir(), 'omen-pages-')), { page } = t;
    for (const f of ['used_van.omn', 'used_van.view.js']) await copyFile(join(root, 'examples', f), join(folder, f));
    await writeFile(join(folder, '.secret.json'), '{}'); await writeFile(join(folder, 'key.pem'), 'x');
    const child = spawn(process.execPath, [join(root, 'serve.mjs'), join(folder, 'used_van.view.js'), '--wait'], { stdio: ['ignore', 'pipe', 'inherit'] });
    let out = ''; child.stdout.on('data', d => { out += d; }); const gone = new Promise(ok => child.on('exit', ok));
    try {
      for (let i = 0; i < 100 && !out.includes('stops it'); i++) await new Promise(ok => setTimeout(ok, 50));
      const url = /http:\S+/.exec(out)[0], origin = new URL(url).origin, status = (path, init) => fetch(`${origin}${path}`, init).then(r => { r.body?.cancel(); return r.status; });
      const post = (headers, body = '{"text":"hi"}') => status('/api/feedback', { method: 'POST', headers, body });
      t.ok('hides what it should', (await Promise.all(['/w/.secret.json', '/w/key.pem', '/w/..%2f..%2fetc%2fpasswd', '/%2e%2e/Cargo.toml', '/w/none.omn'].map(p => status(p)))).every(s => s === 404));
      t.ok('takes feedback only from its own page', await post({ 'content-type': 'application/json' }) === 403 && await post({ origin: 'http://evil.test', 'content-type': 'application/json' }) === 403 && await post({ origin, 'content-type': 'text/plain' }) === 403 && await post({ origin, 'content-type': 'application/json' }, '{}') === 400);
      t.ok('refuses a flood', await post({ origin, 'content-type': 'application/json' }, `{"text":"${'x'.repeat(1.1e6)}"}`).catch(() => 413) === 413);
      await page.goto(url); await t.settled();
      await page.fill('[data-knob=repair] .o-entry', '4000'); await page.keyboard.press('Enter'); await page.waitForTimeout(500); await t.settled();
      // Saving the page reloads it and keeps the reader's state.
      const view = join(folder, 'used_van.view.js'), text = await readFile(view, 'utf8'); await writeFile(view, text.replace('A hundred vans like this one</h2>', 'One hundred vans</h2>'));
      await page.waitForSelector('h2:has-text("One hundred vans")', { timeout: 15000 }); await t.ready();
      t.ok('a save reloads the page with its state', await page.inputValue('[data-knob=repair] .o-entry') === '$4,000');
      await page.click('text=Send to agent'); await page.waitForSelector('button:has-text("Sent")').catch(() => {});
      const code = await Promise.race([gone, new Promise(ok => setTimeout(() => ok('still running'), 5000))]), md = await readFile(join(folder, 'used_van.feedback.md'), 'utf8'), json = JSON.parse(await readFile(join(folder, 'used_van.feedback.json'), 'utf8'));
      t.ok('feedback lands beside the page', /`repair`: 5000 → 4000/.test(md) && json.knobs[0].to === 4000 && out.includes(md.trim()), md.replace(/\n/g, ' / ')); t.ok('and --wait ends the server', code === 0, code);
    } finally { child.kill(); await rm(folder, { recursive: true, force: true }); }
  }, { expect: /ERR_CONNECTION_REFUSED|ERR_INCOMPLETE_CHUNKED|ERR_CONNECTION_RESET/ }],
];
for (const [name, hash] of [['party', 'party_tent'], ['savings', 'portfolio_glidepath'], ['company', 'saas_runway'], ['van', 'used_van'], ['auto', 'port_buffer']]) sessions.push([`looks: ${name}`, async t => {
  await t.open(`#${hash}`); await t.settled();
  for (const scheme of ['light', 'dark']) for (const width of [1280, 720]) {
    await t.page.emulateMedia({ colorScheme: scheme }); await t.page.setViewportSize({ width, height: 900 }); await t.page.waitForTimeout(250);
    t.ok(`${scheme} at ${width} fits`, await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)); await t.shot(`${name}-${scheme}-${width}`, { fullPage: true });
  }
  await t.page.setViewportSize({ width: 390, height: 844 }); await t.page.waitForTimeout(250); t.ok('and on a phone', await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)); await t.shot(`${name}-phone`, { fullPage: true });
}]);
// Each session's engine wants a core of its own, so a few run at a time.
const queue = [...sessions];
await Promise.all(Array.from({ length: 5 }, async () => { for (let next; (next = queue.shift());) await session(...next); }));
await Promise.race([browser.close(), new Promise(ok => setTimeout(ok, 5000))]);
server.close();
console.log(failures ? `\n${failures} of ${checks} checks failed` : `\nAll ${checks} checks passed`);
process.exit(failures ? 1 : 0);
