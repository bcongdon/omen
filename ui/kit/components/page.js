// The frame around a page: its bar, its rail of assumptions, its errors and the reader's notes.
import { Component, html, useEffect, useRef, useState } from '../runtime.js';
import { useStore } from '../store.js';
import { feedback } from '../diff.js';
import { Problem, ticked } from './parts.js';

/** `<Page controls=${rail}>…</Page>`: a column to read, and beside it what the reader can move. */
export function Page({ controls, title = 'Assumptions', children }) {
  const store = useStore(), rail = useRef(null), count = store.changes.length;
  useEffect(() => {
    const narrow = matchMedia('(max-width: 940px)'), fit = () => { if (rail.current) rail.current.open = !narrow.matches; };
    fit(); narrow.addEventListener('change', fit);
    return () => narrow.removeEventListener('change', fit);
  }, []);
  return html`<div class="o-page ${controls ? '' : 'solo'}">
    ${controls && html`<details class="o-rail-box" ref=${rail} open><summary><span>${title}</span>${count > 0 && html`<b>${count} changed</b>`}</summary>
      <aside aria-label=${title}><h2>${title}</h2>${controls}</aside></details>`}
    <main>${children}</main></div>`;
}

/** Keeps one broken page from taking the bar with it, and says what broke. */
export class ErrorBoundary extends Component {
  componentDidCatch(error) { this.setState({ error }); }
  componentDidUpdate(old) { if (old.mark !== this.props.mark && this.state.error) this.setState({ error: null }); }
  render({ children, name }, { error }) { return error ? html`<${Broken} error=${error} name=${name} />` : children; }
}
export const Broken = ({ error, name }) => html`<div class="o-page solo"><main><div class="o-problem big" role="alert" data-binding-error><b>${name ? `${name} stopped with an error` : 'This page stopped with an error'}</b>
  <p>${error.name && error.name !== 'Error' ? `${error.name}: ` : ''}${error.message}</p>${error.stack && html`<pre>${error.stack.split('\n').filter(l => !l.includes('/vendor/')).slice(0, 8).join('\n')}</pre>`}
  <p>The model is fine if X-Ray opens it. Fix the view file and reload.</p></div></main></div>`;

/** Names the page got wrong outside any component, as in \`model.prob('typo', …)\`. */
export function Complaints() {
  const store = useStore(), [list, set] = useState([]);
  useEffect(() => { const next = [...store.model.problems]; if (next.join() !== list.join()) set(next); });
  return list.length > 0 && html`<${Problem} what="Part of this page" problems=${list} />`;
}

/** What the engine refused, while the last good answer stays on the page. */
export function Refusal() {
  const store = useStore(), [first] = store.diagnostics;
  if (store.notice && !first) return html`<div class="o-notice" role="status">${ticked(store.notice)} <button class="link" onClick=${() => store.set({ notice: '' })}>Dismiss</button></div>`;
  return first && html`<div class="o-notice bad" role="alert"><b>${first.code}</b> ${ticked(first.message)} ${store.report && 'What you see is from before that change. '}${store.edited && html`<button class="link" onClick=${store.resetKnobs}>Go back to the model as written</button>`}</div>`;
}

export function Notes() {
  const store = useStore();
  return store.notes.length > 0 && html`<section class="o-notes" aria-label="Your notes"><h2>Your notes</h2><ul>${store.notes.map(n => html`<li key=${n.id}><div>${n.about && html`<small>${n.about}</small>`}<p>${n.text}</p></div><button class="quiet" aria-label="Remove this note" onClick=${() => store.dropNote(n.id)}>✕</button></li>`)}</ul>
    <p class="o-gloss">They go out with ${store.driver.send ? 'Send to agent and ' : ''}Copy diff. Nothing leaves this page until then.</p></section>`;
}

/** A button that says for a moment what it did. */
function Doer({ label, done, act, title, solid }) {
  const [said, say] = useState(''), timer = useRef(0);
  const go = async () => { let text = done; try { await act(); } catch (e) { text = e.message || 'That did not work'; } say(text); clearTimeout(timer.current); timer.current = setTimeout(() => say(''), 1800); };
  return html`<button class=${solid ? 'solid' : ''} title=${title} onClick=${go}><span aria-live="polite">${said || label}</span></button>`;
}
async function copy(text) {
  try { await navigator.clipboard.writeText(text); } catch {
    // Without permission the old way still works, inside a click.
    const box = Object.assign(document.createElement('textarea'), { value: text }); document.body.append(box); box.select();
    const ok = document.execCommand('copy'); box.remove(); if (!ok) throw new Error('Copying is blocked here');
  }
}

