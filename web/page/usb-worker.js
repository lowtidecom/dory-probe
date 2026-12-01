// The USB worker of transport 2: opens the granted device, then serves the wasm worker's requests from
// the shared buffer. It never blocks (Atomics.waitAsync), so WebUSB's promises can run here.
import { Bridge, findGranted } from './bridge.js';
import { installFake } from './fake-usb.js';
import * as W from './workers.js';
import { describe } from './wasmio.js';

const enc = new TextEncoder();
let bridge = null;

self.onmessage = async ({ data }) => {
  if (data.close) {
    if (bridge) await bridge.close();
    return;
  }
  const { sab, serial, fake } = data;
  if (fake) installFake(fake, serial);
  if (!navigator.usb) {
    postMessage({ error: 'no navigator.usb in a dedicated worker' });
    return;
  }
  const dev = await findGranted(serial);
  if (!dev) {
    postMessage({ error: `worker: ${serial} isn't in navigator.usb.getDevices() (not granted to this origin yet?)` });
    return;
  }
  bridge = new Bridge(dev);
  try {
    const claimed = await bridge.open();
    postMessage({ log: `claimed interfaces ${JSON.stringify(claimed)}` });
  } catch (e) {
    postMessage({ error: `worker open: ${e.name}: ${e.message}` });
    return;
  }
  const ctl = new Int32Array(sab, 0, W.CTL_BYTES / 4);
  const buf = new Uint8Array(sab, W.CTL_BYTES, W.DATA_BYTES);
  postMessage({ ready: true, desc: describe(dev) });
  for (;;) {
    let s;
    while ((s = Atomics.load(ctl, W.C_STATE)) !== 1) {
      const w = Atomics.waitAsync(ctl, W.C_STATE, s);
      if (w.async) await w.value;
    }
    const k = ctl[W.C_IFACE], n = ctl[W.C_LEN];
    let r;
    if (ctl[W.C_OP] === 0) {
      r = await bridge.out(k, buf.slice(0, n));
    } else {
      r = await bridge.in(k, Math.min(n, W.DATA_BYTES), ctl[W.C_TIMEOUT]);
      if (!r.code) {
        const m = Math.min(r.data.length, n, W.DATA_BYTES);
        buf.set(r.data.subarray(0, m));
        r = { code: m };
      }
    }
    if (r.code < 0) {
      const e = enc.encode(bridge.lastError).subarray(0, W.ERR_BYTES);
      new Uint8Array(sab, W.ERR_AT, W.ERR_BYTES).set(e);
      ctl[W.C_ERRLEN] = e.length;
    }
    ctl[W.C_RESULT] = r.code;
    Atomics.store(ctl, W.C_STATE, 2);
    Atomics.notify(ctl, W.C_STATE);
  }
};
