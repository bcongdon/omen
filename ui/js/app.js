import { start, Superseded } from './engine.js';
import { Editor } from './editor.js';
import { Dag, describe, family, glyph, kindLabel } from './dag.js';
import { $, h, fill, num, brief, clip, hideTip } from './dom.js';
import { markdown, code } from './guide.js';
import { charAt, knobs, lens, reports, setKnob, site } from './source.js';
import { where } from './scale.js';
import * as view from './report.js';
import { follow, send } from '../kit/serve.js';
import { Runner } from '../kit/runner.js';
import { mount } from '../kit/host.js';
import { loadAny, loadView } from '../kit/load.js';
import { decode } from '../kit/state.js';

const MODELS = [
  ['Composed models', [['power_contract_composed.omn', 'Power contract', ['offshore_commissioning.omn']], ['offshore_commissioning.omn', 'Offshore commissioning'], ['prediction_market_kelly.omn', 'Prediction market, Kelly stake'], ['endowment_trajectory.omn', 'Endowment over six years']]],
  ['Worked examples', [['party_tent.omn', 'A tent for Saturday'], ['used_van.omn', 'Used van'], ['saas_runway.omn', 'Software company runway'], ['port_buffer.omn', 'Port delays and buffer stock'], ['portfolio_glidepath.omn', 'Savings over ten years'], ['forecast_sizing.omn', 'Backing a forecaster']]],
  ['Decision theory', [['01_newcomb.omn', 'Newcomb'], ['02_smoking_lesion.omn', 'Smoking lesion'], ['03_twin_prisoners_dilemma.omn', 'Twin prisoner’s dilemma'], ['04_ellsberg_knightian.omn', 'Ellsberg, Knightian urn'], ['05_clairvoyance_and_real_options.omn', 'Clairvoyance and real options'], ['06_bayesian_update.omn', 'Bayesian update'], ['07_linear_conservation_and_coupling.omn', 'Conservation and coupling'], ['08_imp_and_transparent_newcomb.omn', 'Imp and transparent Newcomb']]],
];
/** Bundled models with a page of their own. The others get one made for them. */
const PAGES = new Set(['party_tent', 'used_van', 'saas_runway', 'portfolio_glidepath']);
const DRAFT = 250;
const LIMIT = 16 << 20;
const PANELS = [['outcomes', 'Outcomes'], ['decisions', 'Decisions'], ['leverage', 'Leverage'], ['sources', 'Sources'], ['tests', 'Tests']];

const pristine = {};
let loads = 0;
/** The data in use for each model: its badge, the text of the request's `data`, what it holds, whether tests use it, and whether it may hold hooks the model never reads. */
const snapshots = new Map();
const snapshot = () => snapshots.get(S.entry);
const issue = (code, message) => ({ code, severity: 'error', message, primary: null, related: [], fixes: [], guide: code });
const quiet = (rest = {}) => ({ check: [], run: [], test: [], format: [], data: [], ...rest });
const S = { entry: null, files: {}, tab: null, root: null, lens: null, valid: true, static: null, dynamic: null, report: null, draft: false, tests: null, problems: quiet(), panel: 'outcomes', baselines: new Map(), knobs: [], stale: false, version: 0 };
/** The page a reader sees first. It and the workbench hand each other the source, the settings and the data. */
let mode = 'brief', runner;
let engine, editor, dag;

// ---- Requests -------------------------------------------------------------

/** `data` is the snapshot sent along, if any. Only then may the engine be told to pass over extra hooks. */
const options = (worlds, data) => ({ ...data?.extra && { allowUnusedData: true }, asOf: $('asof').value, seed: $('seed').value.trim() || '0', worlds });
const worlds = () => Number(document.querySelector('[name=worlds]:checked').value);
/** The files to simulate: the author's, plus the lifted reports when there are none. */
const lifted = () => S.lens ? { ...S.files, [S.entry]: S.lens.text } : S.files;
const dirty = () => Object.keys(S.files).some(f => S.files[f] !== pristine[f]);
const settings = n => JSON.stringify([S.entry, options(n), snapshot()?.id]);
const errors = r => r.diagnostics.some(d => d.severity === 'error');

const busy = new Map();
let clock = null;
function status(text, tone = '') { const box = $('status'); box.textContent = box.title = text; box.className = tone; }
function pulse() {
  const job = [...busy.values()].at(-1);
  if (!job) { clearInterval(clock); clock = null; settle(); return; }
  const secs = (performance.now() - job.began) / 1000;
  status(`${job.text}${secs > 0.6 ? ` ${secs.toFixed(1)} s` : ''}`, 'busy');
  clock ??= setInterval(pulse, 100);
}
function settle() {
  const count = lists => lists.flat().filter(d => d.severity === 'error').length;
  const { test: failed, ...others } = S.problems, bad = count(Object.values(others)), missed = count([failed]);
  if (bad) return status(`${bad} error${bad > 1 ? 's' : ''}`, 'bad');
  if (missed) return status(`${missed} check${missed > 1 ? 's' : ''} failed`, 'bad');
  if (S.stale) return status('Edited since the last run', 'stale');
  if (S.report) return status(`${S.report.worlds.toLocaleString()} worlds in ${(S.ms / 1000).toFixed(S.ms < 1000 ? 2 : 1)} s`, 'good');
  status('Ready');
}
async function track(key, text, promise) {
  const job = { text, began: performance.now() };
  busy.set(key, job);
  pulse();
  try { return await promise; } catch (e) {
    if (!(e instanceof Superseded)) { S.problems.run = [issue('E-INTERNAL', e.message)]; drawProblems(); }
    return null;
  } finally { if (busy.get(key) === job) busy.delete(key); pulse(); }
}

