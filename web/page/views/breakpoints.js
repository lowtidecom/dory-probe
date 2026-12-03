// Breakpoints and watchpoints (docs/152 §152.3 item 6): the session's, from `why`, set by address or symbol,
// cleared, with halt, step, go and 'go until it stops' (`cont`). They stay set across requests: it's a session.
import { h, hex, parseNum, errText, cmdButton } from '../ui.js';
import { pickedSymbols, symbolAt } from '../elf.js';

export function mount(el, { session, files }) {
  const status = h('div', { class: 'small' });
  const list = h('table', { class: 'grid mono' });
  const bpAt = h('input', { type: 'text', placeholder: '0x08000100 or main', size: 22 });
  const wpAt = h('input', { type: 'text', placeholder: '0x20000000 or a variable', size: 22 });
  const wpSize = h('select', {}, ...[1, 2, 4].map(n => h('option', { value: n, selected: n === 4 }, `${n} byte${n > 1 ? 's' : ''}`)));
  const wpKind = h('select', {}, h('option', { value: 'write' }, 'write'), h('option', { value: 'read' }, 'read'), h('option', { value: 'rw' }, 'read or write'));
  let syms = null, bps = [], wps = [];

  const resolve = async s => {
    const v = parseNum(s);
    if (!Number.isNaN(v)) return v;
    syms = await pickedSymbols(files);
    const f = syms && syms.find(x => x.name === s.trim());
    if (!f) throw new Error(`${s}: not an address${syms ? ' nor a symbol in the ELF' : ' (pick the ELF on the Files tab for symbols)'}`);
    return f.addr;
  };

  const refresh = async () => {
    syms = await pickedSymbols(files);
    const w = await session.run('why', {});
    list.innerHTML = '';
    if (!w.ok) { status.textContent = errText(w); return; }
    bps = (w.result.breakpoints || []).map(b => (typeof b === 'string' ? b : b.addr));
    wps = w.result.watchpoints || [];
    list.append(h('tr', {}, h('th', {}, 'kind'), h('th', {}, 'address'), h('th', {}, 'symbol'), h('th', {}, '')));
    for (const a of bps) {
      list.append(h('tr', {}, h('td', {}, 'breakpoint'), h('td', {}, a), h('td', {}, syms ? symbolAt(syms, parseInt(a, 16)) : ''),
        h('td', {}, cmdButton(session, 'remove', 'bp', () => removeBp(a)))));
    }
    for (const x of wps) {
      const a = typeof x === 'string' ? x : x.addr;
      list.append(h('tr', {}, h('td', {}, `watchpoint${x.access ? ` (${x.access}, ${x.size} B)` : ''}`), h('td', {}, a), h('td', {}, syms ? symbolAt(syms, parseInt(a, 16)) : ''), h('td', {})));
    }
    status.textContent = `${(w.result.state || []).join(', ')}${w.result.pc ? ` at ${w.result.pc}${syms ? ` ${symbolAt(syms, parseInt(w.result.pc, 16))}` : ''}` : ''}; DFSR ${w.result.dfsr} ${(w.result.dfsr_bits || []).join(' ')}`;
  };

  // `bp` clears them all or adds: one is removed by clearing and setting the others again
  const removeBp = async a => {
    const keep = bps.filter(x => x !== a);
    let r = await session.run('bp', { clear: true });
    if (r.ok && keep.length) r = await session.run('bp', keep);
    if (!r.ok) status.textContent = errText(r);
    await refresh();
  };

  const run = (command, args) => async () => {
    try {
      const r = await session.run(command, typeof args === 'function' ? await args() : args);
      if (!r.ok) status.textContent = errText(r);
      else if (command === 'cont') status.textContent = `cont: ${r.exit === 3 ? 'still running' : 'stopped'}`;
    } catch (e) {
      status.textContent = e.message;
    }
    await refresh();
  };

  el.append(h('h2', {}, 'Breakpoints'),
    h('div', { class: 'row' }, h('button', { onclick: refresh }, 'Refresh'),
      cmdButton(session, 'halt', 'halt', run('halt', {})), cmdButton(session, 'step', 'step', run('step', {})),
      cmdButton(session, 'go', 'go', run('go', {})), cmdButton(session, 'go until it stops (5 s)', 'cont', run('cont', { seconds: 5 }))),
    h('div', { class: 'row' }, 'breakpoint at', bpAt, cmdButton(session, 'set', 'bp', run('bp', async () => [hex(await resolve(bpAt.value))])),
      cmdButton(session, 'clear all', 'bp', run('bp', { clear: true }))),
    h('div', { class: 'row' }, 'watchpoint on', wpAt, wpSize, wpKind,
      cmdButton(session, 'set', 'wp', run('wp', async () => ({ addr: [hex(await resolve(wpAt.value))], size: wpSize.value, [wpKind.value]: true }))),
      cmdButton(session, 'clear all', 'wp', run('wp', { clear: true }))),
    status, list);
  return { shown: () => { if (session.facts) refresh(); } };
}
