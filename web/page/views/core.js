// Core (docs/152 §152.3 item 5): registers, why it stopped (DFSR, breakpoints), the fault registers in words
// (`faults --now`), the stacked frame when the core sits in a handler, and the code around the pc (dulse's
// disassembler when its module is in, else the halfwords). Run control: halt, step, go, reset.
import { h, hex, errText, cmdButton } from '../ui.js';
import { readBytes, word } from '../target.js';
import { pickedSymbols, symbolAt } from '../elf.js';
import { loadDulse } from '../dulse-hook.js';

const ORDER = ['r0', 'r1', 'r2', 'r3', 'r4', 'r5', 'r6', 'r7', 'r8', 'r9', 'r10', 'r11', 'r12', 'sp', 'lr', 'pc', 'xpsr', 'msp', 'psp', 'control:faultmask:basepri:primask'];

export function mount(el, { session, files }) {
  const status = h('div', { class: 'small' });
  const regsEl = h('table', { class: 'grid mono' });
  const whyEl = h('div', { class: 'mono' });
  const faultEl = h('div', { class: 'mono' });
  const frameEl = h('div', { class: 'mono' });
  const codeEl = h('div', { class: 'mono out', style: 'max-height: 22em' });
  let syms = null;

  const refresh = async () => {
    status.textContent = 'reading...';
    syms = await pickedSymbols(files);
    const w = await session.run('why', {});
    if (!w.ok) { status.textContent = errText(w); return; }
    const halted = (w.result.state || []).includes('halted');
    whyEl.textContent = `state: ${(w.result.state || []).join(', ')}; DFSR ${w.result.dfsr} ${(w.result.dfsr_bits || []).join(' ')}` +
      `${w.result.pc ? `; pc ${w.result.pc}${syms ? ` ${symbolAt(syms, parseInt(w.result.pc, 16))}` : ''}` : ''}` +
      `; breakpoints ${(w.result.breakpoints || []).length}, watchpoints ${(w.result.watchpoints || []).length}`;
    const r = await session.run('regs', {});
    regsEl.innerHTML = '';
    if (r.ok) {
      const g = r.result.regs;
      const names = ORDER.filter(n => n in g).concat(Object.keys(g).filter(n => !ORDER.includes(n)));
      for (let i = 0; i < names.length; i += 4) {
        regsEl.append(h('tr', {}, ...names.slice(i, i + 4).flatMap(n => [h('th', {}, n), h('td', { title: syms ? symbolAt(syms, parseInt(g[n], 16)) : '' }, g[n])])));
      }
      if (r.result.was_running) status.textContent = 'registers: the core was running, halted for the read and resumed';
    } else {
      status.textContent = errText(r);
    }
    const f = await session.run('faults', { now: true });
    faultEl.textContent = f.ok
      ? `CFSR ${f.result.cfsr} ${(f.result.cfsr_bits || []).join(' ') || '(clear)'}   HFSR ${f.result.hfsr} ${(f.result.hfsr_bits || []).join(' ')}` +
        `${f.result.mmfar ? `   MMFAR ${f.result.mmfar}` : ''}${f.result.bfar ? `   BFAR ${f.result.bfar}` : ''}`
      : errText(f);
    frameEl.textContent = '';
    if (r.ok) {
      const g = r.result.regs;
      const ipsr = parseInt(g.xpsr, 16) & 0x1ff;
      if (ipsr) {
        // in a handler: the frame the exception stacked, at the sp it was taken on (LR's EXC_RETURN says which)
        const lr = parseInt(g.lr, 16) >>> 0;
        const sp = (lr & 0xfffffff0) === 0xfffffff0 && (lr & 4) ? parseInt(g.psp, 16) : parseInt(g.sp, 16);
        try {
          const b = await readBytes(session, sp >>> 0, 32);
          const n = ['r0', 'r1', 'r2', 'r3', 'r12', 'lr', 'pc', 'xpsr'];
          frameEl.textContent = `exception ${ipsr} (IPSR); stacked at ${hex(sp)}: ` + n.map((x, i) => `${x} ${hex(word(b, i * 4))}`).join(' ') +
            (syms ? `  (pc ${symbolAt(syms, word(b, 24))})` : '');
        } catch (e) {
          frameEl.textContent = `exception ${ipsr}: the stacked frame didn't read (${e.message})`;
        }
      }
      await code(parseInt(g.pc, 16) >>> 0, halted);
    }
    if (!status.textContent.startsWith('registers')) status.textContent = '';
  };

  const code = async pc => {
    codeEl.textContent = '';
    const at = (pc - 16) & ~1;
    let b;
    try {
      b = await readBytes(session, at & ~3, 64);
    } catch (e) {
      codeEl.textContent = `code at the pc: ${e.message}`;
      return;
    }
    try {
      const d = await loadDulse();
      for (const ins of await d.disasm('thumb', b, at & ~3)) {
        const where = ins.where || (syms ? symbolAt(syms, ins.addr) : '');
        codeEl.append(h('div', { class: ins.addr === pc ? 'changed' : ins.ok ? '' : 'small' }, `${hex(ins.addr)}  ${ins.text}${where ? `   <${where}>` : ''}`));
      }
      codeEl.append(h('div', { class: 'small' }, `dulse ${d.version}`));
    } catch (e) {
      // the placeholder: the halfwords, as they'd go to a disassembler
      for (let i = 0; i < b.length; i += 2) {
        const a = (at & ~3) + i;
        codeEl.append(h('div', { class: a === pc ? 'changed' : '' }, `${hex(a)}  ${(b[i] | (b[i + 1] << 8)).toString(16).padStart(4, '0')}${a === pc ? '   <- pc' : ''}${syms && symbolAt(syms, a) && !symbolAt(syms, a).includes('+') ? `   <${symbolAt(syms, a)}>` : ''}`));
      }
      codeEl.append(h('div', { class: 'small placeholder' }, e.message));
    }
  };

  const act = (label, command, args) => cmdButton(session, label, command, async () => {
    const r = await session.run(command, args);
    status.textContent = r.ok ? `${command}: done` : errText(r);
    await refresh();
  });
  el.append(h('h2', {}, 'Core'),
    h('div', { class: 'row' }, h('button', { onclick: refresh }, 'Refresh'), act('halt', 'halt', {}), act('step', 'step', {}), act('go', 'go', {}),
      act('reset, halted', 'reset', { halt: true }), act('reset', 'reset', {})),
    status, whyEl, regsEl, h('h3', {}, 'Faults'), faultEl, frameEl, h('h3', {}, 'Code at the pc'), codeEl);
  return {
    shown: () => { if (session.facts && !regsEl.children.length) refresh(); },
    test: { refresh: async () => { await refresh(); return { why: whyEl.textContent, regs: regsEl.innerText, faults: faultEl.textContent, frame: frameEl.textContent, code: codeEl.innerText.split(/\n/).slice(0, 3), status: status.textContent }; } },
  };
}