/** Re-checks the source and redraws the static graph. Resolves to whether it is valid. */
async function check() {
  const version = ++S.version;
  S.lens = lens(S.files[S.entry]);
  const names = S.lens ? S.lens.reports.map(r => r.name) : reports(S.files[S.entry]).names;
  if (!names.includes(S.root)) S.root = reports(S.files[S.entry]).drawn ?? names[0] ?? null;
  S.knobs = Object.entries(S.files).flatMap(([f, t]) => knobs(f, t));
  drawRoots(names);
  const checked = await track('check', 'Checking', engine.check(S.entry, S.files));
  if (!checked || version !== S.version) return false;
  S.valid = !errors(checked);
  S.problems = quiet({ check: checked.diagnostics, data: S.problems.data });
  S.dynamic = null;
  if (S.valid && S.root) {
    const drawn = await track('outline', 'Drawing', engine.outline(S.entry, lifted(), S.root));
    if (!drawn || version !== S.version) return false;
    if (drawn.graph) { S.static = drawn.graph; drawGraph(); } else { S.valid = false; S.problems.run = fresh(drawn.diagnostics); }
  }
  drawAll();
  return S.valid;
}

const same = (a, b) => a.code === b.code && a.primary?.file === b.primary?.file && a.primary?.start === b.primary?.start && a.message === b.message;
const fresh = list => list.filter(d => !S.problems.check.some(c => same(c, d)));

/** Simulates the reports and weighs the chosen root's graph. */
async function run(n = worlds(), draft = false) {
  if (!S.root || !$('asof').value) return drawAll();
  const version = S.version, root = S.root, files = lifted(), config = options(n, snapshot()), id = settings(n), data = snapshot()?.text, lane = draft ? 'draft' : 'run';
  const label = `Simulating ${n.toLocaleString()} worlds`;
  const reply = await track(lane, label, draft ? engine.draft(S.entry, files, config, data) : engine.run(S.entry, files, config, data));
  if (!reply || version !== S.version || (draft && !S.stale && S.report && !S.draft)) return;
  if (!draft) S.problems.run = fresh(reply.diagnostics);
  if (reply.report) {
    S.report = reply.report; S.ms = reply.ms; S.draft = draft; S.stale = draft; S.reportId = id;
    if (!dirty()) S.baselines.set(id, view.baseline(reply.report));
  } else if (!draft) S.report = null;
  drawAll();
  const ready = reply.graph?.roots.some(r => r.endsWith(`.${root}`)) ? reply.graph : null;
  if (ready) S.dynamic = ready;
  else if (reply.report) {
    const drawn = await track('xray', 'Weighing the X-ray', draft ? engine.draft(S.entry, files, { ...config, root }, data, 'xray') : engine.xray(S.entry, files, { ...config, root }, data));
    if (!drawn || version !== S.version || root !== S.root) return;
    if (drawn.graph) S.dynamic = drawn.graph;
  }
  if (S.dynamic) drawGraph();
  drawAll();
}

async function test() {
  if (!$('asof').value) return;
  const data = snapshot()?.tests ? snapshot() : null;
  const version = S.version, reply = await track('test', 'Testing', engine.test(S.entry, S.files, options(worlds(), data), data?.text));
  if (!reply || version !== S.version) return;
  S.tests = reply;
  S.problems.test = fresh(reply.diagnostics);
  drawAll();
}

/** A quick look first, then the full count, then the checks. */
async function simulate() {
  S.stale = true;
  if (worlds() > DRAFT) void run(DRAFT, true);
  await Promise.all([run(), test()]);
}

// ---- Data file --------------------------------------------------------------

/** Reads snapshots and tables. Only the outer shape of JSON is checked here: what any of it means is the engine's to judge. */
async function attach(files) {
  const entry = S.entry, refuse = message => { if (entry !== S.entry) return; if (mode === 'brief') return runner.store.set({ notice: message }); S.problems.data = [issue('E-DATA', message)]; drawAll(); };
  const size = files.reduce((sum, f) => sum + f.size, 0), names = files.map(f => f.name);
  if (size > LIMIT) return refuse(`\`${names.join('`, `')}\` is ${(size / (1 << 20)).toFixed(1)} MiB. The engine takes at most 16 MiB, source included.`);
  const items = [], hooks = [];
  let tables = 0, alone;
  for (const file of files) {
    let text, list;
    try { text = new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer()); } catch { return refuse(`\`${file.name}\` is not UTF-8 text.`); }
    const format = /\.(csv|tsv)$/i.exec(file.name)?.[1].toLowerCase();
    if (format) { tables++; items.push(JSON.stringify({ hook: null, format, file: file.name, text })); continue; }
    try { list = JSON.parse(text); } catch (e) { return refuse(`\`${file.name}\` is not valid JSON: ${e.message}`); }
    if (!Array.isArray(list)) return refuse(`\`${file.name}\` does not hold an array of snapshot entries.`);
    hooks.push(...list.map(e => e?.hook).filter(k => typeof k === 'string'));
    alone = text;
    // The entries' own text, so numbers and repeated keys reach the engine as written.
    if (list.length) items.push(text.trim().slice(1, -1));
  }
  // One JSON file goes as it is, so the engine's line numbers are the file's.
  const text = files.length === 1 && !tables ? alone : `[${items.join(',')}]`;
  const count = (n, what) => `${n} ${what}${n === 1 ? '' : 's'}`, unique = [...new Set(hooks)];
  const label = `${tables ? count(files.length, 'file') : count(unique.length, 'hook')} · ${names.join(', ')}`;
  snapshots.set(entry, { id: ++loads, label, text, holds: [...names, ...unique.slice(0, 20)], tests: snapshots.get(entry)?.tests ?? false, extra: snapshots.get(entry)?.extra ?? false });
  if (entry === S.entry) await (mode === 'brief' ? runner.setData(snapshot()) : rebase());
}
function detach() { snapshots.delete(S.entry); return rebase(); }

