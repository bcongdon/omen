// Renders the bundled guide cards: headings, paragraphs, lists, fences and inline code.
import { h } from './dom.js';
import { tokens } from './source.js';

function inline(text, open) {
  return text.split(/(`[^`]+`)/).filter(Boolean).map(part => {
    if (!part.startsWith('`')) return part;
    const code = part.slice(1, -1), topic = /^(?:omen guide )?([EW]-[A-Z-]+)$/.exec(code)?.[1];
    return topic ? h('button.link', { onclick: () => open(topic) }, h('code', null, topic)) : h('code', null, code);
  });
}

export function code(text) {
  const kids = [];
  let at = 0;
  for (const [a, b, cls] of tokens(text)) { kids.push(text.slice(at, a), h(`span.t-${cls}`, null, text.slice(a, b))); at = b; }
  return h('pre.code', null, ...kids, text.slice(at));
}

export function markdown(text, open) {
  const out = [];
  for (const [i, part] of text.split(/^```/m).entries()) {
    if (i % 2) {
      const cut = part.indexOf('\n'), lang = part.slice(0, cut).trim(), body = part.slice(cut + 1).replace(/\n$/, '');
      out.push(lang.startsWith('omn') ? code(body) : h('pre.code', null, body));
      continue;
    }
    for (const block of part.split(/\n\s*\n/)) {
      const t = block.trim();
      if (!t) continue;
      const head = /^(#+)\s+(.*)$/.exec(t);
      if (head) out.push(h(head[1].length === 1 ? 'h2' : 'h3', null, inline(head[2], open)));
      else if (/^[-*] /.test(t)) out.push(h('ul', null, t.split(/\n(?=[-*] )/).map(li => h('li', null, inline(li.slice(2).replace(/\s*\n\s*/g, ' '), open)))));
      else if (t.startsWith('|')) out.push(h('pre.code', null, t));
      else out.push(h('p', null, inline(t.replace(/\s*\n\s*/g, ' '), open)));
    }
  }
  return out;
}
