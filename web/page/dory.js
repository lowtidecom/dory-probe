// The wasm and its imports, by JSPI: the USB and sleep imports are WebAssembly.Suspending, so a call stops the
// wasm until its promise settles, and dory_cmd is wrapped in WebAssembly.promising. One command at a time.
import { Bridge } from './bridge.js';

const enc = new TextEncoder(), dec = new TextDecoder();
const IN_BYTES = 4096;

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

export class Dory {
  constructor(log) {
    this.log = log;
    this.bridge = null;
    this.device = null;
    this.queue = Promise.resolve();
    this.panic = null;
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
      },
    };
    const { instance } = await WebAssembly.instantiateStreaming(fetch('dory_web.wasm'), imports);
    mem = instance.exports.memory;
    const ex = instance.exports;
    const call = async (fn, value) => {
      const b = enc.encode(JSON.stringify(value));
      if (b.length > IN_BYTES) throw new Error(`over ${IN_BYTES} bytes to the wasm`);
      new Uint8Array(mem.buffer, ex.dory_in_ptr(), b.length).set(b);
      const len = await fn(b.length);
      return JSON.parse(text(ex.dory_out_ptr(), len));
    };
    const cmd = WebAssembly.promising(ex.dory_cmd);
    this.wasm = {
      setDevice: d => call(ex.dory_set_device, d),
      cmd: argv => call(cmd, argv),
    };
    await this.wasm.setDevice(this.device ? describe(this.device) : null);
  }

  // Open the granted device and claim its two interfaces (null: none, only --fake commands then)
  async connect(dev) {
    await this.disconnect();
    if (!dev) return [];
    const b = new Bridge(dev);
    const claimed = await b.open();
    this.bridge = b;
    this.device = dev;
    await this.wasm.setDevice(describe(dev));
    return claimed;
  }

  async disconnect() {
    if (this.bridge) await this.bridge.close();
    this.bridge = null;
    this.device = null;
    if (this.wasm) await this.wasm.setDevice(null);
  }

  // One command, as `dory` takes its words: {code, out: [[stderr?, line], ..], ms}
  run(argv) {
    const go = async () => {
      const t0 = performance.now();
      this.panic = null;
      let r;
      try {
        r = await this.wasm.cmd(argv);
      } catch (e) {
        // a panic (a trap), or the page's own error: a fresh instance for the next command
        r = { code: 101, out: [[true, this.panic || `${e.name}: ${e.message}`]] };
        await this.instantiate();
      }
      r.ms = Math.round(performance.now() - t0);
      return r;
    };
    const p = this.queue.then(go, go);
    this.queue = p.catch(() => {});
    return p;
  }

  static async load(log) {
    const d = new Dory(log);
    await d.instantiate();
    return d;
  }
}
