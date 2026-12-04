// The console: any command of the table, typed as on the command line, its lines as they come (the session's
// `"lines": true`), a Stop for a long one, and the files it wrote as downloads. The quick buttons are the W1 ones
// and the everyday reads.
import { h, cmdButton } from '../ui.js';
import { Files } from '../files.js';

const QUICK = ['info', 'pads', 'scan', 'doctor', 'check', 'halt', 'go', 'regs', 'why', 'faults', 'lock status', 'uart selftest'];

// "watch 0x20000000 --seconds 5" -> command and words, by the table's longest match
export function split(session, line) {
  const w = line.trim().split(/\s+/).filter(Boolean);
  let best = 0;
  if (session.table) {
    for (let n = 1; n <= w.length; n++) {
      if (session.table.has(w.slice(0, n).join(' '))) best = n;
    }
  }
  if (!best) best = w.findIndex(x => x.startsWith('-')) === -1 ? w.length : w.findIndex(x => x.startsWith('-'));
  return { command: w.slice(0, best).join(' '), words: w.slice(best) };
}

export function mount(el, { session, log }) {
  const out = h('div', { class: 'out' });
  const input = h('input', { type: 'text', class: 'cmdline', placeholder: 'a dory command, as on the command line: peek 0x20000000', spellcheck: 'false' });
  const stop = h('button', { disabled: true, onclick: () => session.cancel() }, 'Stop');
  const runBtn = h('button', {}, 'Run');
  const run = async line => {
    const { command, words } = split(session, line);
    if (!command) return;
    // a block per command, made now: a command that waits its turn keeps its lines under its own head
    const block = h('div', { class: 'block' }, h('div', { class: 'cmd' }, `$ dory ${line.trim()}`));
    out.append(block);
    const show = (cls, text) => {
      block.append(h('div', { class: cls }, text));
      out.scrollTop = out.scrollHeight;
    };
    const r = await session.run(command, words, {
      lines: true,
      onEvent: ev => {
        if (ev.kind === 'line') show(ev.stderr ? 'err' : '', ev.text);
      },
      onFile: f => {
        const a = h('a', { href: '#' }, `download ${f.name} (${f.bytes.length} bytes)`);
        a.onclick = e => { e.preventDefault(); Files.download(f.name, f.bytes); };
        block.append(h('div', { class: 'file' }, 'wrote ', a));
      },
    });
    show(r.exit ? 'fail' : 'ok', `exit ${r.exit ?? (r.ok ? 0 : 1)}, ${r.elapsed_ms ?? '?'} ms`);
    return r;
  };
  runBtn.onclick = () => run(input.value);
  input.onkeydown = e => { if (e.key === 'Enter') run(input.value); };
  session.onChange(s => { stop.disabled = !s.busy; });
  const quick = h('div', { class: 'quick' }, QUICK.map(c => cmdButton(session, c, c, () => run(c))));
  el.append(h('h2', {}, 'Console'),
    h('p', { class: 'small' }, 'The native dory\'s own commands, in this page\'s session: the clock is found once, a halt stays a halt, breakpoints stay set. Long commands (watch, capture, uart read) show their lines as they come; Stop ends one early.'),
    quick, h('div', { class: 'row' }, input, runBtn, stop), out);
  return { run };
}