export function Bar() {
  const store = useStore(), { driver, settings } = store, [open, setOpen] = useState(false), pill = useRef(null), link = async () => { const url = new URL(location.href); url.hash = await driver.hash(); return url.href; };
  useEffect(() => {
    if (!open) return;
    const out = e => { if (!pill.current?.contains(e.target)) setOpen(false); }, key = e => { if (e.key === 'Escape') { setOpen(false); pill.current?.querySelector('button').focus(); } };
    addEventListener('pointerdown', out); addEventListener('keydown', key);
    return () => { removeEventListener('pointerdown', out); removeEventListener('keydown', key); };
  }, [open]);
  const worlds = n => `${n.toLocaleString('en-US')} worlds`, tone = store.status === 'error' || store.diagnostics.length ? 'bad' : store.draft || store.stale || store.status === 'loading' ? 'busy' : store.busy ? 'late' : 'good';
  const text = store.diagnostics.length ? 'Refused' : !store.report ? store.roots.length || !store.entry ? 'Simulating' : 'No reports' : store.draft ? `draft · ${worlds(store.report.worlds)}` : worlds(store.report.worlds), touched = store.edited || store.notes.length > 0 || Object.values(store.pins).some(p => p.value !== p.initial);
  return html`<header class="o-bar"><img src=${new URL('../../icon.svg', import.meta.url).href} alt="" width="20" height="20" />
    ${driver.models ? html`<select class="o-model" aria-label="Model" value=${store.name} onChange=${e => driver.open(e.target.value)}>${driver.models.map(([group, list]) => html`<optgroup label=${group}>${list.map(([value, name]) => html`<option value=${value}>${name}</option>`)}</optgroup>`)}${!driver.models.some(([, list]) => list.some(([v]) => v === store.name)) && html`<option value=${store.name}>${store.config.title ?? store.entry}</option>`}</select>` : html`<b class="o-name">${store.config.title ?? store.entry ?? 'Omen'}</b>`}
    <span class="o-run" ref=${pill}><button class="o-pill ${tone}" data-status=${store.swept && !store.stale ? 'settled' : store.stale && store.status === 'ready' ? 'waiting' : store.status} aria-expanded=${String(open)} onClick=${() => setOpen(!open)} title="How this was run"><i></i>${text}</button>
      ${open && html`<div class="o-card o-settings"><label>As of<input type="date" value=${settings.asOf} onChange=${e => e.target.value && driver.settings({ asOf: e.target.value })} /></label>
        <label>Worlds<select value=${settings.worlds} onChange=${e => driver.settings({ worlds: Number(e.target.value) })}>${[...new Set([1000, 5000, 10000, settings.worlds])].sort((a, b) => a - b).map(n => html`<option value=${n}>${n.toLocaleString('en-US')}</option>`)}</select></label>
        <label>Seed<input inputmode="numeric" pattern="[0-9]+" value=${settings.seed} onChange=${e => /^\d+$/.test(e.target.value) && driver.settings({ seed: e.target.value })} /></label>
        ${(driver.pickData || store.data) && html`<label>Data<span>${store.data ? store.data.label : 'as written in the model'}${driver.pickData && html` <button class="link" onClick=${driver.pickData}>${store.data ? 'Replace' : 'Load files'}</button>`}${store.data && html` <button class="link" onClick=${() => driver.data(null)}>Clear</button>`}</span></label>`}
        <p>${store.busy ? `${store.busy}…` : store.report ? `${worlds(store.report.worlds)} in ${(store.ms / 1000).toFixed(store.ms < 1000 ? 2 : 1)} s, on this computer.` : 'Starting…'}</p></div>`}</span>
    <span class="o-gap"></span>
    ${touched && html`<button onClick=${store.resetKnobs} disabled=${!store.edited && !Object.values(store.pins).some(p => p.value !== p.initial)} title="Go back to the model as written">Reset</button>`}
    <${Doer} label="Copy link" done="Link copied" title="A link to exactly this state. It holds your edits, not your data files." act=${async () => copy(await link())} />
    <${Doer} label="Copy diff" done="Copied" title="What you changed, what moved and your notes, as text for the agent" act=${async () => copy(feedback(store, await driver.hash()).text)} />
    ${driver.send && html`<${Doer} solid label="Send to agent" done="Sent" title="Write your feedback beside the model" act=${async () => driver.send(feedback(store, await driver.hash()))} />`}
    ${driver.trace && html`<span class="o-mode" role="group" aria-label="View"><button aria-pressed="true">Brief</button><button aria-pressed="false" onClick=${() => driver.trace(null, null)}>X-Ray</button></span>`}
    <button class="quiet o-theme" title="Switch between light and dark" aria-label="Switch between light and dark" onClick=${theme}>◐</button></header>`;
}
export function theme() {
  const root = document.documentElement, next = getComputedStyle(root).colorScheme.includes('dark') ? 'light' : 'dark';
  root.dataset.theme = next;
  try { localStorage.setItem('omen-theme', next); } catch { /* A page without storage just forgets. */ }
}
