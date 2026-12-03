// Small pieces every view uses: elements, a command button that says which level it needs when the probe's
// level refuses it (docs/152 §152.3: "a button greyed out by the level says which level it needs"), hex.

export function h(tag, attrs = {}, ...kids) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (k === 'class') e.className = v;
    else if (k.startsWith('on')) e[k] = v;
    else if (v !== undefined && v !== null && v !== false) e.setAttribute(k, v === true ? '' : v);
  }
  for (const k of kids.flat()) if (k !== null && k !== undefined) e.append(k.nodeType ? k : String(k));
  return e;
}

export const hex = (v, n = 8) => '0x' + (v >>> 0).toString(16).padStart(n, '0');

// "0x2000_0000", "0x20000000", "536870912" -> number; NaN if not one
export function parseNum(s) {
  s = String(s).trim().replace(/_/g, '');
  if (/^0x[0-9a-f]+$/i.test(s)) return parseInt(s, 16) >>> 0;
  if (/^[0-9]+$/.test(s)) return parseInt(s, 10) >>> 0;
  return NaN;
}

// A button for `command`: greyed out, saying the level it needs, while the session's level is below it; or
// "busy" while another request runs (requests queue, so a press then waits its turn instead)
export function cmdButton(session, label, command, onclick, title) {
  const b = h('button', { class: 'cmdb', title: title || command });
  b.textContent = label;
  const why = h('span', { class: 'why' });
  const wrap = h('span', { class: 'cmdw' }, b, why);
  const draw = () => {
    const a = session.allows(command);
    b.disabled = !a.ok;
    why.textContent = a.ok ? '' : a.why;
  };
  b.onclick = onclick;
  session.onChange(draw);
  draw();
  return wrap;
}

// A result's error as one line, with the hint
export function errText(r) {
  if (!r || r.ok) return '';
  const e = r.error || {};
  return `${e.kind || 'error'}: ${e.message || JSON.stringify(r)}${e.hint ? ` (${e.hint})` : ''}`;
}

// The lock badge every view carries (docs/152 §152.3): the level, what it refuses, the last refusal
export function lockBadge(session) {
  const el = h('div', { class: 'lock' });
  const REFUSES = {
    inspect: 'refuses memory and core register writes, pin drive, flash',
    pintest: 'refuses RAM and flash writes and code in RAM; GPIO and EXTEST allowed',
    debug: 'refuses the part\'s dangerous list (option bytes, OTP)',
    full: 'refuses nothing',
  };
  const draw = () => {
    const f = session.facts;
    if (!f) {
      el.textContent = 'not connected';
      el.className = 'lock none';
      return;
    }
    const lv = session.level || 'full';
    el.className = `lock lv-${lv}`;
    el.innerHTML = '';
    el.append(h('b', {}, `lock: ${lv}`), ` ${REFUSES[lv] || ''}`);
    if (f.probe_level === null) el.append(h('div', { class: 'small' }, 'firmware without the lock: nothing refused by the probe'));
    if (f.max_level && f.max_level !== 'full' && f.max_level !== f.probe_level) el.append(h('div', { class: 'small' }, `this session goes no higher than ${f.max_level}`));
    if (session.lastRefusal) el.append(h('div', { class: 'small refused' }, `last refused: ${session.lastRefusal.command}: ${session.lastRefusal.message}`));
    if (session.busy) el.append(h('div', { class: 'small' }, `running: ${session.busy.command}`));
  };
  session.onChange(draw);
  draw();
  return el;
}
