// A pool of single-instance workers. Each lane keeps only its newest request: a stale
// simulation is stopped by replacing its worker, since `invoke` cannot be interrupted.

export class Superseded extends Error {}

class Lane {
  constructor(module) { this.module = module; this.next = 0; this.spawn(); }

  spawn() {
    const worker = new Worker(new URL('./worker.js', import.meta.url));
    this.worker = worker;
    this.job = null;
    this.ready = new Promise((resolve, reject) => {
      worker.onmessage = ({ data }) => {
        if (data.ready) return resolve();
        const job = this.job;
        if (!job || job.id !== data.id) return;
        this.job = null;
        if (data.trap) { this.replace(); job.reject(new Error(`The engine trapped: ${data.trap}`)); }
        else job.resolve({ ...data.response, ms: data.ms });
      };
      worker.onerror = e => { reject(new Error(e.message)); this.job?.reject(new Error(e.message)); };
    });
    worker.postMessage({ module: this.module });
  }

  replace() { this.worker.terminate(); this.spawn(); }

  cancel() {
    if (!this.job) return;
    this.job.reject(new Superseded());
    this.replace();
  }

  send(request) {
    this.cancel();
    return new Promise((resolve, reject) => {
      const job = { id: ++this.next, resolve, reject };
      this.job = job;
      this.ready.then(() => { if (this.job === job) this.worker.postMessage({ id: job.id, request }); }, reject);
    });
  }
}

export async function start(url) {
  const reply = await fetch(url);
  if (!reply.ok) throw new Error(`${url} is missing (${reply.status}). Run ui/build.sh first.`);
  const module = await WebAssembly.compile(await reply.arrayBuffer());
  const lanes = {};
  // `data` is the snapshot file's own text, so the engine sees duplicate keys and exact numbers.
  const call = (lane, op, entry, files, options = {}, data = '[]') =>
    (lanes[lane] ??= new Lane(module)).send({ abi: 'omen/0', op, entry, files, options, data });
  return {
    check: (entry, files) => call('check', 'check', entry, files),
    fmt: (entry, files) => call('tools', 'fmt', entry, files),
    guide: topic => call('guide', 'guide', null, {}, topic ? { topic } : {}),
    outline: (entry, files, root) => call('outline', 'xray', entry, files, root ? { root } : {}),
    xray: (entry, files, options, data) => call('xray', 'xray', entry, files, options, data),
    run: (entry, files, options, data) => call('run', 'run', entry, files, options, data),
    /** A quick look. It leaves out sensitivity sweeps, which rerun the model many times over. */
    draft: (entry, files, options, data, op = 'run') => call(`draft-${op}`, op, entry, files, { ...options, noSweeps: true }, data),
    /** Every world but no sweeps, for a page that shows the shapes first and the flip points when they come. */
    quick: (entry, files, options, data, lane = 'quick') => call(lane, 'run', entry, files, { ...options, noSweeps: true }, data),
    test: (entry, files, options, data) => call('test', 'test', entry, files, options, data),
    /** Stops simulations. `drafts` spares the quick ones, which a drag relies on finishing. */
    stop(drafts = false) { for (const lane of ['run', 'quick', 'xray', 'test', ...(drafts ? [] : ['draft-run', 'draft-xray'])]) lanes[lane]?.cancel(); },
  };
}
