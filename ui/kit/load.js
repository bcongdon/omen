// Finds a page and its model. Both must come from this site: a link may name them, and a view is code.
import { mask } from '../js/source.js';

export function local(path) {
  const url = new URL(path, document.baseURI);
  if (url.origin !== location.origin || !/^https?:$/.test(url.protocol)) throw new Error(`${path} is on another site. A page can only open views and models from its own.`);
  return url;
}
async function text(url) {
  const reply = await fetch(url, { cache: 'no-cache' });
  if (!reply.ok) throw new Error(`${url.pathname} is missing (${reply.status}).`);
  return reply.text();
}

/** The source of a model and of everything it imports, by file name. */
export async function loadModel(path) {
  const url = local(path), entry = url.pathname.split('/').pop(), files = {}, wanted = [entry];
  for (let name; (name = wanted.shift());) {
    if (files[name] != null) continue;
    files[name] = await text(new URL(name, url));
    const masked = mask(files[name]);
    for (const m of files[name].matchAll(/\bimport\s+"([^"]+)"/g)) if (masked.startsWith('import', m.index)) wanted.push(m[1]);
  }
  return { entry, files };
}

/** A view module, its settings and its model. `model` defaults to the file of the same name. */
export async function loadView(path, stamp = '') {
  const url = local(path);
  // An import error has no detail of its own, so a missing file is found out first.
  await text(url);
  const module = await import(stamp ? `${url.href}?v=${stamp}` : url.href);
  if (typeof module.default !== 'function') throw new Error(`${url.pathname} has no default export. Export the page as \`export default function View({ model }) { … }\`.`);
  const config = module.config ?? {};
  return { View: module.default, config, ...await loadModel(new URL(config.model ?? url.pathname.split('/').pop().replace(/\.view\.js$/, '.omn'), url).href) };
}
/** Opens either kind of path. A model without a view gets a page made for it. */
export const loadAny = path => /\.view\.js$/.test(path) ? loadView(path) : loadModel(path).then(m => ({ View: null, config: {}, ...m }));
