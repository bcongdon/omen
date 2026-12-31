// What a page shows and what the reader has done to it. A driver runs the engine and calls `set`; components
// read `store` and `model` and never touch the engine.
import { createContext, useCallback, useContext, useEffect, useRef, useState } from './runtime.js';
import { Model } from './query.js';
import { assumptions, moved, resolve } from './knobs.js';

export class Store {
  /**
   * `driver` turns wishes into runs: `files(next, done)` takes edited source, `reset()`, `settings(patch)`,
   * `trace(root, id)` opens the X-ray, `data()` asks for data files. Those it leaves out, the page does not offer.
   */
  constructor(driver) {
    this.driver = driver;
    this.watchers = new Set();
    this.version = 0;
    this.asleep = false;
    this.clear();
  }
  clear() {
    Object.assign(this, {
      name: '', config: {}, View: null, broken: null, entry: null, files: {}, pristine: {}, roots: [], knobs: [], named: {},
      report: null, was: null, base: null, full: null, graph: null, tests: null, diagnostics: [], draft: false, stale: true, swept: false, ms: 0, busy: '',
      settings: { asOf: '2030-01-01', worlds: 5000, seed: '0' }, data: null, pins: {}, restored: {}, notes: [], popover: null, notice: '', hues: {},
    });
    this.memo = null;
  }
  set(patch) {
    // Reading the assumptions out of a long source takes a while, so only a new source is read.
    const read = ['files', 'pristine'].some(k => patch[k] && (Object.keys(patch[k]).length !== Object.keys(this[k]).length || Object.entries(patch[k]).some(([f, text]) => this[k][f] !== text)));
    Object.assign(this, patch);
    // Sliders add the labels they are given, so other parts of the page can use them.
    if (patch.config) this.named = { ...patch.config.labels };
    if (read) this.knobs = assumptions(this.files, this.pristine);
    this.memo = null;
    this.version++;
    for (const f of this.watchers) f();
  }
  watch(f) { this.watchers.add(f); return () => this.watchers.delete(f); }

  /** A fresh facade for each state, so its answers and complaints belong to one moment. */
  get model() {
    return this.memo ??= new Model({ report: this.report, was: this.edited ? this.was : null, full: this.full ?? this.report, files: this.files, knobs: this.knobs, roots: this.roots, labels: this.named, hues: this.hues, draft: this.draft });
  }
  get edited() { return Object.keys(this.files).some(f => this.files[f] !== this.pristine[f]); }
  get changes() { return this.knobs.filter(moved); }
  get status() { return this.broken || this.diagnostics.length && !this.report ? 'error' : !this.report ? 'loading' : this.draft ? 'draft' : 'ready'; }

  setKnob = (ref, value, { commit = true } = {}) => {
    const { knob } = resolve(this.knobs, ref);
    if (knob) this.driver.edit(knob, value, commit);
  };
  resetKnobs = () => { this.set({ notes: this.notes, pins: Object.fromEntries(Object.entries(this.pins).map(([k, p]) => [k, { ...p, value: p.initial }])) }); this.driver.reset(); };
  setData = (entries, options) => this.driver.data?.(entries, options);
  openXray = id => this.driver.trace?.(null, id);
  addNote = note => { this.set({ notes: [...this.notes, { id: Math.max(0, ...this.notes.map(n => n.id)) + 1, ...note }], popover: null }); this.driver.changed?.(); };
  dropNote = id => { this.set({ notes: this.notes.filter(n => n.id !== id) }); this.driver.changed?.(); };
  /** Remembers a reader's threshold, for the link and the diff. */
  pin(key, value, about) {
    const old = this.pins[key];
    if (old && old.value === value) return;
    this.set({ pins: { ...this.pins, [key]: { initial: value, ...old, ...about, value } } });
    this.driver.changed?.();
  }
}

export const Context = createContext(null);
export const useStore = () => useContext(Context).store;
export const useModel = () => useStore().model;

/** Runs a question and keeps its complaints for the component that asked. */
export function ask(model, question) {
  const outer = model.problems;
  model.problems = new Set();
  try { return [question(), [...model.problems]]; } finally { model.problems = outer; }
}

/** `useState` whose value travels in the page's link and in the diff the reader sends back. */
export function usePinned(key, initial, about = {}) {
  const store = useStore(), first = useRef(initial), start = store.pins[key]?.value ?? store.restored[key] ?? initial;
  useEffect(() => { if (!store.pins[key]) store.set({ pins: { ...store.pins, [key]: { initial: first.current, value: store.restored[key] ?? first.current, ...about } } }); }, [key]);
  return [start, useCallback(value => store.pin(key, typeof value === 'function' ? value(store.pins[key]?.value ?? first.current) : value, about), [key])];
}

/** The width of an element, for deciding how many labels fit. */
export function useWidth(initial = 640) {
  const [width, set] = useState(initial), watcher = useRef(null);
  // A chart often starts as a placeholder, so the element to measure may come later.
  const ref = useCallback(el => {
    watcher.current?.disconnect();
    if (!el) return;
    set(Math.round(el.getBoundingClientRect().width));
    watcher.current = new ResizeObserver(([entry]) => set(Math.round(entry.contentRect.width)));
    watcher.current.observe(el);
  }, []);
  return [ref, width];
}
