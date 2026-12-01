// Moving bytes in and out of the wasm's memory, for both transports
const enc = new TextEncoder(), dec = new TextDecoder();

export function text(mem, p, n) {
  return dec.decode(new Uint8Array(mem.buffer, p, n));
}

export function put(mem, p, bytes, cap) {
  const n = Math.min(bytes.length, cap);
  new Uint8Array(mem.buffer, p, n).set(bytes.subarray(0, n));
  return n;
}

export function putText(mem, p, s, cap) {
  return put(mem, p, enc.encode(s), cap);
}

// Write the serial, run, and parse the JSON the run leaves (run may return a number or a promise)
export async function runWasm(ex, serial, run) {
  const n = putText(ex.memory, ex.dory_in_ptr(), serial || '', 256);
  const len = await run(n);
  return JSON.parse(text(ex.memory, ex.dory_out_ptr(), len));
}
