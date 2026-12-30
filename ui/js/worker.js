// One omen-wasm instance behind the raw `alloc` / `invoke` / `free` exports.
const encoder = new TextEncoder(), decoder = new TextDecoder();
let wasm = null;

function invoke(request) {
  const body = encoder.encode(JSON.stringify(request));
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
