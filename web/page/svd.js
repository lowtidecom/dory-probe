// CMSIS-SVD, read in the page: peripherals (derivedFrom followed), registers (dim arrays expanded), fields with
// their enumerated values. Built-in files are svd/*.svd.gz (ST's DFP SVDs, Apache-2.0: svd/README.md); any other
// SVD the user picks on the Files tab.

// part file name -> the built-in SVD for it
export const BUILTIN = { stm32f42x: 'STM32F429', stm32f40x: 'STM32F407' };

const num = s => {
  if (s === null || s === undefined) return undefined;
  s = String(s).trim().toLowerCase();
  if (s.startsWith('0x')) return parseInt(s, 16) >>> 0;
  if (s.startsWith('#')) return parseInt(s.slice(1).replace(/x/g, '0'), 2) >>> 0;
  return parseInt(s, 10) >>> 0;
};

const kid = (e, name) => {
  for (const c of e.children) if (c.tagName === name) return c;
  return null;
};
const text = (e, name) => {
  const k = kid(e, name);
  return k ? k.textContent.trim() : undefined;
};

export async function loadBuiltin(name) {
  const r = await fetch(`svd/${name}.svd.gz`);
  if (!r.ok) throw new Error(`svd/${name}.svd.gz: ${r.status}`);
  const s = r.body.pipeThrough(new DecompressionStream('gzip'));
  return parse(await new Response(s).text());
}

function fields(reg) {
  const fs = kid(reg, 'fields');
  if (!fs) return [];
  const out = [];
  for (const f of fs.children) {
    if (f.tagName !== 'field') continue;
    let lsb, width;
    if (text(f, 'bitOffset') !== undefined) {
      lsb = num(text(f, 'bitOffset'));
      width = num(text(f, 'bitWidth') || '1');
    } else if (text(f, 'lsb') !== undefined) {
      lsb = num(text(f, 'lsb'));
      width = num(text(f, 'msb')) - lsb + 1;
    } else if (text(f, 'bitRange')) {
      const m = /\[(\d+):(\d+)\]/.exec(text(f, 'bitRange'));
      lsb = Number(m[2]);
      width = Number(m[1]) - lsb + 1;
    }
    const en = {};
    const ev = kid(f, 'enumeratedValues');
    if (ev) {
      for (const v of ev.children) {
        if (v.tagName !== 'enumeratedValue' || text(v, 'value') === undefined) continue;
        en[num(text(v, 'value'))] = text(v, 'name');
      }
    }
    out.push({ name: text(f, 'name'), lsb, width, access: text(f, 'access'), description: text(f, 'description') || '', enums: en });
  }
  return out.sort((a, b) => b.lsb - a.lsb);
}

function registers(p, base) {
  const rs = kid(p, 'registers');
  if (!rs) return [];
  const out = [];
  const add = (e, prefix, off0) => {
    for (const r of e.children) {
      if (r.tagName === 'cluster') {
        add(r, `${prefix}${text(r, 'name')}.`, off0 + num(text(r, 'addressOffset')));
        continue;
      }
      if (r.tagName !== 'register') continue;
      const name = text(r, 'name');
      const off = off0 + num(text(r, 'addressOffset'));
      const dim = num(text(r, 'dim'));
      const one = (n, o) => out.push({ name: n, addr: (base + o) >>> 0, size: num(text(r, 'size') || '32'), access: text(r, 'access'), reset: num(text(r, 'resetValue')), description: text(r, 'description') || '', fields: fields(r) });
      if (dim) {
        const inc = num(text(r, 'dimIncrement'));
        const idx = (text(r, 'dimIndex') || '').split(',');
        for (let i = 0; i < dim; i++) one(name.replace('%s', idx[i] !== undefined && idx[i] !== '' ? idx[i].trim() : String(i)).replace('[]', ''), off + i * inc);
      } else {
        one(name, off);
      }
    }
  };
  add(rs, '', 0);
  return out.sort((a, b) => a.addr - b.addr);
}

export function parse(xmlText) {
  const doc = new DOMParser().parseFromString(xmlText, 'application/xml');
  const err = doc.querySelector('parsererror');
  if (err) throw new Error(`SVD: ${err.textContent.slice(0, 200)}`);
  const dev = doc.documentElement;
  const ps = kid(dev, 'peripherals');
  const byName = new Map();
  for (const p of ps.children) if (p.tagName === 'peripheral') byName.set(text(p, 'name'), p);
  const out = [];
  for (const [name, p] of byName) {
    const base = num(text(p, 'baseAddress'));
    const from = p.getAttribute('derivedFrom');
    const src = kid(p, 'registers') ? p : (from && byName.get(from)) || p;
    out.push({ name, base, group: text(p, 'groupName') || text(src, 'groupName') || '', description: text(p, 'description') || text(src, 'description') || '', derivedFrom: from, registers: registers(src, base) });
  }
  out.sort((a, b) => a.name.localeCompare(b.name));
  return { name: text(dev, 'name'), version: text(dev, 'version'), peripherals: out };
}

// A field's value from the register's
export function fieldValue(f, v) {
  return f.width >= 32 ? v >>> 0 : (v >>> f.lsb) & ((1 << f.width) - 1);
}

// Registers whose read changes something (pops a FIFO, clears a flag). ST's SVDs say none (no readAction), so this
// list is the page's: a data register of a serial block, a FIFO, the OTG's pop.
export function readChanges(p, r) {
  if (r.access === 'write-only') return 'write-only';
  if (/^(DR|RDR|RXDR|DOUT|FIFO|GRXSTSP|RXFIFO|.*FIFO\d*)$/i.test(r.name) && /^(USART|UART|SPI|I2S|I2C|FMPI2C|SDIO|CRYP|HASH|DCMI|SAI|OTG|DFSDM|SPDIF|CEC|QUADSPI)/i.test(p.name + p.group)) return 'a read pops data';
  return '';
}
