// Symbols from an ELF the user picked (docs/152 §152.3: "go to address or symbol", "symbols if an ELF was picked").
// Only the symbol table: ELF32, little-endian, the way arm-none-eabi-gcc writes it. Not a disassembler (that's
// dulse's, dulse-hook.js).

export function elfSymbols(bytes) {
  const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  if (dv.getUint32(0, false) !== 0x7f454c46) throw new Error('not an ELF');
  if (bytes[4] !== 1 || bytes[5] !== 1) throw new Error('only 32-bit little-endian ELFs');
  const shoff = dv.getUint32(32, true), shentsize = dv.getUint16(46, true), shnum = dv.getUint16(48, true);
  const sec = i => {
    const o = shoff + i * shentsize;
    return { type: dv.getUint32(o + 4, true), offset: dv.getUint32(o + 16, true), size: dv.getUint32(o + 20, true), link: dv.getUint32(o + 24, true), entsize: dv.getUint32(o + 36, true) };
  };
  const dec = new TextDecoder();
  const syms = [];
  for (let i = 0; i < shnum; i++) {
    const s = sec(i);
    if (s.type !== 2) continue; // SHT_SYMTAB
    const str = sec(s.link);
    const name = off => {
      let e = str.offset + off;
      while (e < bytes.length && bytes[e]) e++;
      return dec.decode(bytes.subarray(str.offset + off, e));
    };
    for (let o = s.offset; o + 16 <= s.offset + s.size; o += s.entsize || 16) {
      const info = bytes[o + 12], type = info & 15, shndx = dv.getUint16(o + 14, true);
      if ((type !== 1 && type !== 2) || shndx === 0) continue; // OBJECT, FUNC, defined
      const n = name(dv.getUint32(o, true));
      if (!n || n.startsWith('$')) continue;
      let v = dv.getUint32(o + 4, true);
      if (type === 2) v &= ~1; // the Thumb bit
      syms.push({ name: n, addr: v >>> 0, size: dv.getUint32(o + 8, true), func: type === 2 });
    }
  }
  syms.sort((a, b) => a.addr - b.addr);
  return syms;
}

// The symbol an address is in (or just after), as "name+0x10"
export function symbolAt(syms, addr) {
  if (!syms || !syms.length) return '';
  let lo = 0, hi = syms.length - 1, best = -1;
  while (lo <= hi) {
    const m = (lo + hi) >> 1;
    if (syms[m].addr <= addr) { best = m; lo = m + 1; } else hi = m - 1;
  }
  if (best < 0) return '';
  const s = syms[best];
  const off = addr - s.addr;
  if (s.size && off >= s.size && off > 0x1000) return '';
  return off ? `${s.name}+0x${off.toString(16)}` : s.name;
}

// The symbols of the ELF picked on the Files tab (the first .elf/.axf/.out there), or null
const cache = new Map();
export async function pickedSymbols(files) {
  for (const [name] of files.have) {
    if (!/\.(elf|axf|out)$/i.test(name)) continue;
    if (cache.has(name)) return cache.get(name);
    const t = files.s.t;
    const bytes = t.files && t.files.get(name);
    if (!bytes) continue;
    try {
      const s = elfSymbols(bytes);
      cache.set(name, s);
      return s;
    } catch (e) {
      cache.set(name, null);
    }
  }
  return null;
}
