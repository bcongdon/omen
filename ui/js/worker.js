// One omen-wasm instance behind the raw `alloc` / `invoke` / `free` exports.
const encoder = new TextEncoder(), decoder = new TextDecoder();
const LIMIT = 16 << 20;
let wasm = null;

function invoke({ data, ...request }) {
  // The data file goes first and unparsed, so an error in it names the file's own line.
  const body = encoder.encode(`{"data":${data},${JSON.stringify(request).slice(1)}`);
  if (body.length > LIMIT) {
    const message = `This request is ${(body.length / (1 << 20)).toFixed(1)} MiB with its source and data. The engine takes at most 16 MiB.`;
    return { op: request.op, report: null, graph: null, text: null, diagnostics: [{ code: 'E-REQUEST', severity: 'error', message, primary: null, related: [], fixes: [], guide: 'E-REQUEST' }] };
  }
  const at = wasm.alloc(body.length) >>> 0;
  if (!at) throw new Error('The engine could not allocate the request.');
  new Uint8Array(wasm.memory.buffer, at, body.length).set(body);
  const packed = BigInt.asUintN(64, wasm.invoke(at, body.length));
  const out = Number(packed >> 32n), len = Number(packed & 0xffffffffn);
  if (!out) throw new Error('The engine could not allocate its response.');
  // Memory may have grown, so take a new view and copy before freeing.
  const text = decoder.decode(new Uint8Array(wasm.memory.buffer, out, len).slice());
  wasm.free(out, len);
  wasm.free(at, body.length);
  return JSON.parse(text);
}

onmessage = async ({ data }) => {
  if (data.module) {
    wasm = (await WebAssembly.instantiate(data.module, {})).exports;
    return postMessage({ ready: true });
  }
  const began = performance.now();
  try {
    const response = invoke(data.request);
    postMessage({ id: data.id, response, ms: performance.now() - began });
  } catch (error) {
    postMessage({ id: data.id, trap: String(error?.message ?? error) });
  }
};
