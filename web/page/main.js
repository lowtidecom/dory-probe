// The Dory page (docs/148 step W1). Query: ?serial=SERIAL (default the F429's Dory); ?fake=MODE (fake-usb.js, a
// fake WebUSB Dory: no hardware); ?bench=NAME (the lib's own fake bench, `--fake NAME` on every command: no USB
// at all); ?cmds=info,scan --swd-only (run those in turn once connected); ?report=1 (POST the results to
// serve.py's /report); ?run=ID (tags the report); ?release=1 (close the device after the list, so a native dory
// can open it); ?nodevice=1 (run the list with no device, to see the commands say so).
import { F429_DORY, FILTER, findGranted } from './bridge.js';
import { installFake } from './fake-usb.js';
import { Dory, describe, jspiPresent } from './dory.js';

const q = new URLSearchParams(location.search);
const serial = q.get('serial') || F429_DORY;
const fake = q.get('fake');
const bench = q.get('bench');
const cmds = (q.get('cmds') || '').split(',').map(s => s.trim()).filter(Boolean);
const report = q.get('report') === '1';
const release = q.get('release') === '1';
const nodevice = q.get('nodevice') === '1';
const $ = id => document.getElementById(id);

function log(s) {
  console.log(s);
  $('log').textContent += s + '\n';
}

function show(argv, r) {
  const o = $('out');
  const head = document.createElement('div');
  head.className = 'cmd';
  head.textContent = `$ dory ${argv.join(' ')}`;
  o.append(head);
  for (const [err, line] of r.out) {
    const d = document.createElement('div');
    d.className = err ? 'err' : '';
    d.textContent = line;
    o.append(d);
  }
  const tail = document.createElement('div');
  tail.className = r.code ? 'fail' : 'ok';
  tail.textContent = `exit ${r.code}, ${r.ms} ms`;
  o.append(tail);
  o.scrollTop = o.scrollHeight;
}

$('serial').textContent = serial;
const env = {
  browser: navigator.userAgentData ? navigator.userAgentData.brands.map(b => `${b.brand} ${b.version}`).join(', ') : navigator.userAgent,
  jspi: jspiPresent(),
  webusb: 'usb' in navigator,
  fake: fake || null,
  bench: bench || null,
};
$('env').textContent = `JSPI: ${env.jspi}; WebUSB: ${env.webusb}; ${env.browser}`;
if (fake) installFake(fake, serial);

let dory = null;
let connected = null;

async function connect(dev) {
  try {
    const claimed = await dory.connect(dev);
    connected = { usb: describe(dev), claimed };
    log(`device: ${dev.productName} ${dev.serialNumber} (bcdDevice ${dev.deviceVersionMajor}.${dev.deviceVersionMinor}.${dev.deviceVersionSubminor}), interfaces ${JSON.stringify(claimed)} claimed`);
    $('state').textContent = `connected: ${dev.productName} ${dev.serialNumber}`;
  } catch (e) {
    connected = { error: `${e.name}: ${e.message}` };
    log(`open: ${e.name}: ${e.message}`);
  }
}

async function run(line) {
  const argv = line.split(/\s+/).filter(Boolean);
  if (bench) argv.push('--fake', bench);
  for (const b of document.querySelectorAll('button.c')) b.disabled = true;
  const r = await dory.run(argv);
  for (const b of document.querySelectorAll('button.c')) b.disabled = false;
  show(argv, r);
  return { argv, ...r };
}

async function runList() {
  const results = [];
  for (const c of cmds) results.push(await run(c));
  const result = { run: q.get('run'), serial, env, connected, results };
  window.doryResult = result;
  if (release) {
    await dory.disconnect();
    $('state').textContent = 'closed (release=1): the native dory can open it';
  }
  if (report) {
    try {
      await fetch('/report', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(result) });
    } catch (e) {
      log(`report: ${e.message}`);
    }
  }
}

async function start() {
  if (!env.jspi) {
    log('no JSPI in this browser (WebAssembly.Suspending is missing): Chrome 137 or later');
    if (report) await fetch('/report', { method: 'POST', body: JSON.stringify({ run: q.get('run'), env, error: 'no JSPI' }) });
    return;
  }
  dory = await Dory.load(log);
  for (const b of document.querySelectorAll('button.c')) {
    b.disabled = false;
    b.onclick = () => run(b.dataset.cmd);
  }
  if (!bench && !nodevice && env.webusb) {
    const dev = await findGranted(serial);
    if (dev) await connect(dev);
    else {
      log(`${serial} not granted yet: click Connect and pick the Dory`);
      // serve.py --check says so in the terminal, and keeps waiting
      if (report && cmds.length) fetch('/report', { method: 'POST', body: JSON.stringify({ run: q.get('run'), waiting: 'not granted yet: click Connect in Chrome and pick the Dory' }) });
    }
  }
  if (cmds.length && (bench || connected || nodevice)) await runList();
}

$('grant').onclick = async () => {
  try {
    // the serial in the filter keeps every other probe out of the chooser (the MPC5606BK's Dory among them)
    const dev = await navigator.usb.requestDevice({ filters: [{ ...FILTER, serialNumber: serial }] });
    await connect(dev);
    if (cmds.length) await runList();
  } catch (e) {
    log(`chooser: ${e.name}: ${e.message}`);
  }
};

start();
