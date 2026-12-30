// A stand-in for an engine that reports trajectories. The verifier serves the app a second
// time under /fixture/, where this small model replaces one example and the worker adds
// `trajectories(inflow)` to each run. Everything else is the real app and the real engine.
export const MODEL = `// Synthetic reservoir levels.
let inflow = guess(4, "monthly inflow");
report level = inflow;
`;

/** Two scenarios and two policies over 36 months. Self-contained, because the worker gets its source text. */
export function trajectories(root, inflow) {
  const walk = seed => { let a = seed * 7919 + 1; return () => { a = (a * 48271) % 2147483647; return a / 2147483647 - 0.5; }; };
  const at = i => new Date(Date.UTC(2030, i, 1)).toISOString().slice(0, 10);
  const months = Array.from({ length: 36 }, (_, i) => i), out = [];
  for (const [rain, gain] of [['Dry', 0.4], ['Wet', 1]]) for (const [policy, drain] of [['Hold', 0.5], ['Release', 2]]) {
    const worlds = Array.from({ length: 200 }, (_, w) => {
      const next = walk(w + 1);
      let level = 50;
      return months.map(i => { if (i) level += inflow * gain - drain + next() * 14; return level; });
    });
    out.push({
      root, stratum: [`fixture.Rain=${rain}`], policy, unit: 'Number',
      steps: months.map(i => {
        const row = worlds.map(w => w[i]).sort((a, b) => a - b), q = p => row[Math.floor(p * 199)];
        // In the wet scenario the slowest worlds have no level yet, which hides the top quantile.
        const pending = rain === 'Wet' ? Math.max(0, i - 23) / 100 : 0;
        return { at: at(i), p05: q(0.05), p25: q(0.25), p50: q(0.5), p75: q(0.75), p95: pending > 0.05 ? null : q(0.95), mean: row.reduce((a, b) => a + b) / 200, pending };
      }),
      paths: worlds.slice(0, 24).map((values, world) => ({ world, values })),
    });
  }
  return out;
}

export const patch = worker => {
  const send = 'postMessage({ id: data.id, response,';
  if (worker.split(send).length !== 2) throw new Error('js/worker.js no longer sends responses the way this fixture expects.');
  return `${trajectories}\n${worker.replace(send, `
    if (data.request.op === 'run' && response.report) response.report.trajectories = trajectories(response.report.outcomes[0].root, Number(/guess\\(([\\d.]+)/.exec(Object.values(data.request.files)[0])[1]));
    ${send}`)}`;
};