/** The data changed, so every result on screen describes a model that is no longer loaded. */
async function rebase() {
  clearTimeout(timer);
  engine.stop();
  Object.assign(S, { report: null, dynamic: null, tests: null, draft: false });
  S.problems.data = [];
  drawData();
  if (await check()) await simulate();
}
function drawData() {
  const file = snapshot();
  $('data-pick').textContent = file ? 'Replace…' : 'Choose…';
  $('data-row').hidden = !file;
  if (!file) return;
  fill($('data-badge'), file.label);
  $('data-badge').title = file.holds.join('\n');
  $('data-tests').firstElementChild.checked = file.tests;
  $('data-extra').firstElementChild.checked = file.extra;
}

let timer = null;
function edited(text) {
  sliding = false;
  S.files[S.tab] = text;
  S.stale = true;
  S.tests = null;
  void hash();
  engine.stop();
  clearTimeout(timer);
  timer = setTimeout(async () => { if (await check()) timer = setTimeout(simulate, 500); }, 220);
}

// Dragging: one draft at a time, always ending on the newest value.
let dragging = false, queued = false, sliding = false;
async function preview() {
  if (dragging) { queued = true; return; }
  dragging = true;
  do { queued = false; if (await check()) await run(DRAFT, true); } while (queued);
  dragging = false;
}
function slide(k, value, done) {
  clearTimeout(timer);
  sliding = true;
  const live = S.knobs.find(o => o.file === k.file && o.nth === k.nth) ?? k;
  S.files[k.file] = setKnob(S.files[k.file], live, value);
  S.knobs = Object.entries(S.files).flatMap(([f, t]) => knobs(f, t));
  S.stale = true;
  engine.stop(!done);
  drawEditor();
  if (done) { void hash(); timer = setTimeout(async () => { if (await check()) simulate(); }, 60); }
  else void preview();
}

// ---- Drawing --------------------------------------------------------------

function drawAll() { drawEditor(); drawProblems(); drawKnobs(); drawPanel(); drawVeil(); if (!busy.size) settle(); }

function drawEditor(focus = null) {
  fill($('files'), ...Object.keys(S.files).map(f => h('button', { role: 'tab', 'aria-selected': String(f === S.tab), onclick: () => { S.tab = f; drawEditor(); } },
    f, S.files[f] !== pristine[f] && h('i.changed', { title: 'Edited' }), all().some(d => d.primary?.file === f && d.severity === 'error') && h('i.broken', { title: 'Has errors' }))),
    dirty() && h('button.link.revert', { onclick: revert }, 'Revert'));
  const text = S.files[S.tab];
  editor.show(text, all().filter(d => d.primary?.file === S.tab && charAt(text, d.primary.start) < text.length).map(d => ({ ...d.primary, severity: d.severity })), focus);
}
const all = () => Object.values(S.problems).flat().filter((d, i, list) => list.findIndex(o => same(o, d)) === i);

function revert() { S.files = { ...pristine }; drawEditor(); edited(S.files[S.tab]); }

/** Opens a file at a character span. */
function go(at) { S.tab = at.file; drawEditor(at); editor.reveal(at.start); }

