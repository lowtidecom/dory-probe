// The Dory bench page (docs/148 W1, docs/152 W3 on). One session, two transports (docs/152 §152.4): WebUSB with
// the whole dory in wasm (transport-usb.js), or a WebSocket to a native `dory serve --ws` (transport-ws.js).
// Views are ES modules under views/, each `mount(el, ctx)`, loaded when first opened (Q5: no build step).
//
// Query: ?serial=SERIAL (the Dory asked for; default the F429's); ?bench=NAME (a fake bench of the lib, no USB);
// ?fake=MODE (fake-usb.js: a fake WebUSB Dory); ?ws=PORT (the native dory serve on localhost:PORT);
// ?view=NAME (open that view); ?max_level=LEVEL (the session goes no higher); ?test=ID (serve.py --test: test.js).
import { F429_DORY, FILTER, findGranted } from './bridge.js';
import { installFake } from './fake-usb.js';
import { UsbTransport, describe, jspiPresent } from './transport-usb.js';
import { Session } from './session.js';
import { Files, filesView } from './files.js';
import { h, lockBadge } from './ui.js';

const q = new URLSearchParams(location.search);
const serial = q.get('serial') || F429_DORY;
const $ = id => document.getElementById(id);

function log(s) {
  console.log(s);
  const l = $('log');
  if (l) l.textContent += s + '\n';
}

// name, label, module
export const VIEWS = [
  ['console', 'Console', './views/console.js'],
  ['memory', 'Memory', './views/memory.js'],
  ['registers', 'Registers', './views/registers.js'],
  ['core', 'Core', './views/core.js'],
  ['breakpoints', 'Breakpoints', './views/breakpoints.js'],
  ['uart', 'UART', './views/uart.js'],
  ['flash', 'Flash', './views/flash.js'],
  ['wiring', 'Wiring', './views/wiring.js'],
  // docs/153's logic analyser: the probe's own pins captured, drawn and decoded
  ['logic', 'Logic', './views/logic.js'],
  // the package and boundary-scan pin view is d152-pkg's (docs/152 W8): views/package.js, same mount(el, ctx)
  ['package', 'Package', './views/package.js'],
  ['files', 'Files', null],
];

export const env = {
  browser: navigator.userAgentData ? navigator.userAgentData.brands.map(b => `${b.brand} ${b.version}`).join(', ') : navigator.userAgent,
  jspi: jspiPresent(),
  webusb: 'usb' in navigator,
};

class App {
  constructor() {
    this.views = new Map();
    this.current = null;
  }

  async start() {
    if (q.get('test')) {
      const t = await import('./test.js');
      return t.run(q.get('test'), log);
    }
    $('env').textContent = `JSPI: ${env.jspi}; WebUSB: ${env.webusb}; ${env.browser}`;
    if (q.get('ws')) {
      const { WsTransport } = await import('./transport-ws.js');
      this.transport = await WsTransport.connect(`ws://127.0.0.1:${q.get('ws')}`, log);
    } else {
      if (!env.jspi) {
        $('state').textContent = 'no JSPI in this browser (WebAssembly.Suspending is missing): Chrome 137 or later, or a native dory serve --ws PORT and ?ws=PORT';
        return;
      }
      if (q.get('fake')) installFake(q.get('fake'), serial);
      this.transport = await UsbTransport.load(log);
    }
    this.session = new Session(this.transport, log);
    this.files = new Files(this.session, log);
    this.session.onFile = f => Files.download(f.name, f.bytes);
    $('corner').append(lockBadge(this.session));
    this.nav();
    this.connectUi();
    await this.autoconnect();
    await this.show(q.get('view') || 'console');
  }

  ctx() {
    return { session: this.session, files: this.files, log, app: this };
  }

  nav() {
    const n = $('nav');
    for (const [name, label] of VIEWS) {
      n.append(h('button', { 'data-view': name, onclick: () => this.show(name) }, label));
    }
  }

