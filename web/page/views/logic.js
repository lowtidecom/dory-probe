// Logic (docs/153 Q8): Dory's own pins captured by the probe (`la capture`, or a bus command's `--capture`), drawn
// as rows with the decoded bytes over the trace, zoom and pan, saved as VCD or sigrok .sr. The capture comes back
// as the VCD `--out` writes; the decoders are dory's own (la decode, in the wasm or the native dory), run on that
// file handed back to the session, so the page draws what the command line would print.
import { h, errText, cmdButton } from '../ui.js';

// A VCD as dory writes it: {pins: [{name, edges: [[sample, level]...]}], samples, rate, trigger}
export function parseVcd(text) {
  const ids = new Map();
  const pins = [];
  let unitPs = 1000, rate = null, samples = null, trigger = null, now = 0;
  const toks = text.split(/\s+/);
  let i = 0;
  const until = () => { const w = []; while (i < toks.length && toks[i] !== '$end') w.push(toks[i++]); i++; return w; };
  while (i < toks.length) {
    const t = toks[i++];
    if (t === '$comment') {
      for (const w of until()) {
        const [k, v] = w.split('=');
        if (k === 'rate_hz') rate = Number(v);
        if (k === 'samples') samples = Number(v);
        if (k === 'trigger' && v !== '-') trigger = Number(v);
      }
    } else if (t === '$timescale') {
      const v = until().join('');
      const m = /^(\d+)(s|ms|us|ns|ps)$/.exec(v);
      if (m) unitPs = Number(m[1]) * { s: 1e12, ms: 1e9, us: 1e6, ns: 1e3, ps: 1 }[m[2]];
    } else if (t === '$var') {
      const w = until();
      const p = { name: w[3], edges: [] };
      ids.set(w[2], p);
      pins.push(p);
    } else if (t.startsWith('#')) {
      now = Number(t.slice(1));
    } else if (/^[01xz]./.test(t) && ids.has(t.slice(1))) {
      ids.get(t.slice(1)).edges.push([now, t[0] === '1' ? 1 : 0]);
    }
  }
  rate = rate || 1e6;
  const k = ps => Math.round(ps * unitPs * rate / 1e12);
  for (const p of pins) p.edges = p.edges.map(([t, v]) => [k(t), v]);
  return { pins, samples: samples ?? k(now), rate, trigger };
}

// A command line's words, with "quoted words" kept whole
function words(s) {
  return [...s.matchAll(/"([^"]*)"|(\S+)/g)].map(m => m[1] ?? m[2]);
}

