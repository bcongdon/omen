// A page's state in the URL hash: `#saas_runway?mode=brief&k.signups=50,130&p.target=600000`.
//
// Everything stays in the browser. What a slider can say is written as `k.<assumption>`, so a link reads
// like a sentence and survives an edit elsewhere in the model. Any other edit travels as packed source.
const own = ['mode', 'root', 'asof', 'worlds', 'seed', 'src', 'data'];

export function encode(name, state = {}) {
  const query = new URLSearchParams();
  for (const key of own) if (state[key] != null && state[key] !== '') query.set(key, state[key]);
  for (const [ref, value] of Object.entries(state.knobs ?? {})) query.set(`k.${ref}`, [value].flat().join(','));
  for (const [key, value] of Object.entries(state.pins ?? {})) query.set(`p.${key}`, typeof value === 'string' ? `~${value}` : JSON.stringify(value));
  // These are safe in a fragment and much easier to read as themselves.
  const text = query.toString().replace(/%2C/g, ',').replace(/%7E/g, '~').replace(/%2F/g, '/');
  return `#${name}${text && `?${text}`}`;
}

export function decode(hash) {
  const [name, text = ''] = hash.replace(/^#/, '').split(/\?(.*)/s), state = { name: safely(name), knobs: {}, pins: {} };
  for (const [key, value] of new URLSearchParams(text)) {
    if (own.includes(key)) state[key] = value;
    else if (key.startsWith('k.')) { const values = value.split(',').map(Number); if (value && values.every(Number.isFinite)) state.knobs[key.slice(2)] = values.length > 1 ? values : values[0]; }
    else if (key.startsWith('p.')) { try { state.pins[key.slice(2)] = value.startsWith('~') ? value.slice(1) : JSON.parse(value); } catch { /* A broken pin is no pin. */ } }
  }
  return state;
}
function safely(text) { try { return decodeURIComponent(text); } catch { return text; } }

const pipe = async (bytes, stream) => new Uint8Array(await new Response(new Blob([bytes]).stream().pipeThrough(stream)).arrayBuffer());
/** Edited files as text for a URL. */
export async function pack(files) {
  const bytes = await pipe(new TextEncoder().encode(JSON.stringify(files)), new CompressionStream('deflate-raw'));
  let text = '';
  for (let i = 0; i < bytes.length; i += 4096) text += String.fromCharCode(...bytes.subarray(i, i + 4096));
  return btoa(text).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}
/** Undoes `pack`. Null when the text is damaged or is not a map of source files. */
export async function unpack(text) {
  try {
    const bytes = Uint8Array.from(atob(text.replace(/-/g, '+').replace(/_/g, '/')), c => c.charCodeAt(0));
    const files = JSON.parse(new TextDecoder().decode(await pipe(bytes, new DecompressionStream('deflate-raw'))));
    return files && typeof files === 'object' && Object.entries(files).every(([k, v]) => k.endsWith('.omn') && typeof v === 'string') ? files : null;
  } catch { return null; }
}
