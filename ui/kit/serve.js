// The page's side of `ui/serve.mjs`: reload on save, and hand feedback back. Without that server it does nothing.
const served = () => document.querySelector('meta[name=omen-serve]');
export async function send(feedback) {
  const reply = await fetch('/api/feedback', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(feedback) });
  if (!reply.ok) throw new Error('The server did not take it');
}
/** Reloads when a file changes. The state is in the address, so nothing the reader did is lost. */
export function follow() { if (served()) new EventSource('/api/events').addEventListener('change', () => location.reload()); }
export const isServed = () => !!served();
