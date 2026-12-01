// Transport 2, two workers and a shared buffer: the wasm runs in one worker and blocks in Atomics.wait;
// the other worker does the USB (WebUSB in a dedicated worker, for a device the page was granted) and
// wakes it. SharedArrayBuffer needs cross-origin isolation (COOP/COEP headers; serve.py sends them).
//
// The shared buffer: Int32 control words, then the data area, then the last error's text.
export const C_STATE = 0;   // 0 idle, 1 request posted (wasm worker), 2 answered (USB worker)
export const C_OP = 1;      // 0 OUT, 1 IN
export const C_IFACE = 2;
export const C_LEN = 3;     // OUT: bytes; IN: capacity
export const C_TIMEOUT = 4; // IN: ms
export const C_RESULT = 5;  // OUT: 0; IN: bytes read; or a negative error code
export const C_ERRLEN = 6;
export const CTL_BYTES = 64;
export const DATA_BYTES = 8192;
export const ERR_AT = CTL_BYTES + DATA_BYTES;
export const ERR_BYTES = 512;
export const SAB_BYTES = ERR_AT + ERR_BYTES;

export function runWorkers(serial, fake, log) {
  if (!self.crossOriginIsolated) {
    return Promise.resolve({ error: 'not cross-origin isolated: SharedArrayBuffer needs the COOP/COEP headers (serve.py sends them)' });
  }
  const sab = new SharedArrayBuffer(SAB_BYTES);
  return new Promise(resolve => {
    const usb = new Worker('usb-worker.js', { type: 'module' });
    const wasm = new Worker('wasm-worker.js', { type: 'module' });
    let finished = false;
    const timer = setTimeout(() => done({ error: 'workers: no result within 30 s' }), 30000);
    function done(r) {
      if (finished) return;
      finished = true;
      clearTimeout(timer);
      wasm.terminate();
      // the USB worker closes the device, then goes
      usb.postMessage({ close: true });
      setTimeout(() => { usb.terminate(); resolve(r); }, 300);
    }
    usb.onerror = e => done({ error: `usb worker: ${e.message}` });
    wasm.onerror = e => done({ error: `wasm worker: ${e.message}` });
    usb.onmessage = ({ data }) => {
      if (data.log) log('usb worker: ' + data.log);
      if (data.error) done({ error: data.error });
      if (data.ready) wasm.postMessage({ sab, desc: data.desc });
    };
    wasm.onmessage = ({ data }) => {
      if (data.log) log('wasm worker: ' + data.log);
      if (data.result) done(data.result);
    };
    usb.postMessage({ sab, serial, fake });
  });
}
