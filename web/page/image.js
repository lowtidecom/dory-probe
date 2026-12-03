// An image for `dory flash`, which takes a binary and an address: a .bin as it is (the address given), an ELF's
// loadable segments or an Intel HEX file's records turned into one span (gaps 0xFF, as erased flash reads). Only
// what lands in the part's flash goes in; anything else (RAM data's load copy is in flash, so it stays) is listed.

function elfSpans(bytes) {
  const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  if (bytes[4] !== 1 || bytes[5] !== 1) throw new Error('only 32-bit little-endian ELFs');
  const phoff = dv.getUint32(28, true), phentsize = dv.getUint16(42, true), phnum = dv.getUint16(44, true);
  const out = [];
  for (let i = 0; i < phnum; i++) {
    const o = phoff + i * phentsize;
    if (dv.getUint32(o, true) !== 1) continue; // PT_LOAD
    const off = dv.getUint32(o + 4, true), paddr = dv.getUint32(o + 12, true), filesz = dv.getUint32(o + 16, true);
    if (filesz) out.push({ addr: paddr >>> 0, data: bytes.subarray(off, off + filesz) });
  }
  return out;
}

function hexSpans(text) {
  const out = [];
  let upper = 0;
  for (const raw of text.split(/\r?\n/)) {
    const l = raw.trim();
    if (!l) continue;
    if (l[0] !== ':') throw new Error(`HEX: a line not starting with ':': ${l.slice(0, 20)}`);
    const b = Uint8Array.from(l.slice(1).match(/../g).map(x => parseInt(x, 16)));
    const n = b[0], off = (b[1] << 8) | b[2], type = b[3];
    const sum = b.reduce((a, x) => (a + x) & 0xff, 0);
    if (sum !== 0) throw new Error(`HEX: bad checksum on ${l.slice(0, 20)}`);
    if (type === 0) out.push({ addr: (upper + off) >>> 0, data: b.subarray(4, 4 + n) });
    else if (type === 4) upper = ((b[4] << 8) | b[5]) << 16;
    else if (type === 2) upper = ((b[4] << 8) | b[5]) << 4;
    else if (type === 1) break;
  }
  return out;
}

// {addr, bytes, from, left_out: [{addr, size}]} for `dory flash FILE ADDR`. flashRegions: [{base, size}] (the part
// file's); a .bin goes at `binAddr`.
export function toFlashImage(name, bytes, flashRegions, binAddr) {
  const lower = name.toLowerCase();
  let spans;
  if (bytes[0] === 0x7f && bytes[1] === 0x45 && bytes[2] === 0x4c && bytes[3] === 0x46) spans = elfSpans(bytes);
  else if (lower.endsWith('.hex') || lower.endsWith('.ihex')) spans = hexSpans(new TextDecoder().decode(bytes));
  else return { addr: binAddr >>> 0, bytes, from: 'a binary, at the address given', left_out: [] };
  const inFlash = s => flashRegions.some(r => s.addr >= r.base && s.addr + s.data.length <= r.base + r.size);
  const keep = spans.filter(inFlash);
  const left = spans.filter(s => !inFlash(s)).map(s => ({ addr: s.addr, size: s.data.length }));
  if (!keep.length) throw new Error(`${name}: nothing in it lands in the part's flash`);
  const lo = Math.min(...keep.map(s => s.addr)), hi = Math.max(...keep.map(s => s.addr + s.data.length));
  const out = new Uint8Array(hi - lo).fill(0xff);
  for (const s of keep) out.set(s.data, s.addr - lo);
  return { addr: lo, bytes: out, from: `${keep.length} segment(s) of the ${spans === null ? '' : lower.endsWith('.hex') ? 'HEX file' : 'ELF'} in flash, gaps filled with 0xFF`, left_out: left };
}
