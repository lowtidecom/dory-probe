// Memory viewer (docs/152 §152.3 item 3): hex and ASCII, the part file's regions, go to an address or a symbol.
// Live mode is `watch` over the words on screen, so the core keeps running; a byte that changed flashes, with the
// probe's time. Edits go through `poke`, only at `debug` and up, and only into RAM unless you say otherwise.
import { h, hex, parseNum, errText } from '../ui.js';
import { readBytes, partMap, regions, regionOf, partName, word } from '../target.js';
import { pickedSymbols, symbolAt } from '../elf.js';

const ROWS = 16, COLS = 16;
// at most this many words in one watch (the probe's script holds up to 1024 bytes)
const LIVE_WORDS = 64;

export function mount(el, { session, files }) {
  let base = 0x20000000;
  let bytes = null;
  let rs = null;
  let syms = null;
  let live = false;
  const addr = h('input', { type: 'text', value: hex(base), size: 22, title: 'an address (0x...) or a symbol from the ELF on the Files tab' });
  const len = h('select', {}, ...[64, 128, 256, 512, 1024].map(n => h('option', { value: n, selected: n === 256 }, `${n} bytes`)));
  const region = h('select', {}, h('option', { value: '' }, '(regions: after the first read)'));
  const status = h('div', { class: 'small' });
  const grid = h('table', { class: 'hex mono' });
  const liveBtn = h('button', {}, 'Live');
  const allowRom = h('input', { type: 'checkbox' });
  const n = () => Number(len.value) || 256;

  const resolve = async s => {
    const v = parseNum(s);
    if (!Number.isNaN(v)) return v;
    syms = await pickedSymbols(files);
    const f = syms && syms.find(x => x.name === s.trim());
    if (f) return f.addr;
    throw new Error(`${s}: not an address${syms ? ', nor a symbol in the ELF' : ' (and no ELF picked on the Files tab for symbols)'}`);
  };

  const fillRegions = () => {
    region.innerHTML = '';
    region.append(h('option', { value: '' }, 'go to a region'));
    for (const r of rs) region.append(h('option', { value: r.base }, `${r.name} ${hex(r.base)} (${r.kind}${r.size ? `, ${r.size >= 1024 ? `${r.size >> 10} KB` : `${r.size} B`}` : ''})`));
  };

  const draw = (changed = new Set()) => {
    grid.innerHTML = '';
    if (!bytes) return;
    const reg = regionOf(rs, base);
    for (let r = 0; r * COLS < bytes.length; r++) {
      const a = base + r * COLS;
      const tr = h('tr', {}, h('td', { class: 'small' }, hex(a)));
      const ascii = [];
      for (let c = 0; c < COLS; c++) {
        const i = r * COLS + c;
        if (i >= bytes.length) break;
        const td = h('td', { class: changed.has(i) ? 'changed' : '' }, bytes[i].toString(16).padStart(2, '0'));
        if (c % 4 === 0) {
          td.title = `${hex(a + c)} word ${hex(word(bytes, i))}${syms ? ` ${symbolAt(syms, a + c)}` : ''} (double-click to write it)`;
          td.ondblclick = () => edit(a + c);
        }
        tr.append(td);
        ascii.push(bytes[i] >= 32 && bytes[i] < 127 ? String.fromCharCode(bytes[i]) : '.');
      }
      tr.append(h('td', { class: 'small' }, ascii.join('')));
      grid.append(tr);
    }
    status.textContent = `${hex(base)}..${hex(base + bytes.length - 1)}${reg ? ` in ${reg.name} (${reg.kind})` : ' (in no region the part file names)'}`;
  };

  const read = async () => {
    try {
      base = (await resolve(addr.value)) & ~3;
      addr.value = hex(base);
      status.textContent = 'reading...';
      const r = await session.run('read', [hex(base), String(n())]);
      if (!r.ok) {
        status.textContent = errText(r);
        return;
      }
      bytes = Uint8Array.from(r.result.hex.match(/../g).map(x => parseInt(x, 16)));
      if (!rs) {
        rs = regions(await partMap(session, partName(r)));
        fillRegions();
      }
      draw();
    } catch (e) {
      status.textContent = e.message;
    }
  };

  // one word, through poke: debug and up, RAM unless the box says otherwise
  const edit = async a => {
    const ok = session.allows('poke');
    if (!ok.ok) {
      status.textContent = `writing memory ${ok.why}`;
      return;
    }
    const reg = regionOf(rs, a);
    if (!allowRom.checked && (!reg || reg.kind !== 'ram')) {
      status.textContent = `${hex(a)} isn't RAM (${reg ? reg.kind : 'no region'}): tick 'not only RAM' to write it`;
      return;
    }
    const v = prompt(`write the word at ${hex(a)} (poke)`, hex(word(bytes, a - base)));
    if (v === null) return;
    const r = await session.run('poke', [hex(a), v.trim()]);
    status.textContent = r.ok ? `poked ${hex(a)}` : errText(r);
    await read();
  };

  const startLive = async () => {
    if (!bytes) await read();
    if (!bytes) return;
    live = true;
    liveBtn.textContent = 'Stop live';
    const words = Math.min(bytes.length / 4, LIVE_WORDS);
    const addrs = Array.from({ length: words }, (_, i) => hex(base + i * 4));
    status.textContent = `live: ${words} words by watch${words < bytes.length / 4 ? ` (the first ${LIVE_WORDS}; the probe's script holds no more)` : ''}`;
    const r = await session.run('watch', [...addrs, '--seconds', '3600', '--every-us', '20000'], {
      onEvent: ev => {
        if (ev.kind !== 'sample' || !ev.values) return;
        const changed = new Set();
        ev.values.forEach((v, k) => {
          const w = parseInt(v, 16) >>> 0;
          for (let j = 0; j < 4; j++) {
            const b = (w >>> (8 * j)) & 0xff;
            if (bytes[k * 4 + j] !== b) changed.add(k * 4 + j);
            bytes[k * 4 + j] = b;
          }
        });
        draw(changed);
        status.textContent = `live at ${ev.t_s.toFixed(3)} s (the probe's time): ${changed.size} byte(s) changed`;
      },
    });
    live = false;
    liveBtn.textContent = 'Live';
    if (!r.ok) status.textContent = errText(r);
  };

  liveBtn.onclick = () => (live ? session.cancel() : startLive());
  addr.onkeydown = e => { if (e.key === 'Enter') read(); };
  region.onchange = () => { if (region.value) { addr.value = hex(Number(region.value)); read(); } };
  const page = d => { addr.value = hex(base + d * n()); read(); };
  el.append(
    h('h2', {}, 'Memory'),
    h('div', { class: 'row' }, 'address or symbol', addr, len, h('button', { onclick: read }, 'Read'),
      h('button', { onclick: () => page(-1) }, '<'), h('button', { onclick: () => page(1) }, '>'), region, liveBtn,
      h('label', { class: 'small' }, allowRom, ' not only RAM')),
    status, grid,
    h('p', { class: 'small' }, 'Reads are `dory read` (with the part file\'s [reads] setup). Live is `watch` over the words shown: the core keeps running, and only changes come back. Double-click a word to write it (`poke`, level debug and up).'));
  return {
    hidden: () => { if (live) session.cancel(); },
    // for serve.py's bench check (test.js): the view's own read and live mode, driven by a script
    test: {
      read: async (a, bytesWanted) => { addr.value = hex(a); len.value = String(bytesWanted); await read(); return bytes && Uint8Array.from(bytes); },
      live: () => { startLive(); },
      status: () => status.textContent,
      changedCells: () => grid.querySelectorAll('td.changed').length,
      stop: () => session.cancel(),
    },
  };
}
