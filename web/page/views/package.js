// Package view (docs/152 W8): the part's package as its pads, each coloured by its state, and a pad clicked to set
// it: an input with the pull up, down or off, or an output high or low. Two back ends, picked at the top: the core
// (the part file's GPIO writes, over SWD) and boundary scan (SAMPLE and EXTEST, over JTAG, with the part's BSDL from
// the Files tab). Everything goes through `dory pkg`: `pkg show` for the pads (no probe), `pkg get` for their state,
// `pkg set ... --hold S` to set pins, whose events recolour the pads while they're held. When the hold ends (or Stop,
// or another set) dory puts every register and the boundary register back as they were.
//
// Take control (core only): `pkg take` halts the core and turns the ports' clocks on, and the session keeps it so until
// Release (`pkg release`), Stop, Disconnect or the session's end. Each click then changes that pin inside the one hold
// (`pkg set` with no --hold), and every pad reads its real state (no "its port's clock may be off").
//
// Geometry and drawing are apart on purpose (docs/150 may put this in a board view): `layout()` turns `pkg show`'s
// pads into SVG boxes, `drawPads()` colours them from a state map. Neither knows about the session.
import { h, errText } from '../ui.js';

const SVG = 'http://www.w3.org/2000/svg';
const s = (tag, attrs = {}) => {
  const e = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  return e;
};

// ------------------------------------------------------------------ geometry (no session, no state)

// pkg show's pads (mm, centre origin, y down) to SVG user units: 10 per mm, with room around for the labels
export function layout(show) {
  const k = 10;
  const pads = show.pads.map(p => ({ ...p, X: p.x * k, Y: p.y * k, W: Math.max(p.w * k, 2), H: Math.max(p.h * k, 2) }));
  const ext = Math.max(...pads.map(p => Math.max(Math.abs(p.X) + p.W / 2, Math.abs(p.Y) + p.H / 2)));
  const room = 46; // the labels
  const half = ext + room;
  return { pads, body: show.package.body_mm * k, view: `${-half} ${-half} ${2 * half} ${2 * half}`, outline: show.package.outline };
}

// the colour of a pad: its kind for a pad that isn't an io, its level and mode for one that is
export function padStyle(p, st) {
  const kinds = { supply: '#c0392b', ground: '#2c3e50', reset: '#8e44ad', boot: '#8e44ad', crystal: '#16a085', strap: '#8e44ad', nc: '#bbb', other: '#999' };
  if (p.kind !== 'io') return { fill: kinds[p.kind] || '#999', stroke: 'none', dash: '' };
  if (!st) return { fill: '#ddd', stroke: '#aaa', dash: '' };
  const lv = st.level === 1 ? '#f39c12' : st.level === 0 ? '#2e86de' : '#ccc';
  if (st.mode === 'output') return { fill: lv, stroke: '#111', dash: '' };
  if (st.mode === 'input') return { fill: lv, stroke: st.pull === 'up' ? '#f39c12' : st.pull === 'down' ? '#2e86de' : '#888', dash: '2 1' };
  return { fill: lv, stroke: '#8e44ad', dash: '1 1' };
}

// The package drawn into `svg`: the body, each pad a rect (data-pad its name) with its name beside it. `states`
// (pin name -> pkg's pad JSON) colours them; `sel` outlines one.
export function drawPads(svg, lay, states, sel, onPick) {
  svg.innerHTML = '';
  svg.setAttribute('viewBox', lay.view);
  const b = lay.body;
  svg.append(s('rect', { x: -b / 2, y: -b / 2, width: b, height: b, rx: lay.outline === 'bga' ? 4 : 2, fill: '#f4f4f4', stroke: '#666' }));
  if (lay.outline !== 'bga') svg.append(s('circle', { cx: -b / 2 + 8, cy: -b / 2 + 8, r: 3, fill: '#666' })); // pin 1
  for (const p of lay.pads) {
    const st = states.get(p.name);
    const c = padStyle(p, st);
    const r = s('rect', {
      x: p.X - p.W / 2, y: p.Y - p.H / 2, width: p.W, height: p.H, fill: c.fill, stroke: p.name === sel ? '#e00' : c.stroke,
      'stroke-width': p.name === sel ? 1.5 : 0.8, 'stroke-dasharray': c.dash, 'data-pad': p.n, cursor: 'pointer',
    });
    const tip = s('title');
    tip.textContent = `${p.n} ${p.label}${st ? `: ${describe(st)}` : ''}`;
    r.append(tip);
    r.onclick = () => onPick(p);
    svg.append(r);
    if (p.side === 'under') continue;
    // the name beside the lead, outside the body; rotated on the top and bottom
    const off = 3;
    let tx = p.X, ty = p.Y, anchor = 'start', rot = 0;
    if (p.side === 'left') { tx = p.X - p.W / 2 - off; anchor = 'end'; }
    if (p.side === 'right') { tx = p.X + p.W / 2 + off; }
    if (p.side === 'top') { ty = p.Y - p.H / 2 - off; rot = -90; }
    if (p.side === 'bottom') { ty = p.Y + p.H / 2 + off; rot = -90; anchor = 'end'; }
    const t = s('text', { x: tx, y: ty, 'font-size': 3.4, 'text-anchor': anchor, 'dominant-baseline': 'middle', fill: p.kind === 'io' ? '#222' : '#777' });
    if (rot) t.setAttribute('transform', `rotate(${rot} ${tx} ${ty})`);
    t.textContent = p.name;
    svg.append(t);
  }
}