  async show(name) {
    for (const b of $('nav').children) b.classList.toggle('on', b.dataset.view === name);
    for (const [, v] of this.views) v.el.hidden = true;
    let v = this.views.get(name);
    if (!v) {
      const el = h('section', { class: 'view' });
      $('views').append(el);
      v = { el };
      this.views.set(name, v);
      const spec = VIEWS.find(x => x[0] === name);
      if (!spec) {
        el.textContent = `no view ${name}`;
      } else if (name === 'files') {
        filesView(el, this.files);
      } else {
        try {
          const m = await import(spec[2]);
          v.api = m.mount(el, this.ctx());
        } catch (e) {
          el.append(h('h2', {}, spec[1]), h('p', { class: 'placeholder' }, name === 'package'
            ? 'The package and boundary-scan pin view (docs/152 W8) is being built in its own session; it lands here.'
            : `Not loaded: ${e.message}`));
        }
      }
    }
    v.el.hidden = false;
    this.current = name;
    if (v.api && v.api.shown) v.api.shown();
    for (const [n, o] of this.views) if (n !== name && o.api && o.api.hidden) o.api.hidden();
  }

  connectUi() {
    if (this.transport.kind === 'ws') this.probePicker();
    const bench = $('bench');
    bench.onchange = () => this.openSession({ fake: bench.value || null });
    $('grant').onclick = async () => {
      if (this.transport.kind !== 'webusb') return this.openSession({ probe: q.get('serial') });
      try {
        // the serial in the filter keeps every other probe out of the chooser (the MPC5606BK's Dory among them)
        const dev = await navigator.usb.requestDevice({ filters: [{ ...FILTER, serialNumber: serial }] });
        await this.transport.connect(dev);
        await this.openSession({});
      } catch (e) {
        log(`chooser: ${e.name}: ${e.message}`);
      }
    };
    $('disconnect').onclick = async () => {
      await this.session.close();
      if (this.transport.disconnect) await this.transport.disconnect();
      $('state').textContent = 'closed: the native dory can open the probe';
    };
  }

  // with dory serve --ws: the probes on that computer, to pick one (each tab holds its own session)
  async probePicker() {
    const sel = h('select', { id: 'probe', title: 'the probes dory serve sees (dory list)' });
    $('grant').textContent = 'Open';
    $('grant').before(sel);
    let list = [];
    try {
      list = (await this.transport.list()).probes || [];
    } catch (e) {
      log(`list: ${e.message}`);
    }
    for (const p of list) {
      const s = p.serial || p.found?.serial || '';
      sel.append(h('option', { value: s, selected: s === (q.get('serial') || serial) }, `${s} ${p.product || ''}`));
    }
    if (!list.length) sel.append(h('option', { value: '' }, '(no probes: a fake bench, then)'));
    $('grant').onclick = () => this.openSession({ probe: sel.value || null });
  }

  async openSession(o) {
    $('state').textContent = 'opening a session...';
    try {
      const f = await this.session.open({ ...o, maxLevel: q.get('max_level') });
      $('state').textContent = f.said[0];
      $('state').title = f.said.join('\n');
      await this.files.usePart(f.part && (f.part.name || f.part));
    } catch (e) {
      $('state').textContent = `no session: ${e.message}${e.hint ? ` (${e.hint})` : ''}`;
    }
  }

  async autoconnect() {
    const fake = q.get('bench');
    if (fake) {
      $('bench').value = fake;
      return this.openSession({ fake });
    }
    if (this.transport.kind === 'ws') return q.get('serial') ? this.openSession({ probe: q.get('serial') }) : undefined;
    if (!env.webusb) return;
    const dev = await findGranted(serial);
    if (!dev) {
      $('state').textContent = `${serial} not granted yet: Connect, and pick the Dory`;
      return;
    }
    const claimed = await this.transport.connect(dev);
    log(`device: ${dev.productName} ${dev.serialNumber}, interfaces ${JSON.stringify(claimed)} claimed (${JSON.stringify(describe(dev))})`);
    return this.openSession({});
  }
}

const app = new App();
window.doryApp = app;
app.start().catch(e => log(`start: ${e.stack || e}`));
