// The wasm worker of transport 2: the crate's blocking calls block here for real, in Atomics.wait,
// while the USB worker does the transfer.
import { put, text, runWasm } from './wasmio.js';
import * as W from './workers.js';

self.onmessage = async ({ data }) => {
  const { sab, serial } = data;
  const ctl = new Int32Array(sab, 0, W.CTL_BYTES / 4);
  const buf = new Uint8Array(sab, W.CTL_BYTES, W.DATA_BYTES);
  let mem;
  const call = (op, k, n, ms) => {
    ctl[W.C_OP] = op;
    ctl[W.C_IFACE] = k;
    ctl[W.C_LEN] = n;
    ctl[W.C_TIMEOUT] = ms;
    Atomics.store(ctl, W.C_STATE, 1);
    Atomics.notify(ctl, W.C_STATE);
    while (Atomics.load(ctl, W.C_STATE) === 1) Atomics.wait(ctl, W.C_STATE, 1);
    const r = ctl[W.C_RESULT];
    Atomics.store(ctl, W.C_STATE, 0);
    return r;
  };
  const imports = {
    dory_usb: {
      transfer_out: (k, p, n) => {
        if (n > W.DATA_BYTES) return -5;
        buf.set(new Uint8Array(mem.buffer, p, n));
        return call(0, k, n, 0);
      },
      transfer_in: (k, p, cap, ms) => {
        const r = call(1, k, Math.min(cap, W.DATA_BYTES), ms);
        if (r > 0) new Uint8Array(mem.buffer, p, r).set(buf.subarray(0, r));
        return r;
      },
      last_error: (p, cap) => put(mem, p, new Uint8Array(sab, W.ERR_AT, ctl[W.C_ERRLEN]).slice(), cap),
    },
    dory_page: { log: (p, n) => postMessage({ log: text(mem, p, n) }) },
  };
  try {
    const { instance } = await WebAssembly.instantiateStreaming(fetch('dory_web.wasm'), imports);
    mem = instance.exports.memory;
    const result = await runWasm(instance.exports, serial, n => instance.exports.dory_run(n));
    postMessage({ result });
  } catch (e) {
    postMessage({ result: { error: `${e.name}: ${e.message}` } });
  }
};