export function describe(st) {
  const lv = st.level === null || st.level === undefined ? '?' : st.level;
  if (st.mode === 'output') return `output ${st.driven ? 'high' : 'low'}, reads ${lv}`;
  if (st.mode === 'input') return `input, ${st.pull === 'unknown' ? 'pull not seen' : st.pull === 'none' ? 'no pull' : `pulled ${st.pull}`}, reads ${lv}`;
  return `${st.mode}${st.why ? `: ${st.why}` : ''}, reads ${lv}`;
}

// ------------------------------------------------------------------ buses (docs/152 W9, W10)

// I2C, SPI or a UART transmitter on chosen pins, through `dory bus` on the view's back end. A pin field takes the pad
// clicked last when it's focused and empty ('use pad'), or a name typed in. The bus pins need --allow or a board
// file that says `yes`, like any drive. With the core back end the engine picks the on-target routine (W10: the
// chip's own peripheral where the pins have one, else a bit-bang on the cycle counter), the routine's bit-bang
// (--bang), or the probe-side bit-bang (--via core-direct).
const BUSES = {
  'i2c-scan': { label: 'I2C scan', pins: ['--scl', '--sda'], extra: [['--hz', '', '100000 (bit-bang: as fast as it goes)']] },
  i2c: { label: 'I2C read', pins: ['--scl', '--sda'], extra: [['ADDR', '0x76'], ['--write', 'd0'], ['--read', '1'], ['--hz', '', '100000 (bit-bang: as fast as it goes)']] },
  spi: { label: 'SPI flash JEDEC ID', pins: ['--cs', '--sck', '--mosi', '--miso'], extra: [['--jedec', true], ['--hz', '', '1000000 (bit-bang: as fast as it goes)']] },
  uart: { label: 'UART send', pins: ['PIN'], extra: [['--text', 'hello\\r\\n'], ['--baud', '115200']] },
};
const ENGINES = [['routine', 'on-target routine (peripheral, else bit-bang)'], ['bang', 'on-target routine, bit-bang'], ['direct', 'probe-side bit-bang (core-direct)']];
const argName = p => p.replace(/^--/, '').toLowerCase();

