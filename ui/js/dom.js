const SVG = 'http://www.w3.org/2000/svg';

function build(node, props, kids) {
  for (const [k, v] of Object.entries(props ?? {})) {
    if (v == null || v === false) continue;
    if (k.startsWith('on')) node.addEventListener(k.slice(2), v);
    else if (k === 'text') node.textContent = v;
    else node.setAttribute(k, v === true ? '' : v);
  }
  node.append(...kids.flat(3).filter(k => k != null && k !== false));
  return node;
}
/** `h('div.card', {title}, child, ...)`. Text children are never parsed as HTML. */
export function h(tag, props, ...kids) {
  const [name, ...classes] = tag.split('.');
  const node = document.createElement(name || 'div');
  if (classes.length) node.className = classes.join(' ');
  return build(node, props, kids);
}
export function s(tag, props, ...kids) {
  const [name, ...classes] = tag.split('.');
  const node = document.createElementNS(SVG, name);
  if (classes.length) node.setAttribute('class', classes.join(' '));
  return build(node, props, kids);
}
/** Replaces a node's children, skipping empty ones like `h` does. */
export function fill(node, ...kids) { node.replaceChildren(...kids.flat(4).filter(k => k != null && k !== false)); }
export const $ = id => document.getElementById(id);

const segmenter = new Intl.Segmenter(undefined, { granularity: 'grapheme' });
/** The first `max` characters as a reader counts them. Only a bounded prefix is looked at, so a huge literal costs no more than a long one. */
export function head(text, max = 200) {
  const near = text.slice(0, max * 8), parts = [];
  for (const { segment } of segmenter.segment(near)) {
    if (parts.length === max) return { parts, whole: false };
    parts.push(segment);
  }
  if (near.length === text.length) return { parts, whole: true };
  parts.pop(); // The prefix may have cut this one in half.
  return { parts, whole: false };
}
export function clip(text, max) {
  const { parts, whole } = head(text, max);
  return whole ? text : parts.join('').trimEnd() + '…';
}

/** Compact number: thousands separators above 1,000, else three or so significant digits. */
export function num(x, digits = 3) {
  if (x == null) return 'n/a';
  if (typeof x === 'string') return x;
  const a = Math.abs(x);
  if (a && a < 1e-4) return x.toExponential(1).replace('-', '−');
  const text = a >= 1000 ? x.toLocaleString('en-US', { maximumFractionDigits: 0 })
    : x.toLocaleString('en-US', { maximumFractionDigits: a >= 100 ? 1 : a >= 1 ? 2 : digits + (a < 0.01 ? 1 : 0) });
  return text.replace('-', '−');
}
export const pct = (x, d = 0) => x == null ? 'n/a' : x > 0 && x < 0.001 ? '<0.1%' : `${(x * 100).toFixed(x < 0.01 && x > 0 ? 1 : d)}%`;
export const unitOf = u => !u || ['Number', 'Real', 'Rat', 'Int'].includes(u) ? '' : u;

/** A short name for a ledger or symbol ID. */
export function brief(id) {
  const [decl, path] = id.replace(/^(report|check|reject):/, '').split('#');
  const name = decl.split('.').slice(1).join('.') || decl;
  if (!path || path === 'value') return name;
  const steps = path.split('/').filter(p => !['body', 'value', 'result', 'then', 'else', 'cond'].includes(p));
  const named = steps.findLast(p => /^(let|arm):/.test(p))?.replace(/^\w+:/, '');
  return named ? `${name} › ${named}` : name;
}

const tip = h('div.tip', { role: 'tooltip' });
function moveTip(x, y) {
  const r = tip.getBoundingClientRect();
  tip.style.left = `${Math.min(x + 14, innerWidth - r.width - 8)}px`;
  tip.style.top = `${y + 18 + r.height > innerHeight ? Math.max(4, y - r.height - 12) : y + 18}px`;
}
/** Shows a tooltip beside a point on screen. */
export function tipAt(content, x, y) {
  tip.replaceChildren(...content);
  if (!tip.isConnected) document.body.append(tip);
  moveTip(x, y);
}
/** Shows `make()` beside the pointer while it is over `node`. */
export function hover(node, make) {
  node.addEventListener('pointerenter', e => tipAt([make()].flat(), e.clientX, e.clientY));
  node.addEventListener('pointermove', e => moveTip(e.clientX, e.clientY));
  node.addEventListener('pointerleave', () => tip.remove());
  return node;
}
export const hideTip = () => tip.remove();
