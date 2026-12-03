// What several views need from the target, all through the session's own commands (docs/152 §152.5: the page
// keeps no copy of what dory does): bytes by `read`, words by `peek`, the part file's memory map by `parts show`.

export function fromHex(s) {
  const b = new Uint8Array(s.length / 2);
  for (let i = 0; i < b.length; i++) b[i] = parseInt(s.substr(i * 2, 2), 16);
  return b;
}

export const word = (b, i) => (b[i] | (b[i + 1] << 8) | (b[i + 2] << 16) | (b[i + 3] << 24)) >>> 0;

// `read ADDR BYTES`: the bytes, or throws with the answer's error
export async function readBytes(session, addr, n) {
  const r = await session.run('read', [`0x${(addr >>> 0).toString(16)}`, String(n)]);
  if (!r.ok) throw Object.assign(new Error(r.error.message), { answer: r });
  return fromHex(r.result.hex);
}

// The part a command picked (`part` in its answer), and that part file's regions, once per part
const parts = new Map();
export async function partMap(session, name) {
  if (!name) return null;
  if (!parts.has(name)) {
    const r = await session.run('parts show', [name]);
    parts.set(name, r.ok ? r.result.part_file : null);
  }
  return parts.get(name);
}

// [{name, kind: flash|ram|rom|periph, base, size, what}] from a part file, plus the Cortex-M system space
export function regions(pf) {
  const out = [];
  const m = pf && pf.memory;
  if (m) {
    for (const f of m.flash || []) {
      const size = f.size || (f.sectors || []).reduce((a, [n, s]) => a + n * s, 0);
      out.push({ name: f.name, kind: 'flash', base: f.base, size, what: f.what });
    }
    for (const r of m.ram || []) out.push({ name: r.name, kind: 'ram', base: r.base, size: r.size, what: r.what });
    if (m.boot_rom) out.push({ name: m.boot_rom.name, kind: 'rom', base: m.boot_rom.base, size: m.boot_rom.size, what: m.boot_rom.what });
  }
  out.push({ name: 'peripherals', kind: 'periph', base: 0x40000000, size: 0x20000000, what: 'reads of some registers change them (a FIFO, a status flag)' });
  out.push({ name: 'system (SCS, DWT, FPB, ITM)', kind: 'periph', base: 0xe0000000, size: 0x100000, what: '' });
  return out;
}

export function regionOf(rs, addr) {
  return (rs || []).find(r => addr >= r.base && addr < r.base + r.size) || null;
}

// The part's name from an answer (`part` is {name, by, ...} once a command picked one)
export function partName(answer) {
  const p = answer && answer.part;
  return p ? (p.name || null) : null;
}
