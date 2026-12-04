// The page's one session (docs/152 §152.2): requests in the JSON `dory serve` takes, over either transport (the
// wasm's WebUSB one or a WebSocket to a native `dory serve`), one at a time, each with its events. Views call
// `run(command, args, opts)`. It also keeps what every view shows in its corner: the lock level, what the level
// refuses, and the last refusal.

const LEVELS = ['inspect', 'pintest', 'debug', 'full'];

export function levelAtLeast(have, need) {
  if (!need || need === '-') return true;
  return LEVELS.indexOf(have || 'full') >= LEVELS.indexOf(need);
}

export class Session {
  constructor(transport, log) {
    this.t = transport;
    this.log = log;
    this.facts = null;
    this.level = null;
    this.lastRefusal = null;
    this.id = 0;
    this.queue = Promise.resolve();
    this.busy = null;    // the request running: {id, command}
    this.table = null;   // `commands`: name -> {level, args, summary}
    this.listeners = new Set();
  }

  // Something changed that views show (level, busy, facts): each listener is called with the session
  onChange(f) {
    this.listeners.add(f);
    return () => this.listeners.delete(f);
  }

  changed() {
    for (const f of this.listeners) {
      try { f(this); } catch (e) { this.log(`view: ${e.message}`); }
    }
  }

  // A session on the transport's probe, or on a fake bench (`fake`): the standing facts, or throws
  async open(opts = {}) {
    const r = await this.t.open({ fake: opts.fake || null, max_level: opts.maxLevel || null, probe: opts.probe || null });
    if (r.error) {
      this.facts = null;
      this.changed();
      throw Object.assign(new Error(r.error.message), { kind: r.error.kind, hint: r.error.hint });
    }
    this.facts = r.session;
    this.level = r.session.level;
    // the table, for the levels each command needs (a disabled button says which)
    const c = await this.run('commands', {});
    if (c.ok) {
      this.table = new Map(c.result.commands.map(x => [x.command, x]));
    }
    this.changed();
    return this.facts;
  }

  // The level a command needs (from the table), or null if the table doesn't know it
  needs(command) {
    const c = this.table && this.table.get(command);
    return c ? c.level : null;
  }

  // Whether the session's level allows `command`; and if not, the words a greyed-out button says
  allows(command) {
    const need = this.needs(command);
    if (!this.facts) return { ok: false, why: 'not connected' };
    if (levelAtLeast(this.level, need)) return { ok: true };
    return { ok: false, why: `needs ${need} (the probe is at ${this.level})` };
  }

  // One request: {ok, result, ...}. opts: lines (the command line's lines too, as events and in the answer),
  // onEvent (each event as it comes), files (written files are handed to onFile)
  run(command, args = {}, opts = {}) {
    const go = async () => {
      const id = ++this.id;
      const req = { id, command, args };
      if (opts.lines) req.lines = true;
      this.busy = { id, command, t0: performance.now() };
      this.changed();
      let r;
      try {
        r = await this.t.request(req, ev => {
          if (opts.onEvent) opts.onEvent(ev.event || ev);
        });
      } finally {
        this.busy = null;
      }
      // an answer's `level` is the probe's lock; the session's own (with --max-level) comes from its facts
      if (r.error && r.error.kind === 'refused_by_level') this.lastRefusal = { command, message: r.error.message, at: new Date() };
      if (command === 'lock status' || command.startsWith('lock ')) {
        // the session follows the probe after a lock command
        const s = await this.t.request({ id: ++this.id, command: 'session', args: {} }, () => {});
        if (s.ok) {
          this.facts = s.result;
          this.level = s.result.level;
        }
      }
      if (this.t.written) {
        const w = this.t.written();
        if (w.length && opts.onFile) w.forEach(opts.onFile);
        else if (w.length && this.onFile) w.forEach(this.onFile);
      }
      this.changed();
      return r;
    };
    const p = this.queue.then(go, go);
    this.queue = p.catch(() => {});
    return p;
  }

  // Stop the request running (a watch, capture, uart read): it ends early with what it had
  cancel() {
    if (this.busy) this.t.cancel(this.busy.id);
  }

  // Something a view must do before the session ends (the package view's pkg release): run by close()
  beforeClose(f) {
    this.closing = this.closing || new Set();
    this.closing.add(f);
    return () => this.closing.delete(f);
  }

  async close() {
    for (const f of this.closing || []) {
      try { await f(this); } catch (e) { this.log(`closing: ${e.message}`); }
    }
    this.t.close();
    this.facts = null;
    this.changed();
  }
}