function busPanel(session, words, allow, selected, via) {
  const kind = h('select', {}, ...Object.entries(BUSES).map(([k, b]) => h('option', { value: k }, b.label)));
  const engine = h('select', { title: 'with the core back end: what runs the bus' }, ...ENGINES.map(([v, t]) => h('option', { value: v }, t)));
  // the released lines' pull (--pull): the GPIO's weak pull-up, or none (the board's own); boundary scan has none
  const pull = h('select', { title: "a released line: the GPIO's weak pull-up (~40k), or none (the board's own pull-ups only). Boundary scan has no pull cells either way." },
    h('option', { value: 'up' }, 'pull-up on'), h('option', { value: 'none' }, 'no pull-up'));
  const fields = h('span', {});
  const out = h('pre', { class: 'mono small' });
  const inputs = new Map();
  const draw = () => {
    fields.innerHTML = '';
    inputs.clear();
    const b = BUSES[kind.value];
    for (const p of b.pins) {
      const i = h('input', { type: 'text', size: 6, placeholder: argName(p).toUpperCase(), title: `${p}: a pad name, or click a pad then 'use pad'` });
      const use = h('button', { title: 'the pad clicked last', onclick: () => { const s = selected(); if (s) i.value = s.name; } }, 'use pad');
      inputs.set(p, i);
      fields.append(` ${argName(p)} `, i, use);
    }
    for (const [name, def, hint] of b.extra) {
      if (def === true) continue;
      const i = h('input', { type: 'text', size: name === '--text' ? 14 : 7, value: def, title: hint ? `${name}: empty is ${hint}` : name, placeholder: hint ? hint.split(' ')[0] : '' });
      inputs.set(name, i);
      fields.append(` ${argName(name)} `, i);
    }
  };
  kind.onchange = () => { pull.disabled = kind.value === 'uart'; draw(); };
  draw();
  const go = async () => {
    const b = BUSES[kind.value];
    const pos = [];
    const opts = [];
    for (const [name, i] of inputs) {
      if (!i.value.trim()) continue;
      if (name.startsWith('--')) opts.push(name, i.value.trim());
      else pos.push(i.value.trim());
    }
    for (const [name, def] of b.extra) if (def === true) opts.push(name);
    if (kind.value !== 'uart') opts.push('--pull', pull.value);
    const pins = b.pins.map(p => inputs.get(p).value.trim()).filter(Boolean);
    if (pins.length !== b.pins.length) {
      out.textContent = `pick the ${b.pins.map(argName).join(', ')} pins`;
      return;
    }
    const w = words([...pos, ...opts]);
    // the core back end: the engine picked here (boundary scan has no routine)
    const vi = w.indexOf('--via');
    if (vi >= 0 && w[vi + 1] === 'core') {
      if (engine.value === 'direct') w[vi + 1] = 'core-direct';
      if (engine.value === 'bang') w.push('--bang');
    }
    // --hz is the routine's; core-direct and boundary scan go as fast as they go
    if (vi >= 0 && w[vi + 1] !== 'core') {
      const hi = w.indexOf('--hz');
      if (hi >= 0) w.splice(hi, 2);
    }
    if (allow.value.trim()) w.push('--allow', allow.value.trim());
    out.textContent = `dory bus ${kind.value} ${w.join(' ')} ...`;
    const r = await session.run(`bus ${kind.value}`, w, { lines: true });
    const lines = (r.lines || r.out || []).map(x => (Array.isArray(x) ? x[1] : x.line || x)).join('\n');
    out.textContent = r.ok ? `${lines || JSON.stringify(r.result, null, 1)}` : errText(r);
  };
  const btn = h('button', { onclick: go }, 'Run');
  const drawEngine = () => { engine.disabled = via.value !== 'core'; };
  via.addEventListener('change', drawEngine);
  drawEngine();
  return h('div', { class: 'pkg-bus' }, h('h3', {}, 'Bus'), kind, ' ', engine, ' ', pull, fields, ' ', btn,
    h('div', { class: 'small' }, 'Core: a routine in the target\'s RAM runs the chip\'s own USART/I2C/SPI where the pins have one (clocks on and put back, rate from the clock it reads out of RCC), else a bit-bang timed on its cycle counter; the result says which ran and the rate it got. Probe-side and boundary scan are bit-banged from the probe (boundary scan has no pull-ups of its own, so I2C needs the board\'s). A UART is the core only.'), out);
}

// ------------------------------------------------------------------ the view

const STATES = [['in', 'Input, no pull'], ['up', 'Pull up'], ['down', 'Pull down'], ['high', 'Output high'], ['low', 'Output low']];

