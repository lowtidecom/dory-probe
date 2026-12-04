// Flash programmer (docs/152 §152.3 items 1 and 2). Pick an image (ELF, HEX or BIN), see `dory flash plan`'s
// answer as a sector map (skipped: already there; erased; programmed), the routine and why, the plan's hash. Then
// `dory flash --commit HASH` writes exactly that plan, with each sector's erase, program and verify as it happens.
// `dulsec check` from dulse's wasm module runs on the image first, when the module is in the page.
//
// Writes need what the native dory needs (debug, from the command table, refused by the probe's lock otherwise).
// Option bytes are shown read-only, decoded by the part file (`dory check`'s survey); writing them stays with the
// native dory, and RDP level 2 never appears here.
import { h, hex, parseNum, errText, cmdButton } from '../ui.js';
import { partMap, regions, partName } from '../target.js';
import { toFlashImage } from '../image.js';
import { loadDulse } from '../dulse-hook.js';

const COLOURS = { skip: '#d9ead3', erase: '#f4cccc', program: '#fff2cc', 'erase+program': '#f9cb9c' };

export function mount(el, { session, files }) {
  const pick = h('input', { type: 'file', accept: '.bin,.elf,.axf,.out,.hex,.ihex' });
  const source = h('select', {}, h('option', { value: '' }, '(an image from the Files tab)'));
  const at = h('input', { type: 'text', value: '0x08000000', size: 12, title: 'where a .bin goes (an ELF or HEX says its own)' });
  const vdd = h('input', { type: 'text', size: 6, placeholder: 'mV', title: 'the board\'s supply, which picks the routine (default: the part file\'s supply_mv)' });
  const status = h('div', { class: 'small' });
  const imgInfo = h('div', { class: 'small' });
  const checkEl = h('div', { class: 'small' });
  const planEl = h('div', {});
  const map = h('div', { class: 'secmap' });
  const progress = h('progress', { max: 1, value: 0, style: 'width: 30em', hidden: true });
  const reportEl = h('div', { class: 'mono small' });
  const obEl = h('div', {});
  let image = null, plan = null, fileName = null, part = null, flashRegs = null;

  const fill = () => {
    const keep = source.value;
    source.innerHTML = '';
    source.append(h('option', { value: '' }, '(an image from the Files tab)'));
    for (const [n] of files.have) if (/\.(bin|elf|axf|out|hex|ihex)$/i.test(n) && !n.endsWith('.flash.bin')) source.append(h('option', { value: n, selected: n === keep }, n));
  };

  const learnPart = async () => {
    if (flashRegs) return;
    const r = await session.run('peek', ['0xe0042000']);
    part = partName(r);
    const pf = await partMap(session, part);
    flashRegs = regions(pf).filter(x => x.kind === 'flash');
    if (flashRegs.length) at.value = hex(flashRegs[0].base);
  };

  // the image as `dory flash` takes it: a .bin under its own name, the address beside it
  const prepare = async () => {
    plan = null;
    planEl.innerHTML = '';
    map.innerHTML = '';
    reportEl.textContent = '';
    const name = source.value;
    if (!name) return;
    await learnPart();
    const raw = session.t.files && session.t.files.get(name);
    if (!raw) { status.textContent = `${name}: not in this page's files`; return; }
    try {
      const im = toFlashImage(name, raw, flashRegs || [], parseNum(at.value));
      fileName = /\.bin$/i.test(name) ? name : `${name}.flash.bin`;
      if (fileName !== name) await session.t.putFile(fileName, im.bytes);
      image = im;
      at.value = hex(im.addr);
      imgInfo.textContent = `${name}: ${im.bytes.length} bytes at ${hex(im.addr)} (${im.from})` +
        (im.left_out.length ? `; not in flash, left out: ${im.left_out.map(x => `${x.size} B at ${hex(x.addr)}`).join(', ')}` : '');
      await dulseCheck(name, raw);
      await doPlan();
    } catch (e) {
      status.textContent = e.message;
    }
  };

  const dulseCheck = async (name, raw) => {
    checkEl.textContent = 'dulsec check: loading dulse...';
    try {
      const d = await loadDulse();
      const r = await d.check(raw, { part, name });
      checkEl.textContent = `dulsec check (dulse ${d.version}): ${r.ok ? 'no errors' : `${r.findings.length} finding(s)`}`;
      for (const f of r.findings || []) checkEl.append(h('div', { class: 'fail' }, typeof f === 'string' ? f : JSON.stringify(f)));
    } catch (e) {
      checkEl.textContent = `dulsec check: not run. ${e.message}`;
    }
  };

  const args = extra => {
    const a = { file: fileName, addr: hex(image.addr), ...extra };
    if (vdd.value.trim()) a.vdd = vdd.value.trim();
    return a;
  };

  const doPlan = async () => {
    if (!image) return;
    status.textContent = 'planning (reads the sectors it would touch; nothing written, the core left running)...';
    const r = await session.run('flash plan', args());
    if (!r.ok) { status.textContent = errText(r); return; }
    plan = r.result.plan;
    status.textContent = '';
    planEl.innerHTML = '';
    planEl.append(
      h('div', {}, `plan ${plan.hash}: ${plan.bytes} bytes at ${plan.addr} on ${plan.part}${plan.size_kb ? ` (${plan.size_kb} KB of flash)` : ''}; ${plan.erase} sector(s) to erase, ${plan.program_bytes} bytes to program`),
      h('div', { class: 'small' }, `routine ${plan.routine_why}`),
      h('div', { class: 'small' }, `image sha256 ${plan.image_sha256}`));
    drawMap();
  };

  const drawMap = (state = {}) => {
    map.innerHTML = '';
    for (const s of plan.sectors) {
      const st = state[s.addr];
      const box = h('div', { class: 'sector', style: `background: ${COLOURS[s.action] || '#eee'}; flex: ${Math.max(1, Math.log2(s.size / 1024))}`, title: `${s.addr}: ${s.size / 1024} KB, ${s.action}${s.blank_pages ? `, ${s.blank_pages} blank pages left out` : ''}; CRC now ${s.crc_now}` },
        h('div', {}, s.addr), h('div', {}, `${s.size / 1024} KB`), h('div', { class: 'act' }, st || s.action));
      map.append(box);
    }
    map.append(h('div', { class: 'small legend' }, 'skip: already there; erase+program; program: blank already; the colours follow'));
  };

  const write = async () => {
    if (!plan) return;
    const state = {};
    let steps = 0, done = 0;
    const total = plan.erase + Math.ceil(plan.program_bytes / 16384) + plan.sectors.filter(s => s.action !== 'skip').length;
    progress.hidden = false;
    progress.max = Math.max(1, total);
    progress.value = 0;
    status.textContent = `writing plan ${plan.hash}...`;
    const r = await session.run('flash', args({ commit: plan.hash }), {
      onEvent: ev => {
        if (ev.kind !== 'flash') return;
        steps++;
        done = Math.min(steps, total);
        progress.value = done;
        const sec = plan.sectors.find(s => parseInt(s.addr, 16) <= parseInt(ev.addr, 16) && parseInt(ev.addr, 16) < parseInt(s.addr, 16) + s.size);
        if (sec) state[sec.addr] = ev.phase === 'verify' ? 'verifying' : ev.phase === 'erase' ? 'erasing' : 'programming';
        drawMap(state);
        status.textContent = `${ev.phase} ${ev.addr}${ev.of ? ` (${ev.done + 1} of ${ev.of})` : ''}`;
      },
    });
    progress.value = progress.max;
    if (!r.ok) {
      status.textContent = errText(r);
      return;
    }
    const rep = r.result.report;
    const was = plan;
    // the plan again: every sector should now be a skip
    await doPlan();
    const left = plan ? plan.sectors.filter(s => s.action !== 'skip').length : null;
    status.textContent = `written and verified: plan ${rep.hash}; planned again, ${left === 0 ? 'nothing left to write' : `${left} sector(s) still differ`}`;
    if (was) for (const s of was.sectors) state[s.addr] = s.action === 'skip' ? 'same' : 'written';
    reportEl.textContent = `${rep.bytes_written} bytes written; read ${rep.read_s.toFixed(2)} s, erase ${rep.erase_s.toFixed(2)} s, program ${rep.program_s.toFixed(2)} s, verify ${rep.verify_s.toFixed(2)} s; ` +
      `programmed ${rep.sectors_programmed.length}, program only ${rep.sectors_program_only.length}, erase only ${rep.sectors_erase_only.length}, the same ${rep.sectors_same.length}`;
  };

  const verify = async () => {
    if (!image) return;
    const r = await session.run('flash verify', { file: fileName, addr: hex(image.addr) });
    status.textContent = r.ok ? (r.result.same ? `verified: the flash at ${hex(image.addr)} is the image` : `${r.result.bytes_differ} bytes differ`) : errText(r);
  };

  const optionBytes = async () => {
    obEl.textContent = 'reading (dory check: the part file\'s survey)...';
    const r = await session.run('check', {});
    obEl.innerHTML = '';
    if (!r.ok || !r.result.part_reads) { obEl.textContent = r.ok ? 'no survey reads in this part file' : errText(r); return; }
    const t = h('table', { class: 'grid mono' });
    for (const reg of r.result.part_reads) {
      t.append(h('tr', {}, h('th', {}, reg.name), h('td', {}, reg.addr), h('td', {}, reg.word),
        h('td', {}, reg.fields.map(f => `${f.field}=${f.value}${f.meaning ? ` (${f.meaning})` : ''}`).join('; '))));
    }
    obEl.append(t, h('p', { class: 'small' }, 'Read only. Writing option bytes (RDP level 1, write protection, BOR) stays with the native dory at level full, and RDP level 2 is never offered here.'));
  };

  pick.onchange = async e => {
    for (const f of e.target.files) {
      const n = await files.add(f);
      fill();
      source.value = n;
    }
    e.target.value = '';
    prepare();
  };
  source.onchange = prepare;
  at.onchange = () => { if (source.value && /\.bin$/i.test(source.value)) prepare(); };
  files.onChange(fill);
  fill();
  el.append(h('h2', {}, 'Flash'),
    h('div', { class: 'row' }, 'image', source, pick, 'at (a .bin)', at, 'supply', vdd, h('button', { onclick: prepare }, 'Plan again')),
    imgInfo, checkEl, planEl, map,
    h('div', { class: 'row' }, cmdButton(session, 'Write this plan', 'flash', write, 'dory flash FILE ADDR --commit HASH: only this plan, else nothing is written'),
      cmdButton(session, 'Verify', 'flash verify', verify), progress),
    status, reportEl,
    h('h3', {}, 'Option bytes'), h('div', { class: 'row' }, cmdButton(session, 'Read', 'check', optionBytes)), obEl);
  return {
    test: {
      prepare: async (name, addr) => { fill(); source.value = name; if (addr) { await learnPart(); at.value = addr; } await prepare(); return { plan, info: imgInfo.textContent, check: checkEl.textContent, status: status.textContent }; },
      write: async () => { await write(); return { status: status.textContent, report: reportEl.textContent, plan }; },
      verify: async () => { await verify(); return status.textContent; },
      optionBytes: async () => { await optionBytes(); return obEl.innerText; },
    },
  };
}
