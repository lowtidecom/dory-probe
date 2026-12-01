// The spike's page. Query: ?serial=SERIAL (default the F429's Dory), ?fake=MODE (fake-usb.js: no
// hardware, runs at once), ?report=1 (POST the results to serve.py's /report).
import { F429_DORY, FILTER, findGranted } from './bridge.js';
import { installFake } from './fake-usb.js';
import { jspiPresent, runJspi } from './jspi.js';
import { runWorkers } from './workers.js';
import { describe } from './wasmio.js';

const q = new URLSearchParams(location.search);
const serial = q.get('serial') || F429_DORY;
const fake = q.get('fake');
const report = q.get('report') === '1';
const $ = id => document.getElementById(id);

const lines = [];
function log(s) {
  lines.push(s);
  $('log').textContent = lines.join('\n');
}

$('serial').textContent = serial;
const ua = navigator.userAgentData ? navigator.userAgentData.brands.map(b => `${b.brand} ${b.version}`).join(', ') : navigator.userAgent;
const env = {
  browser: ua,
  user_agent: navigator.userAgent,
  jspi: jspiPresent(),
  cross_origin_isolated: self.crossOriginIsolated,
  webusb: 'usb' in navigator,
  fake: fake || null,
};
$('env').textContent = `JSPI: ${env.jspi}; cross-origin isolated: ${env.cross_origin_isolated}; WebUSB: ${env.webusb}; ${ua}`;

function show(id, r) {
  const el = $(id);
  el.textContent = JSON.stringify(r, null, 2);
  el.className = r.dap_info ? 'ok' : 'fail';
}

let running = false;
async function runBoth() {
  if (running) return;
  running = true;
  $('run').disabled = true;
  const dev = await findGranted(serial);
  if (!dev) {
    log(`${serial} not granted yet: click Grant`);
    running = false;
    return;
  }
  log(`device: ${dev.productName} ${dev.serialNumber} (bcdDevice ${dev.deviceVersionMajor}.${dev.deviceVersionMinor}.${dev.deviceVersionSubminor})`);
  const t0 = performance.now();
  const jspi = await runJspi(dev, log);
  const t1 = performance.now();
  show('jspi', jspi);
  const workers = await runWorkers(serial, fake, log);
  const t2 = performance.now();
  show('workers', workers);
  const result = { run: q.get('run'), serial, env, usb: describe(dev), jspi, jspi_ms: Math.round(t1 - t0), workers, workers_ms: Math.round(t2 - t1), log: lines };
  window.doryResult = result;
  if (report) {
    try {
      await fetch('/report', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(result) });
    } catch (e) {
      log(`report: ${e.message}`);
    }
  }
  $('run').disabled = false;
  running = false;
}

$('grant').onclick = async () => {
  try {
    // the serial in the filter keeps every other probe out of the chooser (the MPC5606BK's Dory among them)
    await navigator.usb.requestDevice({ filters: [{ ...FILTER, serialNumber: serial }] });
    await runBoth();
  } catch (e) {
    log(`chooser: ${e.name}: ${e.message}`);
  }
};
$('run').onclick = runBoth;

if (fake) {
  installFake(fake, serial);
  runBoth();
} else if (!env.webusb) {
  log('no navigator.usb: this needs Chrome or Edge');
} else {
  // granted before (one click, once per origin): run straight away
  findGranted(serial).then(d => {
    if (d) runBoth();
    else log('not granted yet: click Grant and pick the Dory');
  });
}