function tick(text) { return text.split(/(`[^`]+`)/).map(p => p.startsWith('`') && p.length > 1 ? h('code', null, p.slice(1, -1)) : p); }

function apply(edits) {
  for (const e of [...edits].sort((a, b) => b.start - a.start)) {
    const t = S.files[e.file];
    S.files[e.file] = t.slice(0, charAt(t, e.start)) + e.text + t.slice(charAt(t, e.end));
  }
  drawEditor();
  edited(S.files[S.tab]);
}
function problem(d) {
  const at = d.primary, inside = at && S.files[at.file] != null && charAt(S.files[at.file], at.start) < S.files[at.file].length;
  const jump = p => go({ file: p.file, start: charAt(S.files[p.file], p.start), end: charAt(S.files[p.file], p.end) });
  return h(`article.problem.${d.severity}`, { 'data-code': d.code }, h('header', null, h('button.code', { title: `Explain ${d.code}`, onclick: () => openGuide(d.guide) }, d.code),
    inside ? h('button.link', { onclick: () => jump(at) }, `${at.file}:${at.line}:${at.column}`) : at && h('span.dim', null, 'in a lifted report')),
    h('p', null, tick(d.message)), d.code === 'E-DATA' && d.context?.path && h('p.dim', null, d.context.hook && `${d.context.hook}, `, 'at ', h('code', null, d.context.path)), at?.label && h('p.dim', null, tick(at.label)),
    d.related.filter(r => S.files[r.file] != null).map(r => h('p.dim', null, tick(r.label), ' at ', h('button.link', { onclick: () => jump(r) }, `${r.line}:${r.column}`))),
    d.fixes.length > 0 && h('ul', null, d.fixes.map(f => h('li', null, tick(f.title), f.edits.length > 0 && h('button.use', { onclick: () => apply(f.edits) }, f.safe ? 'Apply fix' : 'Use it')))));
}
function drawProblems() {
  const list = [...all()].sort((a, b) => (a.severity > b.severity) - (a.severity < b.severity));
  fill($('problems'), ...(list.length ? list.map(problem) : [h('p.clean', null, '✓ No errors or warnings')]));
}

const flipsFor = k => {
  const node = S.dynamic?.nodes.find(n => { if (n.kind !== 'source') return false; const at = site(S.files, n.site); return at?.file === k.file && at.start === k.call[0]; });
  return node ? { node, flips: S.dynamic.flips.filter(f => f.source === node.id) } : { node: null, flips: [] };
};
/** What the engine said about moving one source, for the report on show. */
/** What the sweeps say about a constant. A draft runs none, so it says nothing. */
const verdicts = id => S.draft ? [] : [...new Set((S.report?.leverage ?? []).filter(l => l.source === id && l.root.endsWith(`.${S.root}`)).map(l => l.sweep ? view.swept(l) : l.reason && `not valued: ${l.reason}`).filter(Boolean))];
function slider(k) {
  const base = knobs(k.file, pristine[k.file])[k.nth], comparable = base && base.note === k.note && base.unit === k.unit;
  const min = Math.min(k.min, k.value), max = Math.max(k.max, k.value), x = v => `${Math.max(0, Math.min(1, (v - min) / (max - min))) * 100}%`;
  const { node, flips } = k.whole ? flipsFor(k) : { node: null, flips: [] }, told = node && !flips.length ? verdicts(node.id).filter(v => !v.startsWith('not')) : [];
  const name = clip(k.name ?? k.note), note = clip(k.note), box = h('input.value', { type: 'number', step: 'any', value: String(Number(k.value.toPrecision(6))), 'aria-label': `${name} value`, oninput: e => { held = e.target; }, onblur: release, onchange: e => { release(); if (e.target.value !== '' && Number.isFinite(e.target.valueAsNumber)) slide(k, e.target.valueAsNumber, true); } });
  const bar = h('input', { type: 'range', min, max, step: k.step, value: k.value, 'aria-label': name, oninput: e => { box.value = e.target.value; slide(k, e.target.value, false); }, onchange: e => { release(); slide(k, e.target.value, true); }, onpointerdown: e => { held = e.target; }, onpointerup: release, onpointercancel: release });
  return h('div.knob', { 'data-knob': `${k.file}#${k.nth}` }, h('div.top', null, h('span.name', { title: note }, h(`i.swatch.f-${k.kind}`), name, k.part && h('span.dim', null, ` ${k.part}`)), box, h('span.unit', null, k.unit)),
    h('div.rail', null, flips.map(f => h('i.band', { style: `left:${x(f.lo)};width:max(3px, calc(${x(f.hi)} - ${x(f.lo)}))`, title: `Between ${num(f.lo)} and ${num(f.hi)} the choice moves between ${f.a} and ${f.b}` })), comparable && base.value !== k.value && h('i.was', { style: `left:${x(base.value)}`, title: `Was ${num(base.value)}` }), bar),
    k.name && k.note && h('div.dim.note', null, note), flips.length > 0 && h('div.dim.note', null, `Choice flips near ${flips.map(f => num((f.lo + f.hi) / 2) + (where(f) && ` (${where(f)})`)).join(' and ')}`), told.map(v => h('div.dim.note', null, `Choice: ${v}`)));
}
// The control that is pressed or half typed. Nothing replaces it, and what was due meanwhile is drawn after.
let held = null, owed = false;
const holding = pane => !!held && pane.contains(held) && (owed = true);
function release() {
  held = null;
  // A change event may still follow, and brings a run that draws everything.
  if (owed) setTimeout(() => { if (held || !owed) return; owed = false; if (!S.stale) { drawKnobs(); drawGraph(); } });
}
function drawKnobs() {
  if (holding($('whatif')) || $('whatif').contains(document.activeElement) && document.activeElement.type === 'range' && S.stale) return;
  const focus = $('whatif').contains(document.activeElement) && document.activeElement.closest('[data-knob]')?.dataset.knob, range = document.activeElement?.type;
  const byFile = Map.groupBy(S.knobs, k => k.file), many = byFile.size > 1;
  fill($('whatif'), h('h2', null, 'What if'), ...(S.knobs.length ? [...byFile].sort(([a], [b]) => (b === S.entry) - (a === S.entry)).flatMap(([f, list]) => [many && h('h3', null, f), ...list.map(slider)].filter(Boolean)) : [h('p.empty', null, 'This model has no numeric guesses or preferences to move.')]));
  if (focus) $('whatif').querySelector(`[data-knob="${CSS.escape(focus)}"] input[type=${range}]`)?.focus();
}

function drawRoots(names) {
  fill($('roots'), ...names.map(n => h('button', { 'aria-pressed': String(n === S.root), title: S.lens?.reports.find(r => r.name === n)?.expr, onclick: () => pick(n) }, n)));
  fill($('xnote'), ...(S.lens ? [h('button.link', { onclick: showLens }, 'lifted from checks')] : []));
}
async function pick(name) {
  S.root = name;
  void hash();
  drawRoots(S.lens ? S.lens.reports.map(r => r.name) : reports(S.files[S.entry]).names);
  const version = S.version, drawn = await track('outline', 'Drawing', engine.outline(S.entry, lifted(), name));
  if (!drawn?.graph || version !== S.version || name !== S.root) return;
  S.static = drawn.graph; S.dynamic = null;
  drawGraph();
  const weighed = await track('xray', 'Weighing the X-ray', engine.xray(S.entry, lifted(), { ...options(worlds(), snapshot()), root: name }, snapshot()?.text));
  if (!weighed?.graph || version !== S.version || name !== S.root) return;
  S.dynamic = weighed.graph;
  drawGraph(); drawKnobs();
}

function drawGraph() { const g = S.dynamic ?? S.static; if (g) dag.show(g, lifted()); }
function drawVeil() {
  const veil = $('veil');
  veil.hidden = S.valid && !!S.root;
  if (!S.root) { dag.clear(); veil.textContent = 'Nothing to draw. Add a report, or a check that ranks a policy.'; }
  else if (!S.valid) veil.textContent = S.static ? 'This source has errors. Showing the last valid X-ray.' : 'This source has errors, so there is no X-ray yet.';
}

const nodeName = id => { const n = (S.dynamic ?? S.static)?.nodes.find(k => k.id === id); return n ? clip(describe(n, lifted()).title) : brief(id); };
function openNode(id) { if (dag.select(id)) dag.center(id); }

function drawPanel() {
  fill($('panels'), ...PANELS.map(([id, label]) => {
    const checks = S.tests?.report?.checks ?? [], failed = checks.filter(c => c.status === 'fail').length, unsure = checks.filter(c => c.status === 'inconclusive').length;
    const badge = id === 'tests' && checks.length ? h(`span.pill.${failed ? 'fail' : unsure ? 'inconclusive' : 'pass'}`, null, failed ? `✕ ${failed}` : unsure ? `~ ${unsure}` : `✓ ${checks.length}`) : null;
    return h('button', { role: 'tab', 'aria-selected': String(S.panel === id), 'data-panel': id, onclick: () => { S.panel = id; drawPanel(); $('panel').scrollTop = 0; } }, label, badge);
  }), S.draft && S.report && h('span.pill.warn.draft', null, `draft, ${S.report.worlds} worlds`));
  hideTip();
  const context = { name: nodeName, open: openNode, guide: openGuide, problem, baseline: dirty() ? S.baselines.get(S.reportId) : null };
  const body = S.panel === 'tests' ? view.tests(S.tests ?? (busy.has('test') ? { diagnostics: [], report: null, ms: 0 } : null), context)
    : S.report ? view[S.panel](S.report, context) : [h('p.empty', null, busy.size ? 'Simulating…' : S.root ? 'Press Run to simulate this model.' : 'This file has no report to run. Its checks are under Tests.')];
  fill($('panel'), ...body.flat(3).filter(Boolean));
  $('panel').classList.toggle('stale', S.stale && !S.draft && S.panel !== 'tests');
}

// ---- Inspector and guide ----------------------------------------------------

/** The engine prints an epoch as one phrase. Split it into when it happens and when it is known. */
function epoch(text) {
  if (text === 'static') return ['fixed', 'known from the start'];
  const [, phys, pub] = /^(.*?)(?:; (?:public )?(.*))?$/.exec(text);
  return [phys.replace(/^occurs /, ''), pub === 'hidden' ? 'never on its own' : pub ?? phys];
}

/** Shows long text cut short, with a button for the rest. */
function long(text, max, wrap) {
  const short = clip(text, max);
  if (short === text) return wrap(text);
  const box = h('div.long'), draw = open => fill(box, wrap(open ? text : short), h('button.link.more', { 'aria-expanded': String(open), onclick: () => draw(!open) }, open ? 'Show less' : `Show all ${text.length.toLocaleString()} characters`));
  draw(false);
  return box;
}

function inspect(n, trail) {
  const box = $('inspector');
  box.hidden = !n;
  if (!n) return;
  // While a slider moves, a slider in here stays under the pointer until the full run. Without one, each draft
  // brings new values, and the bare graph in between would only make the text jump.
  if (!S.stale) sliding = false;
  if (box.dataset.node === n.id && holding(box)) return;
  if (sliding && box.dataset.node === n.id && (!S.dynamic || box.querySelector('.inline'))) return;
  const scrolled = box.dataset.node === n.id ? box.scrollTop : 0, focus = box.querySelector('.inline')?.contains(document.activeElement) && document.activeElement.type;
  box.dataset.node = n.id;
  const files = lifted(), d = describe(n, files), at = site(files, n.site), mine = at && site(S.files, n.site), [phys, pub] = epoch(n.epoch), sum = n.summary;
  const ledger = new Map((S.report?.sources ?? []).map(r => [r.id, r])), graph = S.dynamic ?? S.static;
  const knob = mine && n.kind === 'source' && S.knobs.find(k => k.file === mine.file && k.call[0] === mine.start);
  const line = (k, v) => v != null && h('div.pair', null, h('span', null, k), h('span', null, v));
  fill(box, h('header', null, h(`span.chip.f-${family(n)}`, null, h('i'), `${glyph(n)} ${kindLabel(n)}`), h('button.quiet', { 'aria-label': 'Close', onclick: () => dag.select(null) }, '✕')),
    long(d.title, 200, t => h('h3', null, t)), d.note && d.note !== d.title && long(d.note, 200, t => h('p.dim', null, t)),
    at && long(at.text, 260, t => t.length > 5000 ? h('pre.code', null, t) : code(t)), mine && h('button.link', { onclick: () => go(mine) }, `${mine.file}, line ${files[mine.file].slice(0, mine.start).split('\n').length}`),
    line('Unit', ['source', 'policy'].includes(n.kind) ? null : n.unit.replace(/\w+\.(?=\w)/g, '')), line('Happens (phys)', phys), line('Public (pub)', pub), line('Policy', n.policyId && brief(n.policyId)), line('Effects', n.effects.length ? n.effects.map(e => e.replace(/\w+\.(?=\w)/g, '')).join(', ') : null),
    sum ? h('div.sum', null, h('h4', null, `Across ${sum.count.toLocaleString()} draws`), sum.mean == null && sum.variance == null ? h('p.dim', null, 'Not a number, so it has no mean or variance.') : [line('Mean', num(sum.mean)), line('Variance', num(sum.variance))], sum.pending != null && line('Pending', `${(sum.pending * 100).toFixed(1)}%`)) : h('p.dim', null, graph.worlds ? 'No pooled summary: it would mix scenarios, or it is not a number.' : 'Run the model for a dynamic summary.'),
    h('h4', null, 'Reach'), h('p', null, h('span.up', null, `← ${trail.up.size} upstream`), h('span.down', null, `${trail.down.size} downstream →`)),
    n.kind !== 'source' && n.provenance.length > 0 && [h('h4', null, `Rests on ${n.provenance.length} source${n.provenance.length > 1 ? 's' : ''}`), h('ul.plain', null, n.provenance.map(p => { const g = graph.nodes.find(k => k.id === p), kind = g?.unit ?? ledger.get(p)?.kind; return h('li', null, kind && view.chip(kind), h('button.link', { onclick: () => openNode(p) }, nodeName(p))); }))],
    graph.flips.filter(f => f.source === n.id || f.node === n.id).map(f => h('p.flip', null, f.node === n.id && `${nodeName(f.source)}: `, `at ${num(f.lo)}–${num(f.hi)}${where(f) && `, when ${where(f)},`} the choice moves between `, h('b', null, f.a), ' and ', h('b', null, f.b), '.')),
    verdicts(n.id).map(v => h('p.dim', null, `Choice: ${v}`)), knob && h('div.inline', null, slider(knob)));
  box.scrollTop = scrolled;
  if (focus) box.querySelector(`.inline input[type=${focus}]`)?.focus();
}

async function openGuide(topic) {
  const drawer = $('drawer'), reply = await track('guide', 'Opening the guide', engine.guide(topic));
  if (!reply) return;
  drawer.hidden = false;
  fill(drawer, h('header', null, h('button.link', { onclick: () => openGuide() }, 'All topics'), ['syntax', 'std', 'effects', 'keys', 'time', 'policies', 'testing', 'host'].map(t => h('button.link', { onclick: () => openGuide(t), 'aria-current': t === topic ? 'page' : null }, t)), h('button.quiet', { 'aria-label': 'Close guide', onclick: closeGuide }, '✕')),
    h('div.body', null, reply.text ? markdown(reply.text, openGuide) : reply.diagnostics.map(problem)));
  drawer.querySelector('[aria-label="Close guide"]').focus();
}
function closeGuide() { $('drawer').hidden = true; }
function showLens() {
  $('drawer').hidden = false;
  fill($('drawer'), h('header', null, h('b', null, 'Reports lifted from checks'), h('button.quiet', { 'aria-label': 'Close guide', onclick: closeGuide }, '✕')),
    h('div.body', null, h('p', null, 'This file states checks but no reports, so on its own it has nothing to run or draw. The explorer copies each ranking out of the checks into a report, and sends the engine your file with these lines added at the end. Your source is unchanged, and Test runs it without them.'), code(S.lens.added)));
}

// ---- Setup ------------------------------------------------------------------

const listed = entry => MODELS.flatMap(g => g[1]).find(m => m[0] === entry);
/** A bundled model by its short name, or a view or model by its path on this site. */
async function find(name) {
  const known = listed(`${name}.omn`), at = f => `examples/${f}`;
  if (!known) return loadAny(name);
  if (PAGES.has(name)) return loadView(at(`${name}.view.js`));
  return { View: null, config: { title: known[1] }, ...await loadAny(at(known[0])) };
}
async function load(name, state = {}) {
  clearTimeout(timer);
  engine.stop();
  runner?.halt();
  let found;
  try { found = await find(name); } catch (e) {
    // The page says what is wrong with a view. Its model may still open in the workbench.
    runner.store.clear(); runner.store.set({ name, broken: e }); enter('brief');
    return;
  }
  const { entry, files, config, View } = found;
  for (const f of Object.keys(pristine)) delete pristine[f];
  Object.assign(pristine, files);
  Object.assign(S, { name, entry, files: { ...files }, tab: entry, root: null, static: null, dynamic: null, report: null, tests: null, draft: false, stale: false, problems: quiet(), baselines: new Map(), lens: null });
  $('model').value = listed(`${name}.omn`) ? `${name}.omn` : '';
  dag.clear();
  $('inspector').hidden = true;
  runner.store.asleep = state.mode === 'xray';
  await runner.open({ name, config, View, entry, files, state, data: snapshot() ?? null, run: state.mode !== 'xray' });
  adopt(runner.store);
  $('asof').value = runner.store.settings.asOf; $('seed').value = runner.store.settings.seed; count(runner.store.settings.worlds);
  if (state.root) S.root = state.root;
  drawData();
  enter(state.mode === 'xray' ? 'xray' : 'brief', { fresh: true });
}
/** Ticks the nearest world count on offer. */
function count(n) { const all = [...document.querySelectorAll('[name=worlds]')]; all.reduce((a, b) => Math.abs(b.value - n) < Math.abs(a.value - n) ? b : a).checked = true; }

/** Takes what the page holds. Says whether the workbench has to run again. */
function adopt(store) {
  const same = S.reportId && Object.keys(store.files).every(f => store.files[f] === S.files[f]);
  S.files = { ...store.files };
  if (store.data !== (snapshot() ?? null)) { if (store.data) snapshots.set(S.entry, { holds: [], tests: false, ...store.data }); else snapshots.delete(S.entry); }
  return same;
}
/** Shows the page or the workbench. Both keep every edit; whichever opens picks up where the other was. */
async function enter(next, { root, node, fresh } = {}) {
  const { store } = runner, was = mode;
  mode = document.body.dataset.mode = next;
  $('brief').hidden = next !== 'brief';
  for (const el of document.querySelectorAll('[data-to]')) el.setAttribute('aria-pressed', String(el.dataset.to === next));
  store.asleep = next === 'xray';
  if (next === 'xray') {
    if (store.broken) { void hash(); return; }
    const idle = !store.busy && !store.stale;
    runner.halt();
    $('asof').value = store.settings.asOf; $('seed').value = store.settings.seed; count(store.settings.worlds);
    const same = adopt(store), settled = same && !S.stale && S.reportId === settings(worlds());
    if (root) S.root = root.replace(/^report:/, '').split('.').pop();
    drawData();
    if (await check() && !settled) {
      if (idle && store.full && worlds() === store.settings.worlds) {
        // The page already ran this. Only the weights of the graph are missing.
        S.report = store.full; S.ms = store.ms; S.draft = S.stale = false; S.reportId = settings(worlds()); S.tests = store.tests;
        if (store.base) S.baselines.set(S.reportId, view.baseline(store.base));
        drawAll(); void pick(S.root); if (!S.tests) void test();
      } else { if (store.base) S.baselines.set(settings(worlds()), view.baseline(store.base)); void simulate(); }
    } else if (settled) void pick(S.root);
    if (node || root) { const id = node ?? S.static?.roots[0]; if (id) openNode(id); }
  } else if (was === 'xray' && !fresh) {
    engine.stop(); clearTimeout(timer);
    const now = { asOf: $('asof').value, worlds: worlds(), seed: $('seed').value.trim() || '0' }, data = snapshot() ?? null;
    const same = Object.keys(S.files).every(f => S.files[f] === store.files[f]) && JSON.stringify(now) === JSON.stringify(store.settings) && data?.id === store.data?.id && data?.extra === store.data?.extra;
    if (data?.id !== store.data?.id) runner.bases.clear();
    store.set({ files: { ...S.files }, settings: now, data });
    if (!same || !store.swept) void runner.settle(); else store.set({ stale: false });
  }
  void hash();
}
/** Keeps the address bar in step, so a reload or a copied link opens this state. */
let writing = null;
function hash() { clearTimeout(writing); writing = setTimeout(async () => { const next = await linked(); if (next !== location.hash) history.replaceState(null, '', next); }, 300); }
async function linked() {
  if (mode === 'xray' && !runner.store.broken) runner.store.set({ files: { ...S.files }, settings: { asOf: $('asof').value, worlds: worlds(), seed: $('seed').value.trim() || '0' }, data: snapshot() ?? null });
  return runner.link({ mode: mode === 'xray' ? 'xray' : null, root: mode === 'xray' ? S.root : null });
}

function splitter(id, apply, key) {
  const bar = $(id), saved = localStorage.getItem(key);
  if (saved) apply(Number(saved));
  bar.addEventListener('pointerdown', e => { bar.setPointerCapture(e.pointerId); bar.onpointermove = m => { const v = apply(null, m); localStorage.setItem(key, v); }; });
  bar.addEventListener('pointerup', () => { bar.onpointermove = null; });
}

async function main() {
  $('model').append(...MODELS.map(([label, list]) => h('optgroup', { label }, list.map(([f, name]) => h('option', { value: f }, name)))));
  $('legend').append(...[['fact', '■', 'Fact'], ['calibrated', '◆', 'Calibrated'], ['guess', '?', 'Guess'], ['preference', '♥', 'Preference'], ['decision', '▶', 'Decision'], ['chance', '⚄', 'Chance'], ['scenario', '⑂', 'Scenario'], ['measure', '◉', 'Measure']].map(([f, g, t]) => h(`span.f-${f}`, null, h('i.key', null, g), t)),
    h('span.gap'), ...['value', 'control', 'noise', 'evidence', 'information', 'intervention', 'linkage'].map(k => { const box = h('span.wirekey'); box.innerHTML = `<svg viewBox="0 0 26 8" class="edge e-${k}"><path class="wire" d="M1,4H25"/></svg>`; box.append(k); return box; }), h('span.dim', null, 'Thicker edges explain more of their target’s variance'));
  editor = new Editor($('editor'), edited);
  dag = new Dag($('canvas'), { onSelect: inspect });
  splitter('split-v', (v, e) => { v ??= Math.min(innerWidth * 0.6, Math.max(280, e.clientX)); document.body.style.setProperty('--left', `${v}px`); return v; }, 'omen-left');
  splitter('split-h', (v, e) => { if (v == null) { const r = document.querySelector('.right').getBoundingClientRect(); v = Math.min(85, Math.max(15, (e.clientY - r.top) / r.height * 100)); } document.body.style.setProperty('--top', `${v}%`); return v; }, 'omen-top');

  try { engine = await start('omen_wasm.wasm'); } catch (e) { return status(e.message, 'bad'); }
  const guarded = (name, state) => load(name, state).catch(e => status(e.message, 'bad'));
  runner = new Runner(engine, {
    models: MODELS.map(([group, list]) => [group, list.map(([f, name]) => [f.replace('.omn', ''), name])]),
    open: name => guarded(name), changed: () => void hash(), hash: () => linked(), pickData: () => $('data-file').click(),
    trace: (root, node) => void enter('xray', { root, node }),
    ...document.querySelector('meta[name=omen-serve]') && { send },
  });
  mount($('brief'), runner.store);
  for (const el of document.querySelectorAll('[data-to]')) el.addEventListener('click', () => { if (mode !== el.dataset.to) void enter(el.dataset.to); });
  $('model').addEventListener('change', e => guarded(e.target.value.replace('.omn', ''), { mode: 'xray' }));
  $('run').addEventListener('click', async () => { clearTimeout(timer); if (await check()) { S.stale = true; void test(); if (worlds() > DRAFT) void run(DRAFT, true); await run(); } });
  $('test').addEventListener('click', async () => { S.panel = 'tests'; clearTimeout(timer); await check(); void test().then(() => { if (S.stale && S.valid) void run(); }); drawPanel(); });
  $('format').addEventListener('click', async () => {
    const file = S.tab, reply = await track('fmt', 'Formatting', engine.fmt(file, { [file]: S.files[file] }));
    if (!reply) return;
    if (reply.text != null && !errors(reply)) { if (reply.text !== S.files[file]) { S.files[file] = reply.text; drawEditor(); edited(reply.text); } else status('Already in canonical form', 'good'); }
    else { S.problems.format = fresh(reply.diagnostics); drawAll(); }
  });
  for (const id of ['asof', 'seed']) $(id).addEventListener('change', e => { void hash(); if (e.target.reportValidity() && S.valid) simulate(); });
  $('worlds').addEventListener('change', () => { void hash(); if (S.valid) simulate(); });
  $('data-pick').addEventListener('click', () => $('data-file').click());
  $('data-file').addEventListener('change', e => { const files = [...e.target.files]; e.target.value = ''; if (files.length) void attach(files); });
  $('data-clear').addEventListener('click', () => { $('data-pick').focus(); void detach(); });
  $('data-tests').addEventListener('change', e => { snapshot().tests = e.target.checked; S.tests = null; S.problems.test = []; drawAll(); if (S.valid) void test(); });
  $('data-extra').addEventListener('change', e => { snapshot().extra = e.target.checked; void rebase(); });
  $('guide').addEventListener('click', () => $('drawer').hidden ? openGuide() : closeGuide());
  $('zoom-in').addEventListener('click', () => dag.zoom(1.3)); $('zoom-out').addEventListener('click', () => dag.zoom(1 / 1.3)); $('zoom-fit').addEventListener('click', () => { dag.touched = true; dag.fit(); });
  $('theme').addEventListener('click', () => { const dark = getComputedStyle(document.documentElement).colorScheme.includes('dark'), t = dark ? 'light' : 'dark'; document.documentElement.dataset.theme = t; localStorage.setItem('omen-theme', t); });
  addEventListener('keydown', e => { if (mode === 'xray' && (e.metaKey || e.ctrlKey) && e.key === 'Enter') { e.preventDefault(); $('run').click(); } else if (e.key === 'Escape' && mode === 'xray') { if (!$('drawer').hidden) closeGuide(); else dag.select(null); } });
  addEventListener('hashchange', () => { const { name, ...state } = decode(location.hash); if (name) guarded(name, state); });
  const { name, ...state } = decode(location.hash);
  await guarded(name || 'party_tent', state);
}
main();
follow();