export function mount(el, { session, log }) {
  const pins = h('input', { type: 'text', size: 14, value: 'GP5', title: 'Dory\'s pins: GP5,GP13 or GP0-GP15' });
  const rate = h('select', {}, ...['100k', '1M', '10M', '25M', '50M'].map(r => h('option', { value: r, selected: r === '1M' }, r)));
  const depth = h('input', { type: 'text', size: 7, value: '200ms', title: '200ms, 2s, or a number of samples' });
  const trig = h('input', { type: 'text', size: 10, value: 'now', title: 'now, low:GP5, high:GP5, script, start' });
  const pre = h('input', { type: 'text', size: 4, placeholder: 'pre %', title: 'with a pin trigger: this much of the capture from before it' });
  const uart = h('input', { type: 'text', size: 12, placeholder: 'uart GP5[:9600]' });
  const i2c = h('input', { type: 'text', size: 10, placeholder: 'i2c SCL,SDA' });
  const spi = h('input', { type: 'text', size: 16, placeholder: 'spi CS,SCK,MOSI,MISO' });
  const bus = h('input', { type: 'text', class: 'cmdline', value: 'uart PD5 --text "hello\\r\\n" --baud 9600 --allow PD5', title: 'a bus command after `bus`, as on the command line' });
  const busPins = h('input', { type: 'text', size: 12, value: 'GP5', title: '--capture: Dory\'s pins wired to the bus\'s, in its order' });
  const status = h('div', { class: 'small' });
  const said = h('div', { class: 'out mono', style: 'max-height: 10em' });
  const canvas = h('canvas', { class: 'logic', height: 200, style: 'width: 100%; border: 1px solid #ccd; cursor: grab' });
  let cap = null, labels = [], view = { from: 0, to: 1 }, lastVcd = null;

  const decodeArgs = () => {
    const a = {};
    if (uart.value.trim()) a.uart = uart.value.trim();
    if (i2c.value.trim()) a.i2c = i2c.value.trim();
    if (spi.value.trim()) a.spi = spi.value.trim();
    return a;
  };

  // labels over the trace from a decode result: [{at, text, row}]
  const labelsOf = (d, c) => {
    const out = [];
    const row = name => Math.max(0, c.pins.findIndex(p => p.name === name));
    if (d && d.uart) {
      const hex = d.uart.hex ? d.uart.hex.split(' ') : [];
      d.uart.at.forEach((at, k) => {
        const b = parseInt(hex[k], 16);
        out.push({ at, text: b >= 32 && b < 127 ? `'${String.fromCharCode(b)}'` : hex[k], row: row(d.uart.pin) });
      });
    }
    if (d && d.i2c) for (const e of d.i2c.events || []) out.push({ at: e.at, text: e.text, row: row(d.i2c.sda) });
    if (d && d.spi) for (const f of d.spi.frames) out.push({ at: f.at, text: f.mosi + (f.miso ? ` / ${f.miso}` : ''), row: 0 });
    return out;
  };

  // A VCD just written: drawn, then handed back to the session and decoded there
  const show = async (file, lines) => {
    lastVcd = file;
    cap = parseVcd(new TextDecoder().decode(file.bytes));
    view = { from: 0, to: Math.max(1, cap.samples) };
    labels = [];
    said.textContent = lines.join('\n');
    if (Object.keys(decodeArgs()).length && session.t.putFile) {
      await session.t.putFile(file.name, file.bytes);
      const d = await session.run('la decode', { file: file.name, ...decodeArgs() });
      if (d.ok) labels = labelsOf(d.result.decoded, cap);
      else status.textContent = errText(d);
    }
    draw();
  };

  const linesOf = r => (r.ok ? (r.lines || []).map(x => (typeof x === 'string' ? x : x.text)) : [errText(r)]);

  const capture = async () => {
    status.textContent = 'capturing...';
    const a = { pins: pins.value, rate: rate.value, depth: depth.value, trigger: trig.value, out: 'logic.vcd', ...decodeArgs() };
    if (pre.value.trim()) a.pre = pre.value.trim().replace(/%?$/, '%');
    let file = null;
    const r = await session.run('la capture', a, { lines: true, onFile: f => { file = f; } });
    status.textContent = r.ok ? `${r.result.samples} samples at ${r.result.rate_hz} Hz` : errText(r);
    if (file) await show(file, linesOf(r));
    else said.textContent = linesOf(r).join('\n');
  };

  const busRun = async () => {
    const w = words(bus.value);
    if (!w.length) return;
    status.textContent = `bus ${w[0]} with --capture...`;
    let file = null;
    const r = await session.run(`bus ${w[0]}`, [...w.slice(1), '--capture', busPins.value, '--rate', rate.value, '--capture-out', 'bus.vcd'], { lines: true, onFile: f => { file = f; } });
    const c = r.ok && r.result.capture;
    status.textContent = c ? (c.right ? 'the wire carries what was meant' : 'the wire does NOT carry what was meant') : errText(r);
    if (file) await show(file, linesOf(r));
    else said.textContent = linesOf(r).join('\n');
  };

  // the probe still holds the capture: read again as .sr (PulseView), or save the VCD already here
  const saveSr = async () => {
    let file = null;
    const r = await session.run('la read', { wait: 0, out: 'logic.sr' }, { onFile: f => { file = f; } });
    if (file) download(file);
    else status.textContent = errText(r);
  };
  const download = f => {
    const a = h('a', { href: URL.createObjectURL(new Blob([f.bytes])), download: f.name });
    a.click();
  };

  function draw() {
    const ctx2 = canvas.getContext('2d');
    const W = canvas.clientWidth || 800;
    const rows = cap ? cap.pins.length : 1;
    const rowH = 34, top = 18, left = 60;
    canvas.width = W * devicePixelRatio;
    canvas.height = (top + rows * rowH + 10) * devicePixelRatio;
    canvas.style.height = `${top + rows * rowH + 10}px`;
    ctx2.scale(devicePixelRatio, devicePixelRatio);
    ctx2.clearRect(0, 0, W, top + rows * rowH + 10);
    ctx2.font = '12px ui-monospace, Consolas, monospace';
    if (!cap) {
      ctx2.fillStyle = '#777';
      ctx2.fillText('no capture yet', left, top + 14);
      return;
    }
    const span = view.to - view.from;
    const x = k => left + ((k - view.from) / span) * (W - left - 6);
    // the time axis: the view's ends in us from the capture's start
    ctx2.fillStyle = '#555';
    const us = k => ((k / cap.rate) * 1e6).toFixed(span / cap.rate < 1e-3 ? 2 : 0);
    ctx2.fillText(`${us(view.from)} us`, left, 12);
    const r = `${us(view.to)} us`;
    ctx2.fillText(r, W - 6 - ctx2.measureText(r).width, 12);
    if (cap.trigger !== null && cap.trigger >= view.from && cap.trigger <= view.to) {
      ctx2.strokeStyle = '#c33';
      ctx2.beginPath();
      ctx2.moveTo(x(cap.trigger), top - 4);
      ctx2.lineTo(x(cap.trigger), top + rows * rowH);
      ctx2.stroke();
    }
    cap.pins.forEach((p, i) => {
      const y1 = top + i * rowH + 6, y0 = top + i * rowH + 26;
      ctx2.fillStyle = '#222';
      ctx2.fillText(p.name, 4, y0 - 4);
      ctx2.strokeStyle = '#2a6';
      ctx2.beginPath();
      let lv = p.edges.length ? p.edges[0][1] : 0, px = left;
      for (const [k, v] of p.edges) {
        if (k > view.to) break;
        if (k >= view.from) {
          const xx = x(k);
          ctx2.lineTo(xx, lv ? y1 : y0);
          ctx2.lineTo(xx, v ? y1 : y0);
          px = xx;
        } else {
          ctx2.moveTo(left, v ? y1 : y0);
        }
        lv = v;
      }
      if (px === left) ctx2.moveTo(left, lv ? y1 : y0);
      ctx2.lineTo(W - 6, lv ? y1 : y0);
      ctx2.stroke();
    });
    ctx2.fillStyle = '#05a';
    let lastX = -1e9;
    for (const l of labels) {
      if (l.at < view.from || l.at > view.to) continue;
      const xx = x(l.at);
      if (xx < lastX) continue; // no labels on top of each other: zoom in for the rest
      ctx2.fillText(l.text, xx + 2, top + l.row * rowH + 4);
      lastX = xx + ctx2.measureText(l.text).width + 6;
    }
  }

  // wheel: zoom about the pointer; drag: pan; double-click: all of it
  canvas.onwheel = e => {
    if (!cap) return;
    e.preventDefault();
    const W = canvas.clientWidth, left = 60;
    const f = Math.min(1, Math.max(0, (e.offsetX - left) / (W - left - 6)));
    const at = view.from + f * (view.to - view.from);
    const s = Math.max(8, Math.min(cap.samples, (view.to - view.from) * (e.deltaY > 0 ? 1.25 : 0.8)));
    view.from = Math.max(0, at - f * s);
    view.to = Math.min(cap.samples, view.from + s);
    draw();
  };
  let drag = null;
  canvas.onmousedown = e => { drag = { x: e.offsetX, from: view.from, to: view.to }; canvas.style.cursor = 'grabbing'; };
  window.addEventListener('mouseup', () => { drag = null; canvas.style.cursor = 'grab'; });
  canvas.onmousemove = e => {
    if (!drag || !cap) return;
    const per = (drag.to - drag.from) / (canvas.clientWidth - 66);
    let from = drag.from - (e.offsetX - drag.x) * per;
    from = Math.max(0, Math.min(cap.samples - (drag.to - drag.from), from));
    view = { from, to: from + (drag.to - drag.from) };
    draw();
  };
  canvas.ondblclick = () => { if (cap) { view = { from: 0, to: cap.samples }; draw(); } };

  el.append(h('h2', {}, 'Logic'),
    h('div', { class: 'row' }, 'pins', pins, 'rate', rate, 'depth', depth, 'trigger', trig, pre, cmdButton(session, 'Capture', 'la capture', capture)),
    h('div', { class: 'row' }, 'decode', uart, i2c, spi),
    h('div', { class: 'row' }, 'bus', bus, 'capture', busPins, cmdButton(session, 'Run + capture', 'bus uart', busRun)),
    status, canvas,
    h('div', { class: 'row' },
      h('button', { onclick: () => lastVcd && download(lastVcd) }, 'Save VCD'),
      cmdButton(session, 'Save .sr', 'la read', saveSr),
      h('span', { class: 'small' }, 'wheel: zoom, drag: pan, double-click: all of it')),
    said,
    h('p', { class: 'small' }, 'Dory\'s own pins, sampled by the probe (an RP2350 Dory: a Pico 2). A target\'s pins need wires to free Dory GPIOs; on the F407 board PD5 is on GP5 already. Rates: 50 MHz at up to 8 pins, 25 MHz at 16.'));
  window.addEventListener('resize', draw);
  draw();
  return { shown: draw };
}
