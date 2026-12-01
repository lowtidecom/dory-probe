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

// Write the device's description, run, and parse the JSON the run leaves (run may return a number or a promise)
export async function runWasm(ex, desc, run) {
  const s = JSON.stringify(desc);
  const n = putText(ex.memory, ex.dory_in_ptr(), s, 1024);
  if (n !== new TextEncoder().encode(s).length) return { error: `device description over 1024 bytes: ${s.slice(0, 80)}` };
  const len = await run(n);
  return JSON.parse(text(ex.memory, ex.dory_out_ptr(), len));
}
