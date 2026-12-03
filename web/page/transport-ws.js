// The WebSocket transport (docs/152 §152.4, W7): the native `dory serve --ws PORT` on this computer, the same JSON as
// the wasm session, so the same views. Any browser (no WebUSB, no JSPI needed), any probe the computer has, and the
// files the page picks are sent over the socket so a command names them the same way (host/src/ws.rs).
//
// The same shape as transport-usb.js: open(), request(req, onEvent), cancel(), close(), putFile, removeFile,
// written(), files.

function b64(bytes) {
  let s = '';
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
}

function unb64(s) {
  return Uint8Array.from(atob(s), c => c.charCodeAt(0));
}

export class WsTransport {
  constructor(ws, log) {
    this.kind = 'ws';
    this.ws = ws;
    this.log = log;
    this.files = new Map();
    this.waiting = null; // {resolve, match, onEvent}
    this.got = [];       // files written by the request running
    this.out = [];       // files written, for written()
    ws.onmessage = e => this.message(JSON.parse(e.data));
    ws.onclose = () => {
      this.log('the WebSocket closed: dory serve --ws stopped?');
      if (this.waiting) this.waiting.resolve({ ok: false, error: { kind: 'no_probe', message: 'the WebSocket to dory serve closed' } });
      this.waiting = null;
    };
  }

  static connect(url, log) {
    return new Promise((resolve, reject) => {
      const ws = new WebSocket(url);
      ws.onopen = () => resolve(new WsTransport(ws, log));
      ws.onerror = () => reject(new Error(`${url}: no dory serve --ws there (or it refused this page's origin)`));
    });
  }

  message(m) {
    const w = this.waiting;
    if (!w) return;
    if (m.file && m.id !== undefined) {
      this.got.push({ name: m.file.name, bytes: unb64(m.file.b64) });
      return;
    }
    if (m.event && m.id !== undefined) {
      if (w.onEvent) w.onEvent(m);
      return;
    }
    if (w.match(m)) {
      this.waiting = null;
      w.resolve(m);
    }
  }

  // one exchange at a time (session.js queues requests; list and open come before any)
  ask(msg, match, onEvent) {
    return new Promise(resolve => {
      this.waiting = { resolve, match, onEvent };
      this.ws.send(JSON.stringify(msg));
    });
  }

  list() {
    return this.ask({ list: true }, m => 'list' in m).then(m => m.list);
  }

  // {session: facts} or {error}; o: {probe, fake, max_level}
  open(o) {
    return this.ask({ open: o }, m => 'session' in m || ('error' in m && !('id' in m)));
  }

  async request(req, onEvent) {
    this.got = [];
    const r = await this.ask(req, m => m.id === req.id, onEvent);
    this.out.push(...this.got);
    return r;
  }

  cancel(id) {
    this.ws.send(JSON.stringify({ cancel: id ?? true }));
  }

  close() {
    // the session ends with the connection; a fresh open replaces it
  }

  async putFile(name, bytes) {
    this.files.set(name, bytes);
    this.ws.send(JSON.stringify({ file: { name, b64: b64(bytes) } }));
  }

  async removeFile(name) {
    this.files.delete(name);
    this.ws.send(JSON.stringify({ remove_file: name }));
  }

  written() {
    const w = this.out;
    this.out = [];
    for (const f of w) this.files.set(f.name, f.bytes);
    return w;
  }
}
