// Peripheral registers (docs/152 §152.3 item 4): from the part's built-in ST SVD (svd/README.md) or one picked on
// the Files tab, each register's fields by name. Read by `read` over runs of registers (a register whose read
// changes something is left out unless asked), live by `watch` while the core runs.
import { h, hex, errText } from '../ui.js';
import { readBytes, partName, word } from '../target.js';
import { BUILTIN, loadBuiltin, parse, fieldValue, readChanges } from '../svd.js';

const LIVE_WORDS = 64;

export function mount(el, { session, files }) {
  let svd = null, per = null, values = new Map(), live = false, part = null;
  const src = h('select', {}, h('option', { value: '' }, '(the part\'s, after a read)'));
  const filter = h('input', { type: 'text', placeholder: 'filter: GPIOA, RCC, USART...', size: 24 });
  const list = h('select', { size: 18, style: 'min-width: 14em' });
  const status = h('div', { class: 'small' });
  const table = h('div', {});
  const liveBtn = h('button', {}, 'Live');

  const fillSources = () => {
    src.innerHTML = '';
    for (const [p, n] of Object.entries(BUILTIN)) src.append(h('option', { value: `builtin:${n}`, selected: p === part }, `${n} (built in, ST DFP, Apache-2.0)`));
    for (const [name] of files.have) if (/\.svd$/i.test(name)) src.append(h('option', { value: `file:${name}` }, `${name} (picked)`));
  };

  const load = async () => {
    status.textContent = 'loading the SVD...';
    try {
      const v = src.value;
      if (v.startsWith('builtin:')) svd = await loadBuiltin(v.slice(8));
      else {
        const b = session.t.files && session.t.files.get(v.slice(5));
        svd = parse(new TextDecoder().decode(b));
      }
      status.textContent = `${svd.name} (SVD version ${svd.version}): ${svd.peripherals.length} peripherals`;
      fillList();
    } catch (e) {
      status.textContent = `SVD: ${e.message}`;
    }
  };

  const fillList = () => {
    list.innerHTML = '';
    const f = filter.value.trim().toUpperCase();
    for (const p of svd.peripherals) {
      if (f && !p.name.includes(f) && !p.group.toUpperCase().includes(f)) continue;
      list.append(h('option', { value: p.name }, `${p.name}  ${hex(p.base)}`));
    }
  };

  // which part: from any answer that picked one (peek of the DBGMCU, which every Cortex-M part file reads)
  const findPart = async () => {
    const r = await session.run('peek', ['0xe0042000']);
    part = partName(r);
    fillSources();
    if (part && BUILTIN[part]) await load();
    else status.textContent = part ? `no built-in SVD for ${part}: pick one on the Files tab` : `no part picked (${errText(r) || 'not a part dory knows'}): pick an SVD on the Files tab`;
  };

  const draw = (changed = new Set()) => {
    table.innerHTML = '';
    if (!per) return;
    const t = h('table', { class: 'grid mono' });
    t.append(h('tr', {}, h('th', {}, 'register'), h('th', {}, 'address'), h('th', {}, 'value'), h('th', {}, 'fields')));
    for (const r of per.registers) {
      const why = readChanges(per, r);
      const v = values.get(r.addr);
      const fl = h('div', { class: 'small' });
      if (v !== undefined) {
        fl.textContent = r.fields.map(f => {
          const x = fieldValue(f, v);
          const e = f.enums[x];
          return `${f.name}=${f.width > 1 ? `0x${x.toString(16)}` : x}${e ? `(${e})` : ''}`;
        }).join('  ');
      }
      const val = v !== undefined ? hex(v) : why ? h('button', { title: `not read with the rest: ${why}`, onclick: async () => {
        const r2 = await session.run('peek', [hex(r.addr)]);
        if (r2.ok) { values.set(r.addr, parseInt(r2.result.value, 16) >>> 0); draw(); } else status.textContent = errText(r2);
      } }, `read (${why})`) : '';
      const tr = h('tr', { class: changed.has(r.addr) ? 'changed' : '', title: r.description }, h('td', {}, r.name), h('td', {}, hex(r.addr)), h('td', {}, val), h('td', {}, fl));
      t.append(tr);
    }
    table.append(t);
  };

  // runs of registers next to each other that are safe to read, each one `read`
  const runs = () => {
    const out = [];
    for (const r of per.registers) {
      if (readChanges(per, r) || r.size !== 32) continue;
      const last = out[out.length - 1];
      if (last && r.addr === last.addr + last.n) last.n += 4;
      else if (!last || r.addr > last.addr + last.n - 4) out.push({ addr: r.addr, n: 4 });
    }
    return out;
  };

  const readAll = async () => {
    if (!per) return;
    status.textContent = `reading ${per.name}...`;
    values = new Map();
    try {
      for (const run of runs()) {
        const b = await readBytes(session, run.addr, run.n);
        for (let i = 0; i < run.n; i += 4) values.set(run.addr + i, word(b, i));
      }
      status.textContent = `${per.name} at ${hex(per.base)}${per.derivedFrom ? ` (as ${per.derivedFrom})` : ''}: read`;
    } catch (e) {
      status.textContent = `${per.name}: ${e.message}`;
    }
    draw();
  };

  const startLive = async () => {
    if (!per) return;
    const addrs = per.registers.filter(r => !readChanges(per, r) && r.size === 32).slice(0, LIVE_WORDS).map(r => r.addr);
    live = true;
    liveBtn.textContent = 'Stop live';
    status.textContent = `live: ${addrs.length} registers by watch, the core running`;
    const r = await session.run('watch', [...addrs.map(a => hex(a)), '--seconds', '3600', '--every-us', '20000'], {
      onEvent: ev => {
        if (ev.kind !== 'sample' || !ev.values) return;
        const changed = new Set();
        ev.values.forEach((v, k) => {
          const w = parseInt(v, 16) >>> 0;
          if (values.get(addrs[k]) !== w) changed.add(addrs[k]);
          values.set(addrs[k], w);
        });
        draw(changed);
        status.textContent = `live at ${ev.t_s.toFixed(3)} s (the probe's time): ${changed.size} changed`;
      },
    });
    live = false;
    liveBtn.textContent = 'Live';
    if (!r.ok) status.textContent = errText(r);
  };

  src.onchange = load;
  filter.oninput = () => svd && fillList();
  list.onchange = () => {
    if (live) session.cancel();
    per = svd.peripherals.find(p => p.name === list.value);
    values = new Map();
    draw();
    readAll();
  };
  liveBtn.onclick = () => (live ? session.cancel() : startLive());
  files.onChange(() => fillSources());
  fillSources();
  el.append(h('h2', {}, 'Registers'),
    h('div', { class: 'row' }, src, h('button', { onclick: findPart }, 'Find the part'), filter, h('button', { onclick: readAll }, 'Read'), liveBtn),
    status, h('div', { class: 'row', style: 'align-items: flex-start' }, list, table),
    h('p', { class: 'small' }, 'Reads are `dory read` over runs of registers; a register whose read changes it (a data register, a FIFO) is left out and gets its own button. Live is `watch`: no halt.'));
  return {
    // for serve.py's bench check (test.js): find the part, open one peripheral, its values by register name
    test: {
      open: async name => {
        await findPart();
        per = svd && svd.peripherals.find(p => p.name === name);
        if (!per) return { error: status.textContent };
        await readAll();
        return { svd: svd.name, regs: per.registers.map(r => ({ name: r.name, addr: r.addr, value: values.get(r.addr) ?? null, skipped: readChanges(per, r) || null })), status: status.textContent };
      },
    },
    shown: () => { if (!svd && session.facts) findPart(); },
    hidden: () => { if (live) session.cancel(); },
  };
}
