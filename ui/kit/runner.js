// Runs a model for a page, in three steps: 250 worlds at once, every world after that, and then the sweeps
// that find flip points, which rerun the model many times. A drag stays on the first step until it ends.
import { Superseded } from '../js/engine.js';
import { lens, reports } from '../js/source.js';
import { assumptions as assume, resolve, write } from './knobs.js';
import { decode, encode, pack, unpack } from './state.js';
import { Store } from './store.js';

const DRAFT = 250;
const failed = reply => reply.diagnostics.filter(d => d.severity === 'error');

export class Runner {
  constructor(engine, extra = {}) {
    this.engine = engine;
    this.version = 0;
    this.bases = new Map();
    this.driver = {
      edit: (knob, value, commit) => this.edit(write(this.store.files, knob, value), commit),
      reset: () => this.edit(this.store.pristine, true),
      settings: patch => { this.store.set({ settings: { ...this.store.settings, ...patch } }); this.settle(); extra.changed?.(); },
      data: (entries, { allowUnused = false } = {}) => { this.setData(entries && { id: `page ${++this.version}`, text: JSON.stringify(entries), label: 'set on this page', extra: allowUnused }); },
      outline: root => this.outline(root),
      ...extra,
    };
    this.store = new Store(this.driver);
  }

  /** Starts on a model. `state` is what a link said. */
  async open({ name, config = {}, View = null, entry, files, pristine = files, state = {}, data = null, settings = {}, run = true }) {
    this.halt();
    this.bases.clear();
    const { store } = this, knobs = Object.entries(state.knobs ?? {}), lost = [];
    store.clear();
    const packed = state.src && await unpack(state.src);
    if (packed) files = { ...files, ...Object.fromEntries(Object.entries(packed).filter(([f]) => f in files)) };
    else if (state.src) lost.push('its edited source, which arrived damaged');
    store.set({ name, config, View, entry, files, pristine, data, restored: state.pins ?? {}, settings: { ...store.settings, ...Object.fromEntries(Object.entries({ asOf: state.asof ?? settings.asOf ?? config.asOf, worlds: Number(state.worlds) || settings.worlds || config.worlds, seed: state.seed ?? settings.seed ?? config.seed }).filter(([, v]) => v != null).map(([k, v]) => [k, k === 'seed' ? String(v) : v])) } });
    for (const [ref, value] of knobs) {
      const { knob } = resolve(store.knobs, ref), fits = knob && [value].flat().length === [knob.value].flat().length;
      if (fits) store.set({ files: write(store.files, knob, value) }); else lost.push(`\`${ref}\``);
    }
    if (state.data) lost.push('data files, which a link never carries');
    store.set({ notice: lost.length ? `This link also held ${lost.join(' and ')}. The page shows the rest.` : '' });
    this.names();
    if (run) this.settle();
  }
  names() {
    const text = this.store.files[this.store.entry], lifted = lens(text);
    this.lifted = lifted;
    this.store.set({ roots: lifted ? lifted.reports.map(r => r.name) : reports(text).names });
  }
  /** The files to simulate: the author's, plus reports lifted out of checks when there are none. */
  sources(files = this.store.files) { const { entry } = this.store, own = this.lifted && lens(files[entry]); return own ? { ...files, [entry]: own.text } : files; }
  options(worlds) { const { settings, data } = this.store; return { ...data?.extra && { allowUnusedData: true }, asOf: settings.asOf, seed: settings.seed, worlds }; }
  key(worlds) { return JSON.stringify([this.options(worlds), this.store.data?.id]); }

  halt() { clearTimeout(this.timer); this.version++; this.queued = false; this.engine.stop(); }
  edit(files, commit) {
    clearTimeout(this.timer);
    this.version++;
    this.store.set({ files, stale: true });
    this.engine.stop(!commit);
    if (commit) { this.timer = setTimeout(() => this.settle(), 60); this.driver.changed?.(); } else void this.preview();
  }
  setData(data) { this.halt(); this.bases.clear(); this.store.set({ data, base: null, was: null, full: null }); this.settle(); this.driver.changed?.(); }

