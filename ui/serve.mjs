#!/usr/bin/env node
// Shows one page or model on this computer, reloads it on save, and takes a reader's feedback back.
//   node ui/serve.mjs examples/used_van.view.js [--port 8000] [--wait]
// `Send to agent` writes `used_van.feedback.md` and `.json` beside the page. `--wait` exits after the first one,
// so an agent can run this, share the address and read the answer from the output.
import { createServer } from 'node:http';
import { watch } from 'node:fs';
import { readFile, realpath, stat, writeFile } from 'node:fs/promises';
import { basename, dirname, extname, join, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

const TYPES = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.css': 'text/css; charset=utf-8', '.wasm': 'application/wasm', '.svg': 'image/svg+xml', '.png': 'image/png', '.omn': 'text/plain; charset=utf-8', '.json': 'application/json', '.csv': 'text/csv; charset=utf-8' };
const LIMIT = 1e6, ui = await realpath(dirname(fileURLToPath(import.meta.url)));

function fail(message) { console.error(message); process.exit(2); }
let options;
try { options = parseArgs({ allowPositionals: true, options: { port: { type: 'string', default: '0' }, wait: { type: 'boolean', default: false } } }); } catch (e) { fail(e.message); }
const { values, positionals: [target] } = options, port = Number(values.port);
if (!target || !/\.(view\.js|omn)$/.test(target)) fail('Name a page or a model: node ui/serve.mjs path/to/name.view.js');
if (!Number.isInteger(port) || port < 0 || port > 65535) fail(`${values.port} is not a port.`);
const file = await realpath(resolve(target)).catch(() => fail(`${target} does not exist.`));
await stat(join(ui, 'omen_wasm.wasm')).catch(() => fail('The engine is not built yet. Run ./ui/build.sh first.'));
const folder = dirname(file), stem = basename(file).replace(/\.(view\.js|omn)$/, ''), listeners = new Set();

/** The file behind a path, or null. Hidden files, unknown kinds and links out of the folder are not there. */
async function find(path) {
  const own = path.startsWith('/w/'), root = own ? folder : ui, parts = path.slice(own ? 3 : 1).split('/');
  if (parts.some(p => !p || p.startsWith('.') || /[\\\0]/.test(p)) || !TYPES[extname(path)]) return null;
  const real = await realpath(join(root, ...parts)).catch(() => null);
  return real?.startsWith(root + sep) ? real : null;
}
async function body(req) {
  const parts = [];
  let size = 0;
  for await (const part of req) { size += part.length; if (size > LIMIT) throw Object.assign(new Error('Too long'), { status: 413 }); parts.push(part); }
  return Buffer.concat(parts).toString('utf8');
}
async function feedback(req, res) {
  // Another site open in the same browser can reach this port, but it cannot send JSON or this origin.
  if (req.headers.origin !== `http://${req.headers.host}` || !/^application\/json\b/.test(req.headers['content-type'] ?? '')) return res.writeHead(403).end();
  const text = await body(req);
  let told;
  try { told = JSON.parse(text); } catch { return res.writeHead(400).end(); }
  if (typeof told?.text !== 'string') return res.writeHead(400).end();
  const to = join(folder, `${stem}.feedback`);
  await writeFile(`${to}.md`, told.text.endsWith('\n') ? told.text : `${told.text}\n`);
  await writeFile(`${to}.json`, `${JSON.stringify(told, null, 2)}\n`);
  res.writeHead(204).end();
  console.log(`\nFeedback, saved to ${to}.md\n\n${told.text}`);
  if (values.wait) res.on('close', stop);
}

const server = createServer(async (req, res) => {
  try {
    const host = `127.0.0.1:${server.address().port}`;
    // A name that merely points at this computer must not be able to read the page.
    if (![host, host.replace('127.0.0.1', 'localhost')].includes(req.headers.host)) return res.writeHead(403).end();
    const path = decodeURIComponent(new URL(req.url, `http://${host}`).pathname);
    if (path === '/api/feedback') return req.method === 'POST' ? await feedback(req, res) : res.writeHead(405).end();
    if (req.method !== 'GET' && req.method !== 'HEAD') return res.writeHead(405).end();
    if (path === '/api/events') {
      res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-store' }).write(': ready\n\n');
      listeners.add(res); res.on('close', () => listeners.delete(res));
      return;
    }
    if (path === '/') return res.writeHead(302, { location: start }).end();
    const found = await find(path);
    if (!found) return res.writeHead(404).end();
    let data = await readFile(found);
    if (extname(found) === '.html') data = String(data).replace('<head>', '<head>\n<meta name="omen-serve" content="1">');
    res.writeHead(200, { 'content-type': TYPES[extname(path)], 'cache-control': 'no-store' }).end(data);
  } catch (e) { if (!res.headersSent) res.writeHead(e.status ?? (e instanceof URIError ? 400 : 500)); res.end(); }
});
const start = `/page.html?view=/w/${encodeURIComponent(basename(file))}`;
let pause;
const watcher = watch(folder, (_, name) => {
  if (!name || !/\.(js|omn|json|csv)$/.test(name) || /\.feedback\./.test(name)) return;
  clearTimeout(pause);
  pause = setTimeout(() => { for (const res of listeners) res.write('event: change\ndata: {}\n\n'); }, 80);
});
function stop() { watcher.close(); for (const res of listeners) res.end(); server.close(); server.closeAllConnections(); }
process.on('SIGINT', stop); process.on('SIGTERM', stop);
server.on('error', e => fail(e.code === 'EADDRINUSE' ? `Port ${port} is taken. Leave out --port to get a free one.` : e.message));
server.listen(port, '127.0.0.1', () => console.log(`http://127.0.0.1:${server.address().port}${start}\nOnly this computer can open it. Ctrl-C stops it.`));
