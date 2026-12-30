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
/** Shows `make()` beside the pointer while it is over `node`. */
export function hover(node, make) {
  node.addEventListener('pointerenter', () => { tip.replaceChildren(...[make()].flat()); document.body.append(tip); });
  node.addEventListener('pointermove', e => {
    const r = tip.getBoundingClientRect();
    tip.style.left = `${Math.min(e.clientX + 14, innerWidth - r.width - 8)}px`;
    tip.style.top = `${e.clientY + 18 + r.height > innerHeight ? e.clientY - r.height - 12 : e.clientY + 18}px`;
  });
  node.addEventListener('pointerleave', () => tip.remove());
  return node;
}
export const hideTip = () => tip.remove();
