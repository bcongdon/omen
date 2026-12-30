// A textarea over a highlighted copy of its text, so the caret, undo, selection and
// accessibility are the browser's own.
import { h } from './dom.js';
import { charAt, tokens } from './source.js';

export class Editor {
  constructor(host, onInput) {
    this.gutter = h('div.gutter', { 'aria-hidden': 'true' });
    this.paint = h('pre.paint', { 'aria-hidden': 'true' });
    this.area = h('textarea', { spellcheck: 'false', autocapitalize: 'off', autocomplete: 'off', wrap: 'off', 'aria-label': 'Omen source' });
    host.replaceChildren(this.gutter, h('div.sheet', null, this.paint, this.area));
    this.marks = [];
    this.focus = null;
    this.area.addEventListener('input', () => { this.focus = null; this.draw(); onInput(this.area.value); });
    this.area.addEventListener('scroll', () => this.sync());
    this.area.addEventListener('keydown', e => {
      if (e.key === 'Tab' && !e.shiftKey && !e.metaKey && !e.ctrlKey) {
        e.preventDefault();
        document.execCommand('insertText', false, '    ');
      } else if (e.key === 'Escape') this.area.blur();
    });
  }

  sync() {
    this.paint.style.transform = `translate(${-this.area.scrollLeft}px, ${-this.area.scrollTop}px)`;
    this.gutter.style.transform = `translateY(${-this.area.scrollTop}px)`;
  }

  show(text, marks = [], focus = null) {
    if (this.area.value !== text) this.area.value = text;
    this.marks = marks;
    this.focus = focus;
    this.draw();
  }

  /** Repaints. Boundaries of tokens, diagnostics and the focused site cut the text into spans. */
  draw() {
    const text = this.area.value, layers = tokens(text).map(([a, b, c]) => [a, b, `t-${c}`]);
    for (const m of this.marks) {
      const a = charAt(text, m.start);
      layers.push([a, Math.max(charAt(text, m.end), a + 1), `mark-${m.severity}`]);
    }
    if (this.focus) layers.push([this.focus.start, this.focus.end, 'mark-focus']);
    const cuts = [...new Set([0, text.length, ...layers.flatMap(l => [l[0], l[1]])])].filter(c => c <= text.length).sort((a, b) => a - b);
    layers.sort((a, b) => a[0] - b[0]);
    const out = document.createDocumentFragment();
    let next = 0, open = [];
    for (let i = 0; i + 1 < cuts.length; i++) {
      const [a, b] = [cuts[i], cuts[i + 1]];
      while (next < layers.length && layers[next][0] <= a) open.push(layers[next++]);
      open = open.filter(l => l[1] > a);
      const chunk = text.slice(a, b);
      out.append(open.length ? h('span', { class: open.map(l => l[2]).join(' ') }, chunk) : chunk);
    }
    out.append('\n');
    this.paint.replaceChildren(out);
    const lines = text.split('\n').length, flagged = new Map(this.marks.map(m => [m.line, m.severity]));
    this.gutter.replaceChildren(...Array.from({ length: lines }, (_, i) => h('div', { class: flagged.get(i + 1) ?? '' }, String(i + 1))));
    this.sync();
  }

  reveal(start) {
    const line = this.area.value.slice(0, start).split('\n').length - 1;
    const size = parseFloat(getComputedStyle(this.area).lineHeight);
    this.area.scrollTop = Math.max(0, line * size - this.area.clientHeight / 3);
    this.area.scrollLeft = 0;
    this.sync();
  }
}
