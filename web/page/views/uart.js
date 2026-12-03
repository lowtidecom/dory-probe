// UART console (docs/152 §152.3 item 7): the probe's tap on the target's UART, each line with the probe's
// microsecond time, 'boot log' (`uart reset-capture`: the tap armed, then nRESET pulsed by the probe, so the first
// byte after reset is there), and send. The session holds the tap from its start, so bytes that came while nothing
// was listening are in `uart read --since "last read"`.
import { h, errText, cmdButton } from '../ui.js';

export function mount(el, { session }) {
  const port = h('select', {}, h('option', { value: '0' }, 'port 0'), h('option', { value: '1' }, 'port 1'));
  const baud = h('select', {}, ...[9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600, 1000000].map(b => h('option', { value: b, selected: b === 115200 }, String(b))));
  const out = h('div', { class: 'out mono', style: 'min-height: 12em' });
  const status = h('div', { class: 'small' });
  const send = h('input', { type: 'text', size: 40, placeholder: 'text to send (\\n for a newline)' });
  const listenBtn = h('button', {}, 'Listen');
  let listening = false, t0 = null, line = null;

  // bytes as they come: a new line on \n, each line stamped with the probe's time of its first byte
  const take = ev => {
    if (ev.kind !== 'uart') return;
    if (t0 === null) t0 = ev.ts_us;
    for (const ch of ev.text) {
      if (!line) {
        line = h('div', {}, h('span', { class: 'small' }, `${(((ev.ts_us - t0) >>> 0) / 1e6).toFixed(6)} s  `), '');
        out.append(line);
      }
      if (ch === '\n') { line = null; continue; }
      if (ch !== '\r') line.lastChild.textContent += ch;
    }
    if (ev.drops) out.append(h('div', { class: 'fail' }, `(${ev.drops} bytes dropped by the probe)`));
    out.scrollTop = out.scrollHeight;
  };
  const args = () => ({ port: port.value, baud: baud.value });

  const listen = async () => {
    listening = true;
    listenBtn.textContent = 'Stop';
    status.textContent = 'listening (anything since the last read first)';
    let r = await session.run('uart read', { ...args(), since: 'last read' }, { onEvent: take });
    if (r.ok) r = await session.run('uart read', { ...args(), seconds: 3600 }, { onEvent: take });
    listening = false;
    listenBtn.textContent = 'Listen';
    status.textContent = r.ok ? 'stopped' : errText(r);
  };

  const bootLog = async () => {
    if (listening) session.cancel();
    out.append(h('div', { class: 'cmd' }, '--- reset, boot log ---'));
    t0 = null;
    line = null;
    const r = await session.run('uart reset-capture', { ...args(), seconds: 2 }, { onEvent: take });
    status.textContent = r.ok ? `boot log: ${(r.result.bytes ?? '')} ${r.result.bytes !== undefined ? 'bytes' : ''} (times from its first byte)` : errText(r);
  };

  const doSend = async () => {
    const text = send.value.replace(/\\n/g, '\n').replace(/\\r/g, '\r');
    const r = await session.run('uart send', { text, ...args() });
    status.textContent = r.ok ? `sent ${text.length} bytes` : errText(r);
  };

  listenBtn.onclick = () => (listening ? session.cancel() : listen());
  send.onkeydown = e => { if (e.key === 'Enter') doSend(); };
  el.append(h('h2', {}, 'UART'),
    h('div', { class: 'row' }, port, baud, listenBtn, cmdButton(session, 'boot log (reset)', 'uart reset-capture', bootLog),
      h('button', { onclick: () => { out.innerHTML = ''; t0 = null; line = null; } }, 'clear')),
    status, out, h('div', { class: 'row' }, send, cmdButton(session, 'send', 'uart send', doSend)),
    h('p', { class: 'small' }, 'From the probe\'s UART tap on Dory\'s own interface (not the USB serial ports), with its microsecond clock. The session holds the tap from its start, so nothing that came between requests is lost.'));
  return { hidden: () => { if (listening) session.cancel(); } };
}
