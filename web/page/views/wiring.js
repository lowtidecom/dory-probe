// Wiring (docs/152 §152.3 item 11): `dory doctor` and `dory pins find` drawn as the target's debug header with
// Dory's wires on it. Each Pico pin shows what doctor's pad pass saw (held high, held low, floating); each wire goes
// where `pins find` found the signal, so a swapped or moved wire is drawn where it really is, beside where Dory's
// map wants it. The header is the 10-pin Cortex Debug one (Arm's, 0.05"); docs/150's netlists would name a board's
// own later.
import { h, errText, cmdButton } from '../ui.js';

// Dory's map (doctor.rs DEFAULT_MAP, plus NRST and the UART tap): GP -> signal
const DORY = [
  { gp: 1, sig: 'nRESET' },
  { gp: 2, sig: 'SWCLK/TCK' },
  { gp: 3, sig: 'SWDIO/TMS' },
  { gp: 6, sig: 'TDI' },
  { gp: 7, sig: 'TDO/SWO' },
  { gp: 8, sig: '(spare)' },
  { gp: 9, sig: '(spare)' },
];
// the 10-pin Cortex Debug header: pin -> signal (odd pins left column)
const HEADER = [
  [1, 'VTref'], [2, 'SWDIO/TMS'], [3, 'GND'], [4, 'SWCLK/TCK'], [5, 'GND'],
  [6, 'TDO/SWO'], [7, 'KEY'], [8, 'TDI'], [9, 'GNDDetect'], [10, 'nRESET'],
];
const STATE = { HeldHigh: ['held high', '#2a7'], HeldLow: ['held low', '#c62'], Floating: ['floating', '#999'] };
const NS = 'http://www.w3.org/2000/svg';
const svg = (tag, a = {}, text) => {
  const e = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(a)) e.setAttribute(k, v);
  if (text !== undefined) e.textContent = text;
  return e;
};