export function mount(el, { session, files }) {
  let show = null;      // pkg show's result
  let lay = null;
  let part = null;
  const states = new Map();
  const wanted = new Map(); // pin -> state, what the running hold keeps set
  let sel = null;
  let live = false;
  let timer = null;
  let holding = false;
  let controlled = false;  // inside a `pkg take` hold
  let leftDone = false;    // a left-over hold put back (or looked at) this session

  const via = h('select', {}, h('option', { value: 'core' }, 'core (GPIO registers, SWD)'), h('option', { value: 'bs' }, 'boundary scan (SAMPLE/EXTEST, JTAG)'));
  const bsdl = h('select', { title: 'the BSDL, picked on the Files tab' });
  const board = h('select', { title: 'a board file (CSV, docs/147 §147.7), picked on the Files tab' });
  const pkgArg = h('input', { type: 'text', size: 16, placeholder: 'package (auto)', title: 'lqfp144, or a package file from the Files tab' });
  const allow = h('input', { type: 'text', size: 14, placeholder: 'allow: PA5,PB0', title: 'pins to allow driving with no board file saying so: check the schematic first' });
  const holdS = h('input', { type: 'number', min: 1, max: 600, value: 30, size: 4, title: 'how long a set is held before dory puts the pins back' });
  const status = h('div', { class: 'small' });
  const svg = s('svg', { width: '100%', style: 'max-width:760px;aspect-ratio:1;display:block' });
  const panel = h('div', { class: 'pkg-pad' });
  const liveBtn = h('button', {}, 'Live');
  const stopBtn = h('button', { disabled: true, title: 'end the hold now: dory puts the pins back' }, 'Stop and put back');
  const ctlBtn = h('button', {}, 'Take control');
  const ctlNote = h('div', { class: 'small' });
  const leftBox = h('div', { class: 'small' });

  const fileOpts = (sel_, ext, none) => {
    const cur = sel_.value;
    sel_.innerHTML = '';
    sel_.append(h('option', { value: '' }, none));
    for (const [name] of files ? files.have : []) if (ext.some(x => name.toLowerCase().endsWith(x))) sel_.append(h('option', { value: name, selected: name === cur }, name));
  };
  const refreshFiles = () => {
    fileOpts(bsdl, ['.bsd', '.bsdl', '.json'], '(no BSDL)');
    fileOpts(board, ['.csv'], '(no board file)');
  };
  if (files) files.onChange(refreshFiles);
  refreshFiles();

  const words = extra => {
    const w = [...extra, '--via', via.value];
    if (pkgArg.value.trim()) w.push('--package', pkgArg.value.trim());
    if (via.value === 'bs' && bsdl.value) w.push(bsdl.value.endsWith('.json') ? '--map' : '--bsdl', bsdl.value);
    if (board.value) w.push('--board', board.value);
    return w;
  };

  // ---- take control
  const key = () => `dory-hold:${session.facts && session.facts.probe}`;
  const webusb = () => session.t && session.t.kind === 'webusb';
  const ctlWords = () => {
    const w = [];
    if (pkgArg.value.trim()) w.push('--package', pkgArg.value.trim());
    if (board.value) w.push('--board', board.value);
    return w;
  };

  const drawControl = () => {
    const a = session.allows('pkg take');
    const bs = via.value === 'bs';
    ctlBtn.textContent = controlled ? 'Release' : 'Take control';
    ctlBtn.classList.toggle('on', controlled);
    ctlBtn.disabled = !controlled && (bs || !a.ok);
    ctlBtn.title = controlled ? 'put every register and the clocks back, and resume the core if it was running'
      : bs ? "the core's: boundary scan needs no clocks, it reads and drives every pad as it is"
      : a.ok ? "halt the core and turn the ports' clocks on until Release: every pad reads its real state, and each click changes a pin inside this one hold"
      : a.why;
    via.disabled = controlled;
    stopBtn.disabled = !(holding || controlled);
    ctlNote.textContent = !controlled ? ''
      : webusb() ? "In control: the core is halted with the ports' clocks on. Release, Stop or Disconnect put it all back. If this tab is closed or killed now, nothing can: the core stays halted with the clocks on until the next connect on this computer (it offers Put back) or a reset."
      : "In control: the core is halted with the ports' clocks on. Release or Stop put it all back, and so does the native dory when this tab closes or the connection drops. If dory serve itself is killed, it stays halted with the clocks on; the next session says so and offers Put back.";
  };

  const takeControl = async () => {
    if (holding) {
      session.cancel();
      await session.queue;
    }
    wanted.clear();
    status.textContent = 'taking control...';
    const r = await session.run('pkg take', ctlWords());
    if (!r.ok) {
      status.textContent = errText(r);
      return;
    }
    controlled = true;
    // the page keeps the record (the native dory keeps its own in the temp folder)
    if (webusb()) try { localStorage.setItem(key(), JSON.stringify(r.result.record)); } catch (e) { /* no storage */ }
    if (!show) await load();
    else take(r.result.pads);
    drawControl();
    status.textContent = `in control: ${r.result.was_running ? 'the core halted (it resumes at Release)' : 'the core was halted already (it stays so)'}, the ports' clocks on`;
  };

  const releaseControl = async () => {
    const r = await session.run('pkg release', []);
    controlled = false;
    if (r.ok) {
      try { localStorage.removeItem(key()); } catch (e) { /* no storage */ }
      status.textContent = `released: every pin register and the clocks put back${r.result.resumed ? ', the core resumed' : ''}`;
    } else {
      status.textContent = `${errText(r)} (the hold's record is kept: Put back from the next connect)`;
    }
    drawControl();
    drawPanel();
    if (session.facts) await read();
  };

  // one pin changed inside the hold
  const setInHold = async (pin, st) => {
    const extra = [`${pin}=${st}`];
    if (allow.value.trim()) extra.push('--allow', allow.value.trim());
    status.textContent = `pkg set ${pin}=${st} (inside the hold)`;
    const r = await session.run('pkg set', words(extra));
    if (!r.ok) {
      status.textContent = errText(r);
      return;
    }
    take(r.result.pads);
    status.textContent = `${pin}=${st}, inside the hold${r.findings && r.findings.length ? `: ${r.findings.join('; ')}` : ''}`;
  };

  // a hold an earlier page or a killed dory left: the native session says so in its facts, the page keeps its own
  const checkLeft = () => {
    leftBox.innerHTML = '';
    if (!session.facts || controlled || leftDone) return;
    const native = session.facts.left_hold;
    let rec = null;
    if (webusb()) try { rec = JSON.parse(localStorage.getItem(key()) || 'null'); } catch (e) { /* no storage */ }
    if (!native && !rec) return;
    const by = native && native.pid ? `process ${native.pid}` : 'an earlier page of this probe (closed or killed while in control)';
    const put = h('button', {
      onclick: async () => {
        let r;
        if (native) r = await session.run('pkg release', []);
        else {
          await session.t.putFile('dory-hold-left.json', new TextEncoder().encode(JSON.stringify(rec)));
          r = await session.run('pkg release', ['--left', 'dory-hold-left.json']);
        }
        if (r.ok) {
          leftDone = true;
          try { localStorage.removeItem(key()); } catch (e) { /* no storage */ }
          status.textContent = 'put back what the earlier hold left';
          checkLeft();
          if (show) read();
        } else status.textContent = errText(r);
      },
    }, 'Put back');
    const forget = h('button', { title: 'the part was reset or power cycled since: nothing to put back', onclick: () => { leftDone = true; try { localStorage.removeItem(key()); } catch (e) { /* */ } checkLeft(); } }, 'Forget it');
    leftBox.append(h('div', { style: 'background:#fff3cd;border:1px solid #d4a800;padding:4px 6px;margin:4px 0' }, `A pin hold left by ${by}: the core may still be halted with the ports' clocks on. `, put, ' ', forget));
  };

  session.beforeClose && session.beforeClose(async () => { if (controlled) await releaseControl(); });
  session.onChange(() => {
    if (!session.facts && controlled) {
      controlled = false;
      status.textContent = webusb() ? 'disconnected while in control' : 'disconnected while in control: the native dory puts the pins back as the session ends';
    }
    if (!session.facts) leftDone = false;
    drawControl();
    checkLeft();
  });

  const redraw = () => {
    if (!lay) return;
    drawPads(svg, lay, states, sel && sel.name, p => { sel = p; redraw(); drawPanel(); });
  };

  const take = pads => {
    for (const p of pads || []) states.set(p.pin, p);
    redraw();
    drawPanel();
  };

  // the pads: `pkg show` for the part the probe reads as (from a `pkg get` first, which also gives the state)
  const load = async () => {
    status.textContent = 'reading...';
    const g = await session.run('pkg get', words([]));
    if (!g.ok) {
      status.textContent = errText(g);
      return false;
    }
    part = (g.part && (g.part.name || g.part)) || null;
    const sw = [];
    if (part && !pkgArg.value.trim().endsWith('.toml')) sw.push(part);
    sw.push('--package', pkgArg.value.trim() || g.result.package);
    const r = await session.run('pkg show', sw);
    if (!r.ok) {
      status.textContent = errText(r);
      return false;
    }
    show = r.result;
    lay = layout(show);
    states.clear();
    take(g.result.pads);
    status.textContent = `${show.package.part} ${show.package.name}: ${show.pads.length} pads, from ${show.package.cite}`;
    return true;
  };

  const read = async () => {
    if (!show) return load();
    const g = await session.run('pkg get', words([]));
    if (g.ok) take(g.result.pads);
    else status.textContent = errText(g);
  };

  const poll = async () => {
    if (!live || holding) return;
    await read();
    if (live) timer = setTimeout(poll, 700);
  };

  // set the wanted pins and hold them: each event recolours; a new set or Stop ends the one before
  const apply = async () => {
    if (holding) {
      session.cancel();
      await session.queue;
    }
    if (!wanted.size) {
      status.textContent = 'nothing held: every pin as dory found it';
      return read();
    }
    const w = [...wanted].map(([p, st]) => `${p}=${st}`);
    const extra = [...w, '--hold', String(holdS.value || 30)];
    if (allow.value.trim()) extra.push('--allow', allow.value.trim());
    holding = true;
    drawControl();
    status.textContent = `holding ${w.join(' ')} for ${holdS.value} s (Stop puts them back sooner)`;
    const r = await session.run('pkg set', words(extra), { onEvent: ev => { if (ev.kind === 'pins') take(ev.pads); } });
    holding = false;
    drawControl();
    if (!r.ok) {
      status.textContent = errText(r);
      wanted.clear();
    } else {
      status.textContent = `held ${w.join(' ')}, then put back${r.findings && r.findings.length ? `: ${r.findings.join('; ')}` : ''}`;
      wanted.clear();
      await read();
    }
  };

  // what may be done to a pad, said on its button before anything is sent; dory refuses the same with its reason
  const why = (p, st) => {
    if (p.kind !== 'io') return `a ${p.kind} pad`;
    if (p.roles && p.roles.length) return `${p.roles.join('/')}: the part file's roles (debug wire, clock, boot)`;
    if (via.value === 'bs' && (st === 'up' || st === 'down')) return 'boundary scan sets no pulls (a BSDL has no pull cells)';
    if (!session.allows('pkg set').ok) return session.allows('pkg set').why;
    return '';
  };

  const drawPanel = () => {
    panel.innerHTML = '';
    if (!sel) {
      panel.append(h('p', { class: 'small' }, 'Click a pad.'));
      return;
    }
    const st = states.get(sel.name);
    panel.append(
      h('h3', {}, `${sel.n}: ${sel.name}`),
      h('div', { class: 'small' }, sel.label !== sel.name ? sel.label : ''),
      h('div', {}, `${sel.kind}${sel.roles && sel.roles.length ? ` (${sel.roles.join(', ')})` : ''}`),
      h('div', { class: 'mono' }, st ? describe(st) : 'state not read'),
    );
    const btns = h('div', {});
    for (const [st_, label] of STATES) {
      const w = why(sel, st_);
      const name = sel.name;
      const title = controlled ? `pkg set ${name}=${st_} (inside the hold)` : `pkg set ${name}=${st_} --hold ${holdS.value}`;
      btns.append(h('button', { disabled: !!w, title: w || title, onclick: () => { if (controlled) setInHold(name, st_); else { wanted.set(name, st_); apply(); } } }, label), ' ');
    }
    panel.append(btns);
    if (wanted.size) panel.append(h('div', { class: 'small' }, `held: ${[...wanted].map(([p, x]) => `${p}=${x}`).join(' ')}`));
  };

  liveBtn.onclick = () => {
    live = !live;
    liveBtn.classList.toggle('on', live);
    clearTimeout(timer);
    if (live) poll();
  };
  stopBtn.onclick = () => {
    wanted.clear();
    if (controlled) releaseControl();
    else session.cancel();
  };
  ctlBtn.onclick = () => (controlled ? releaseControl() : takeControl());
  via.onchange = () => { drawControl(); drawPanel(); read(); };

  el.append(
    h('h2', {}, 'Package'),
    h('div', { class: 'bar' }, via, ' ', bsdl, ' ', board, ' ', pkgArg, ' ', allow, ' hold ', holdS, ' s ',
      h('button', { onclick: () => load() }, 'Read'), ' ', liveBtn, ' ', ctlBtn, ' ', stopBtn),
    leftBox,
    ctlNote,
    status,
    h('div', { class: 'pkg-wrap', style: 'display:flex;gap:1em;align-items:flex-start;flex-wrap:wrap' }, h('div', { style: 'flex:1 1 520px' }, svg), panel),
    h('div', { class: 'small' }, 'Orange reads 1, blue 0, grey not read. A black edge: an output. A dashed edge: an input (orange dashes pulled up, blue down, grey no pull). Purple: another function. Red and dark pads are supplies and ground.'),
    busPanel(session, words, allow, () => sel, via),
  );
  drawPanel();
  drawControl();
  checkLeft();
  return {
    shown() { drawControl(); checkLeft(); if (!show && session.facts) load(); },
    hidden() { live = false; liveBtn.classList.remove('on'); clearTimeout(timer); },
  };
}