  async ask(promise) {
    try { return await promise; } catch (e) {
      if (!(e instanceof Superseded)) this.store.set({ diagnostics: [{ code: 'E-INTERNAL', severity: 'error', message: e.message }], stale: false, busy: '' });
      return null;
    }
  }
  /** One draft at a time while a drag lasts, always ending on the newest value. */
  async preview() {
    if (this.drafting) { this.queued = true; return; }
    this.drafting = true;
    do { this.queued = false; await this.draft(this.version); } while (this.queued);
    this.drafting = false;
  }
  async draft(version) {
    const { store } = this, worlds = Math.min(DRAFT, store.settings.worlds), reply = await this.ask(this.engine.draft(store.entry, this.sources(), this.options(worlds), store.data?.text));
    // A drag may have moved on. Its older drafts are still worth a look, unless the full run is in.
    if (!reply || version !== this.version && !this.queued || !store.stale) return;
    this.show(reply, worlds, { draft: true });
  }
  show(reply, worlds, patch) {
    const { store } = this, errors = failed(reply);
    if (!reply.report || errors.length) return store.set({ diagnostics: errors, stale: patch.draft && store.stale, busy: '' });
    if (!store.edited) this.bases.set(this.key(worlds), reply.report);
    const base = this.bases.get(this.key(store.settings.worlds)) ?? null;
    store.set({ report: reply.report, ms: reply.ms, diagnostics: [], base, was: this.bases.get(this.key(worlds)) ?? (patch.draft ? null : base), ...patch, ...patch.draft ? {} : { stale: false } });
  }
  async settle() {
    clearTimeout(this.timer);
    const version = ++this.version, { store, engine } = this, { worlds } = store.settings, now = () => version === this.version;
    this.names();
    engine.stop();
    if (!store.roots.length) return store.set({ stale: false, diagnostics: [], report: null });
    store.set({ stale: true, swept: false, busy: 'Simulating' });
    if (worlds > DRAFT) void this.draft(version);
    const files = this.sources(), options = this.options(worlds), data = store.data?.text;
    const quick = await this.ask(engine.quick(store.entry, files, options, data));
    if (!quick || !now()) return;
    this.show(quick, worlds, { draft: false, busy: 'Looking for flip points' });
    if (!quick.report || failed(quick).length) return;
    if (store.edited) void this.rebase(worlds, now);
    const full = await this.ask(engine.run(store.entry, files, options, data));
    if (!full || !now()) return;
    this.show(full, worlds, { draft: false, busy: '', ...full.report && { full: full.report, swept: true, ms: quick.ms } });
    const tests = await this.ask(engine.test(store.entry, store.files, this.options(worlds)));
    if (tests && now()) store.set({ tests });
  }
  /** The model as it was written, under today's settings, when a link or a new setting left it unrun. */
  async rebase(worlds, now) {
    const { store, engine } = this;
    for (const n of new Set([worlds, Math.min(DRAFT, worlds)])) {
      if (this.bases.has(this.key(n))) continue;
      const key = this.key(n), reply = await this.ask(engine.quick(store.entry, this.sources(store.pristine), this.options(n), store.data?.text, 'base'));
      if (!reply?.report) return;
      this.bases.set(key, reply.report);
      if (now() && n === worlds) store.set({ base: reply.report, was: reply.report });
    }
  }
  async outline(root) {
    const { store } = this, reply = await this.engine.outline(store.entry, this.sources(), root).catch(() => null);
    return reply?.graph ?? null;
  }

  /** The page's state for a link. Edits a slider cannot say go along as packed source. */
  async link(extra = {}) {
    const { store } = this, { settings, config } = store, knobs = Object.fromEntries(store.changes.map(k => [k.ref, k.value]));
    const plain = store.changes.reduce((files, k) => write(files, resolve(assume(files, store.pristine), k.ref).knob ?? k, k.value), store.pristine), exact = Object.keys(store.files).every(f => plain[f] === store.files[f]);
    const pins = Object.fromEntries(Object.entries(store.pins).filter(([, p]) => p.value != null && p.value !== p.initial).map(([k, p]) => [k, p.value]));
    return encode(store.name, {
      ...extra, pins, ...exact ? { knobs } : { src: await pack(Object.fromEntries(Object.entries(store.files).filter(([f, t]) => t !== store.pristine[f]))) },
      asof: settings.asOf !== (config.asOf ?? '2030-01-01') ? settings.asOf : null, worlds: settings.worlds !== (config.worlds ?? 5000) ? settings.worlds : null, seed: settings.seed !== String(config.seed ?? '0') ? settings.seed : null, data: store.data ? 'left-out' : null,
    });
  }
}
export { decode };