export function mount(el, { session }) {
  const status = h('div', { class: 'small' });
  const pinsIn = h('input', { type: 'text', value: '2,3,6,7', size: 14, title: 'the Pico pins wired to the target\'s unknown pins' });
  const drawing = h('div', {});
  const notes = h('div', { class: 'mono small' });
  let pinState = new Map(), found = null, swd = null, swapped = false;

  const draw = () => {
    const W = 640, H = 330, xL = 150, xR = 470, y0 = 40, dy = 38;
    const s = svg('svg', { viewBox: `0 0 ${W} ${H}`, width: W, height: H, class: 'wiring' });
    s.append(svg('text', { x: xL - 60, y: 20, class: 'hd' }, 'Dory (Pico pins)'), svg('text', { x: xR - 20, y: 20, class: 'hd' }, 'target: 10-pin Cortex Debug'));
    const yOfGp = new Map();
    DORY.forEach((p, i) => {
      const y = y0 + i * dy;
      yOfGp.set(p.gp, y);
      const st = STATE[pinState.get(p.gp)] || ['not seen', '#ccc'];
      s.append(svg('rect', { x: xL - 110, y: y - 13, width: 110, height: 26, rx: 4, fill: '#f6f7f9', stroke: '#bbb' }));
      s.append(svg('text', { x: xL - 104, y: y + 4 }, `GP${p.gp} ${p.sig}`));
      s.append(svg('circle', { cx: xL, cy: y, r: 6, fill: st[1] }));
      s.append(svg('text', { x: xL + 10, y: y - 8, class: 'small' }, st[0]));
    });
    const yOfPin = new Map();
    HEADER.forEach(([n, sig], i) => {
      const col = (n - 1) % 2, row = Math.floor((n - 1) / 2);
      const x = xR + col * 24, y = y0 + row * dy * 1.3;
      yOfPin.set(n, [x, y]);
      s.append(svg('rect', { x: x - 9, y: y - 9, width: 18, height: 18, fill: '#fff', stroke: '#555' }));
      s.append(svg('text', { x: x - 4, y: y + 4, class: 'small' }, String(n)));
      s.append(svg('text', { x: col ? x + 16 : x - 16, y: y + 4, class: 'small', 'text-anchor': col ? 'start' : 'end' }, sig));
    });
    // the wires: where pins find (or doctor's SWD check) says each signal is
    const pin = { 'SWDIO/TMS': 2, 'SWCLK/TCK': 4, 'TDO/SWO': 6, 'TDI': 8, 'nRESET': 10 };
    const wires = [];
    if (found) {
      for (const w of found.swd || []) wires.push([w.swclk, 'SWCLK/TCK'], [w.swdio, 'SWDIO/TMS']);
      for (const j of found.jtag || []) {
        if (!(found.swd || []).length) wires.push([j.tck, 'SWCLK/TCK'], [j.tms, 'SWDIO/TMS']);
        wires.push([j.tdi, 'TDI'], [j.tdo, 'TDO/SWO']);
      }
    } else if (swd) {
      wires.push(swapped ? [3, 'SWCLK/TCK'] : [2, 'SWCLK/TCK'], swapped ? [2, 'SWDIO/TMS'] : [3, 'SWDIO/TMS']);
    }
    const seen = new Set();
    for (const [gp, sig] of wires) {
      const k = `${gp}-${sig}`;
      if (seen.has(k) || !yOfGp.has(gp)) continue;
      seen.add(k);
      const [x2, y2] = yOfPin.get(pin[sig]);
      const want = DORY.find(p => p.sig === sig);
      const moved = want && want.gp !== gp;
      s.append(svg('path', { d: `M${xL + 6},${yOfGp.get(gp)} C${xL + 120},${yOfGp.get(gp)} ${x2 - 140},${y2} ${x2 - 10},${y2}`, fill: 'none', stroke: moved ? '#c22' : '#36c', 'stroke-width': moved ? 3 : 2 }));
      if (moved) s.append(svg('text', { x: (xL + x2) / 2 - 40, y: (yOfGp.get(gp) + y2) / 2 - 6, class: 'small', fill: '#c22' }, `${sig} on GP${gp}, Dory wants GP${want.gp}`));
    }
    drawing.innerHTML = '';
    drawing.append(s);
  };

  const doctor = async () => {
    status.textContent = 'dory doctor: pins, SWD and JTAG, the speed sweep...';
    const r = await session.run('doctor', {});
    if (!r.ok) { status.textContent = errText(r); return; }
    const st = r.result.steps || {};
    pinState = new Map((st.pins || []).map(p => [p.gp, p.state]));
    swd = st.swd || null;
    swapped = !!(swd && swd.swapped);
    found = null;
    notes.textContent = [
      swd ? `SWD: DPIDR ${swd.dpidr}${swd.swapped ? ' with SWCLK and SWDIO SWAPPED' : ''}` : 'SWD: no answer',
      st.jtag ? `JTAG: ${(st.jtag.taps || []).join(', ')}` : '',
      st.sweep ? `fastest clean clock ${(st.sweep.fastest_clean_hz / 1e6).toFixed(2)} MHz` : '',
    ].filter(Boolean).join('\n');
    status.textContent = 'doctor: done';
    draw();
  };

  const find = async () => {
    status.textContent = `dory pins find --pins ${pinsIn.value}: drives every listed pin (wire through ~100 R)...`;
    const r = await session.run('pins find', { pins: pinsIn.value });
    if (!r.ok) { status.textContent = errText(r); return; }
    found = r.result;
    pinState = new Map((found.survey || []).map(p => [p.gp, p.state]));
    notes.textContent = [
      ...(found.swd || []).map(w => `SWD: SWCLK on GP${w.swclk}, SWDIO on GP${w.swdio} (DPIDR ${w.dpidr})`),
      ...(found.jtag || []).map(j => `JTAG: TCK GP${j.tck}, TMS GP${j.tms}, TDI GP${j.tdi}, TDO GP${j.tdo} (IDCODE ${j.idcode})`),
      `${found.tries.swd} SWD and ${found.tries.jtag} JTAG tries at ${found.khz} kHz`,
    ].join('\n');
    status.textContent = 'pins find: done (the pins let go, Dory\'s map back)';
    draw();
  };

  el.append(h('h2', {}, 'Wiring'),
    h('div', { class: 'row' }, cmdButton(session, 'doctor', 'doctor', doctor), 'pins', pinsIn, cmdButton(session, 'pins find', 'pins find', find)),
    status, drawing, notes,
    h('p', { class: 'small' }, 'doctor pulls each pin up then down (nothing driven) and checks SWD and JTAG on Dory\'s own map. pins find drives the listed pins to search for SWD and JTAG on any of them (level full, since it drives pins). A red wire is a signal found away from where Dory\'s map wants it. The boundary-scan pin view is on the Package tab.'));
  draw();
  return { test: { doctor: async () => { await doctor(); return { status: status.textContent, notes: notes.textContent, wires: drawing.querySelectorAll('path').length, moved: [...drawing.querySelectorAll('text')].filter(t => t.textContent.includes('Dory wants')).map(t => t.textContent) }; },
    find: async pins => { if (pins) pinsIn.value = pins; await find(); return { status: status.textContent, notes: notes.textContent, wires: drawing.querySelectorAll('path').length, moved: [...drawing.querySelectorAll('text')].filter(t => t.textContent.includes('Dory wants')).map(t => t.textContent) }; } } };
}
