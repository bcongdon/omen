// `page.html?view=examples/used_van.view.js`: one page, on its own, for a preview or an iframe.
import { start } from '../js/engine.js';
import { loadAny } from './load.js';
import { mount } from './host.js';
import { Runner } from './runner.js';
import { decode } from './state.js';
import { follow, isServed, send } from './serve.js';

const query = new URLSearchParams(location.search), path = query.get('view') ?? query.get('model');
let runner, timer;
const hash = () => runner.link().then(text => `#${text.split(/\?(.*)/s)[1] ? `?${text.split(/\?(.*)/s)[1]}` : ''}`);
const driver = {
  hash,
  changed() { clearTimeout(timer); timer = setTimeout(async () => { const next = await hash(); history.replaceState(null, '', next === '#' ? location.pathname + location.search : next); }, 120); },
  // The workbench is the other page. The state goes along in its address.
  ...query.get('xray') !== 'off' && { trace: async (root, node) => { location.href = `index.html${await runner.link({ mode: 'xray', root: root?.replace(/^report:/, '').split('.').pop() ?? null, node })}`; } },
  ...isServed() && { send },
};
try {
  runner = new Runner(await start(new URL('../omen_wasm.wasm', import.meta.url).href), driver);
} catch (e) { document.getElementById('brief').textContent = e.message; throw e; }
mount(document.getElementById('brief'), runner.store);
async function open() {
  const name = path ?? '';
  try {
    if (!path) throw new Error('Name a page in the address, as page.html?view=examples/used_van.view.js.');
    const found = await loadAny(path), { name: _, ...state } = decode(location.hash);
    await runner.open({ name, ...found, state });
    document.title = found.config.title ?? found.entry;
  } catch (e) { runner.store.clear(); runner.store.set({ name, broken: e }); }
}
await open();
addEventListener('hashchange', open);
follow();
