// Transport 1, JSPI: the wasm runs on the page; its USB imports are WebAssembly.Suspending, so a call
// stops the wasm until the transfer's promise settles. WebAssembly.promising wraps the export.
import { Bridge } from './bridge.js';
import { put, putText, text, runWasm, describe } from './wasmio.js';

export function jspiPresent() {
  return typeof WebAssembly.Suspending === 'function' && typeof WebAssembly.promising === 'function';
}

export async function runJspi(dev, log) {
  if (!jspiPresent()) return { error: 'no JSPI in this browser (WebAssembly.Suspending is missing)' };
  const b = new Bridge(dev);
  try {
    const claimed = await b.open();
    log(`jspi: claimed interfaces ${JSON.stringify(claimed)}`);
    let mem;
    const imports = {
      dory_usb: {
        transfer_out: new WebAssembly.Suspending(async (k, p, n) => {
          const data = new Uint8Array(mem.buffer, p, n).slice();
          return (await b.out(k, data)).code;
        }),
        transfer_in: new WebAssembly.Suspending(async (k, p, cap, ms) => {
          const r = await b.in(k, cap, ms);
          if (r.code) return r.code;
          if (r.data.length > cap) log(`jspi: IN of ${r.data.length} bytes cut to ${cap}`);
          return put(mem, p, r.data, cap); // mem.buffer read after the await: memory may have grown
        }),
        last_error: (p, cap) => putText(mem, p, b.lastError, cap),
      },
      dory_page: { log: (p, n) => log('wasm: ' + text(mem, p, n)) },
    };
    const { instance } = await WebAssembly.instantiateStreaming(fetch('dory_web.wasm'), imports);
    mem = instance.exports.memory;
    const run = WebAssembly.promising(instance.exports.dory_run);
    return await runWasm(instance.exports, describe(dev), run);
  } catch (e) {
    return { error: `${e.name}: ${e.message}` };
  } finally {
    await b.close();
  }
}
