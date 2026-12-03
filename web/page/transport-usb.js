// The WebUSB transport: the whole native dory in wasm (web/src/lib.rs), driving a Session as `dory serve` does,
// with the USB done here through WebUSB (bridge.js) by JSPI. The USB and sleep imports are WebAssembly.Suspending,
// so a call stops the wasm until its promise settles; the exports that reach them are WebAssembly.promising.
//
// The same shape as transport-ws.js (docs/152 §152.4): open(), request(req, onEvent), cancel(), close(), plus
// files (put, remove, written) and the device. One request at a time; session.js queues them.
import { Bridge } from './bridge.js';

const enc = new TextEncoder(), dec = new TextDecoder();
const IN_BYTES = 65536;

export function jspiPresent() {
  return typeof WebAssembly.Suspending === 'function' && typeof WebAssembly.promising === 'function';
}

// The USBDevice as the wasm's Found wants it (bcdDevice from the three version fields)
export function describe(dev) {
  return {
    vendor_id: dev.vendorId,
    product_id: dev.productId,
    product: dev.productName || '',
    serial: dev.serialNumber || '',
    device_version: (dev.deviceVersionMajor << 8) | (dev.deviceVersionMinor << 4) | dev.deviceVersionSubminor,
  };
}

export class UsbTransport {
  constructor(log) {
    this.log = log;
    this.kind = 'webusb';
    this.bridge = null;
    this.device = null;
    this.panic = null;
    this.onEvent = null;
    this.stop = false;
    this.opened = null;   // the open's options, to start again after a panic
    this.files = new Map(); // name -> bytes, given to a fresh instance too
  }

  static async load(log) {
    const t = new UsbTransport(log);
    await t.instantiate();
    return t;
  }

  // A fresh instance of the wasm (at load, and after a panic, which is a trap on wasm32)
  async instantiate() {
    let mem;
    const text = (p, n) => dec.decode(new Uint8Array(mem.buffer, p, n));
    const put = (p, bytes, cap) => {
      const n = Math.min(bytes.length, cap);
      new Uint8Array(mem.buffer, p, n).set(bytes.subarray(0, n));
      return n;
    };
    const imports = {
      dory_usb: {
        transfer_out: new WebAssembly.Suspending(async (k, p, n) => {
          if (!this.bridge) return -4;
          const data = new Uint8Array(mem.buffer, p, n).slice();
          return (await this.bridge.out(k, data)).code;
        }),
        transfer_in: new WebAssembly.Suspending(async (k, p, cap, ms) => {
          if (!this.bridge) return -4;
          const r = await this.bridge.in(k, cap, ms);
          if (r.code) return r.code;
          if (r.data.length > cap) this.log(`IN of ${r.data.length} bytes cut to ${cap}`);
          return put(p, r.data, cap); // mem.buffer read after the await: memory may have grown
        }),
        last_error: (p, cap) => put(p, enc.encode(this.bridge ? this.bridge.lastError : 'no device open'), cap),
      },
      dory_clock: {
        now_ms: () => performance.now(),
        unix_ms: () => Date.now(),
        sleep_ms: new WebAssembly.Suspending(ms => new Promise(res => setTimeout(res, ms))),
      },
      dory_page: {
        log: (p, n) => {
          const s = text(p, n);
          if (s.startsWith('panic: ')) this.panic = s;
          this.log('wasm: ' + s);
        },
        event: (p, n) => {
          const v = JSON.parse(text(p, n));
          if (this.onEvent) this.onEvent(v);
        },
        cancelled: () => (this.stop ? 1 : 0),
      },
    };
    const { instance } = await WebAssembly.instantiateStreaming(fetch('dory_web.wasm'), imports);
    mem = instance.exports.memory;
    const ex = instance.exports;
    this.mem = () => mem;
    const send = (value, raw) => {
      const b = enc.encode(raw ? value : JSON.stringify(value));
      if (b.length > IN_BYTES) throw new Error(`over ${IN_BYTES} bytes to the wasm`);
      const at = ex.dory_in_ptr(); // first: it may grow the memory, which detaches the old buffer
      new Uint8Array(mem.buffer, at, b.length).set(b);
      return b.length;
    };
    const back = len => JSON.parse(text(ex.dory_out_ptr(), len));
    const call = (fn, value) => back(fn(send(value)));
    const open = WebAssembly.promising(ex.dory_open);
    const request = WebAssembly.promising(ex.dory_request);
    this.wasm = {
      setDevice: d => call(ex.dory_set_device, d),
      open: async o => back(await open(send(o))),
      request: async line => back(await request(send(line, true))),
      close: () => ex.dory_close(),
      put: (name, bytes) => {
        const p = ex.dory_alloc(bytes.length);
        new Uint8Array(mem.buffer, p, bytes.length).set(bytes);
        return call(ex.dory_file_put, name);
      },
      remove: name => call(ex.dory_file_remove, name),
      files: () => back(ex.dory_files()),
      written: () => back(ex.dory_written()).map(f => ({ name: f.name, bytes: new Uint8Array(mem.buffer, f.ptr, f.len).slice() })),
    };
    this.wasm.setDevice(this.device ? describe(this.device) : null);
    for (const [n, b] of this.files) this.wasm.put(n, b);
  }

  // Open the granted device and claim its two interfaces (null: none, a fake bench only then)
  async connect(dev) {
    await this.disconnect();
    if (!dev) return [];
    const b = new Bridge(dev);
    const claimed = await b.open();
    this.bridge = b;
    this.device = dev;
    this.wasm.setDevice(describe(dev));
    return claimed;
  }

  async disconnect() {
    if (this.wasm) this.wasm.close();
    if (this.bridge) await this.bridge.close();
    this.bridge = null;
    this.device = null;
    if (this.wasm) this.wasm.setDevice(null);
  }

  // A session: {fake, max_level}. {session: facts} or {error}
  async open(o) {
    this.opened = o;
    try {
      return await this.wasm.open(o);
    } catch (e) {
      await this.recover();
      return { error: { kind: 'unsupported', message: this.panic || `${e.name}: ${e.message}` } };
    }
  }

  // One request object; events to onEvent as they come. The answer.
  async request(req, onEvent) {
    this.onEvent = onEvent;
    this.stop = false;
    try {
      return await this.wasm.request(JSON.stringify(req));
    } catch (e) {
      // a panic (a trap): the session is gone; a fresh instance and session for the next request
      const message = this.panic || `${e.name}: ${e.message}`;
      await this.recover();
      return { id: req.id, ok: false, command: req.command, error: { kind: 'unsupported', message: `the page's wasm stopped: ${message} (a fresh session was started)` }, exit: 101, lines: [[true, message]] };
    } finally {
      this.onEvent = null;
    }
  }

  async recover() {
    this.panic = null;
    await this.instantiate();
    if (this.opened) {
      try { await this.wasm.open(this.opened); } catch (e) { this.log(`reopen: ${e.message}`); }
    }
  }

  cancel() {
    this.stop = true;
  }

  close() {
    this.opened = null;
    if (this.wasm) this.wasm.close();
  }

  putFile(name, bytes) {
    this.files.set(name, bytes);
    return this.wasm.put(name, bytes);
  }

  removeFile(name) {
    this.files.delete(name);
    return this.wasm.remove(name);
  }

  written() {
    const w = this.wasm.written();
    for (const f of w) this.files.set(f.name, f.bytes);
    return w;
  }
}
