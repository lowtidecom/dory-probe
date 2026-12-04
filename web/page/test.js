// serve.py --test's side in the page (docs/152 §152.6). The plan comes from serve.py (/plan/ID), every step runs
// through the page's Session (the one the views use), and the results go back to /report. serve.py compares them
// with the native dory on the same fake, line for line, and checks the timings.
//
// Steps:
//   lines   a fresh session on a fake bench, one request with "lines": the command line's exit code and lines
//   seq     one session, several requests in turn (what a session keeps between them); the facts after
//   live    a long request: when its first event came against when its answer did
//   cancel  a long request stopped from the page after its first event: how long the stop took
//   usb     the fake WebUSB Dory (fake-usb.js) in a mode: a session on it, then requests
//   real    the real Dory granted to this browser (serve.py --check), let go after
import { installFake } from './fake-usb.js';
import { UsbTransport } from './transport-usb.js';
import { Session } from './session.js';
import { env } from './main.js';

async function fileFrom(name) {
  const r = await fetch(`/testdata/${encodeURIComponent(name)}`);
  if (!r.ok) throw new Error(`testdata ${name}: ${r.status}`);
  return new Uint8Array(await r.arrayBuffer());
}

async function lines(t, s, step) {
  const t0 = performance.now();
  const events = [];
  const written = [];
  const r = await s.run(step.command, step.words || [], {
    lines: true,
    onEvent: e => events.push(e.kind),
    onFile: f => written.push({ name: f.name, hex: [...f.bytes].map(b => b.toString(16).padStart(2, '0')).join('') }),
  });
  return { code: r.exit, out: r.lines || [], ms: Math.round(performance.now() - t0), ok: r.ok, error: r.error || null, events: events.length, written };
}

async function open(s, opts) {
  try {
    return { facts: await s.open(opts) };
  } catch (e) {
    return { error: e.message };
  }
}

async function runStep(step, log) {
  // a WebSocket step needs no wasm (Firefox has no JSPI to load it with)
  const t0 = step.kind === 'usb' ? null : step.ws ? { log } : await UsbTransport.load(log);
  if (step.kind === 'usb') {
    const dev = installFake(step.mode, step.serial);
    const tu = await UsbTransport.load(log);
    if (step.mode !== 'none') await tu.connect(dev);
    const s = new Session(tu, log);
    const o = await open(s, {});
    const res = { open: o.error ? { error: o.error } : { said: o.facts.said, level: o.facts.level }, results: [] };
    if (!o.error) for (const c of step.commands) res.results.push(await lines(tu, s, c));
    return res;
  }
  if (step.kind === 'real') {
    // the Dory itself (serve.py --check): the grant from an earlier Connect, then the device let go for native
    const { findGranted } = await import('./bridge.js');
    const dev = await findGranted(step.serial);
    if (!dev) return { open: { error: 'not granted: open the page once and click Connect' } };
    await t0.connect(dev);
    const s = new Session(t0, log);
    const o = await open(s, {});
    const res = { open: o.error ? { error: o.error } : { said: o.facts.said, level: o.facts.level }, results: [] };
    if (!o.error) for (const c of step.commands) res.results.push(await lines(t0, s, c));
    s.close();
    await t0.disconnect();
    return res;
  }
  if (step.kind === 'w4') return w4(t0, step, log);
  if (step.kind === 'flash') return flashStep(t0, step, log);
  if (step.kind === 'wiring') return wiringStep(t0, step, log);
  if (step.kind === 'dulse') return dulseStep(step);
  const b = await bench(t0, step);
  if (b.error) return { open: { error: b.error } };
  const t = b.t;
  for (const f of step.files || []) await t.putFile(f, await fileFrom(f));
  const s = new Session(t, log);
  const o = await open(s, b.openWith);
  if (o.error) return { open: { error: o.error } };
  if (step.kind === 'lines') return lines(t, s, step);
  if (step.kind === 'seq') {
    const results = [];
    for (const c of step.commands) results.push(await lines(t, s, c));
    const f = await s.run('session', {});
    return { results, facts: f.result };
  }
  if (step.kind === 'live' || step.kind === 'cancel') {
    const t0 = performance.now();
    let first = null, cancelAt = null;
    const r = await s.run(step.command, step.words || [], {
      lines: true,
      onEvent: e => {
        if (e.kind !== 'sample' && e.kind !== 'uart') return;
        if (first === null) {
          first = performance.now() - t0;
          if (step.kind === 'cancel') {
            setTimeout(() => { cancelAt = performance.now() - t0; s.cancel(); }, step.after_ms || 300);
          }
        }
      },
    });
    const end = performance.now() - t0;
    return { first_event_ms: first, answer_ms: end, cancel_ms: cancelAt, stop_ms: cancelAt === null ? null : end - cancelAt, ok: r.ok, code: r.exit, warnings: r.warnings, result: r.result };
  }
  return { error: `no step kind ${step.kind}` };
}

// docs/152 W4's bench check: the memory view itself, on the real Dory (or a fake bench): its bytes for a range,
// then live mode, counting the changes it shows
// The transport a bench step runs on: the WebSocket to a native `dory serve --ws` (step.ws, the probe by serial), or
// this browser's WebUSB grant for step.serial, or the wasm's fake bench. {t, error, openWith}
async function bench(t, step) {
  if (step.ws) {
    const { WsTransport } = await import('./transport-ws.js');
    return { t: await WsTransport.connect(`ws://127.0.0.1:${step.ws}`, t.log), openWith: { probe: step.serial || null, fake: step.bench || null } };
  }
  if (step.serial) {
    const { findGranted } = await import('./bridge.js');
    const dev = await findGranted(step.serial);
    if (!dev) return { error: 'not granted: open the page once and click Connect' };
    await t.connect(dev);
  }
  return { t, openWith: { fake: step.bench || null } };
}

async function w4(t0, step, log) {
  const b = await bench(t0, step);
  if (b.error) return { open: { error: b.error } };
  const t = b.t;
  const s = new Session(t, log);
  const o = await open(s, b.openWith);
  if (o.error) return { open: { error: o.error } };
  const { Files } = await import('./files.js');
  const files = new Files(s, log);
  const el = document.createElement('section');
  document.body.append(el);
  const m = await import('./views/memory.js');
  const api = m.mount(el, { session: s, files, log });
  const out = { reads: [] };
  for (const [a, n] of step.ranges) {
    const b = await api.test.read(a, n);
    out.reads.push({ addr: a, hex: b ? [...b].map(x => x.toString(16).padStart(2, '0')).join('') : null, status: api.test.status() });
  }
  // live: the first range, for step.live_s seconds
  await api.test.read(step.ranges[0][0], step.ranges[0][1]);
  api.test.live();
  const samples = [];
  const tl = performance.now();
  while (performance.now() - tl < step.live_s * 1000) {
    await new Promise(r => setTimeout(r, 250));
    samples.push({ ms: Math.round(performance.now() - tl), changed: api.test.changedCells(), status: api.test.status() });
  }
  api.test.stop();
  await s.run('session', {}); // waits for the watch to end (requests queue)
  out.live = samples;
  if (step.registers) {
    const el2 = document.createElement('section');
    document.body.append(el2);
    const rv = (await import('./views/registers.js')).mount(el2, { session: s, files, log });
    out.registers = await rv.test.open(step.registers);
  }
  if (step.core) {
    const el3 = document.createElement('section');
    document.body.append(el3);
    const cv = (await import('./views/core.js')).mount(el3, { session: s, files, log });
    out.core = await cv.test.refresh();
  }
  s.close();
  if (step.serial && !step.ws) await t.disconnect();
  if (step.ws) t.ws.close();
  return out;
}

// docs/152 W5: the flash view itself. An image (from /testdata, or made here: step.make = bytes of a pattern),
// planned, written by its plan's hash, verified, the option bytes read; and, with step.max_level, the same write
// refused by the session's level. On the real Dory (step.serial) or a fake bench.
async function flashStep(t0, step, log) {
  const b = await bench(t0, step);
  if (b.error) return { open: { error: b.error } };
  const t = b.t;
  const s = new Session(t, log);
  const o = await open(s, { ...b.openWith, maxLevel: step.max_level || null });
  if (o.error) return { open: { error: o.error } };
  const { Files } = await import('./files.js');
  const files = new Files(s, log);
  files.opfs = false; // a test's files aren't kept
  for (const [name, b64] of Object.entries(step.files || {})) {
    const bytes = Uint8Array.from(atob(b64), c => c.charCodeAt(0));
    await files.add(new File([bytes], name));
  }
  const el = document.createElement('section');
  document.body.append(el);
  const v = (await import('./views/flash.js')).mount(el, { session: s, files, log });
  const out = {};
  for (const name of step.images) {
    const r = { name, prepared: await v.test.prepare(name, step.at) };
    if (step.write) {
      if (step.max_level) {
        // the button is greyed out; the request itself is refused by the session too
        r.allows = s.allows('flash');
        const a = await s.run('flash', { file: name, addr: r.prepared.plan ? r.prepared.plan.addr : '0x08000000', commit: r.prepared.plan ? r.prepared.plan.hash : '0' });
        r.refused = a.error || null;
      } else {
        r.written = await v.test.write();
        r.verified = await v.test.verify();
      }
    }
    out[name] = r;
  }
  if (step.option_bytes) out.option_bytes = await v.test.optionBytes();
  s.close();
  if (step.serial && !step.ws) await t.disconnect();
  if (step.ws) t.ws.close();
  return out;
}

// docs/152 W6: doctor and pins find with their lines (for serve.py to hold against native), then the wiring view's
// own drawing of both
async function wiringStep(t0, step, log) {
  const b = await bench(t0, step);
  if (b.error) return { open: { error: b.error } };
  const t = b.t;
  const s = new Session(t, log);
  const o = await open(s, b.openWith);
  if (o.error) return { open: { error: o.error } };
  const out = { lines: {} };
  for (const c of step.commands) out.lines[[c.command, ...(c.words || [])].join(' ')] = await lines(t, s, c);
  const el = document.createElement('section');
  document.body.append(el);
  const v = (await import('./views/wiring.js')).mount(el, { session: s, log });
  out.doctor = await v.test.doctor();
  if (step.find) out.find = await v.test.find(step.find);
  s.close();
  if (step.serial && !step.ws) await t.disconnect();
  if (step.ws) t.ws.close();
  return out;
}

// dulse's module through dulse-hook.js (only when web/page/dulse/ has it): `dulsec check` of an image as the flash
// view runs it, and a disassembly window as the core view asks for one
async function dulseStep(step) {
  const { loadDulse } = await import('./dulse-hook.js');
  const d = await loadDulse();
  const img = Uint8Array.from(atob(step.elf), c => c.charCodeAt(0));
  const c = await d.check(img, { part: step.part, name: 'image.elf' });
  const lines = await d.disasm('thumb', img.subarray(step.window[0], step.window[0] + step.window[1]), step.window[2], { elf: img });
  return { version: d.version, check: { ok: c.ok, code: c.code, findings: c.findings.length, board: c.board }, disasm: lines.slice(0, 6) };
}

export async function run(id, log) {
  const plan = await (await fetch(`/plan/${encodeURIComponent(id)}`)).json();
  const results = [];
  for (const step of plan.steps) {
    // where the page is, for serve.py to say if it hangs
    fetch('/progress', { method: 'POST', body: JSON.stringify({ run: id, step: step.name }) }).catch(() => {});
    let r;
    try {
      r = await runStep(step, log);
    } catch (e) {
      r = { error: `${e.name}: ${e.message}` };
    } finally {
      // a real Dory is let go whatever happened: a tab that keeps it claimed locks out every later run (and native)
      if (step.serial && step.kind !== 'usb' && !step.ws) {
        try {
          const { findGranted } = await import('./bridge.js');
          const d = await findGranted(step.serial);
          if (d && d.opened) await d.close();
        } catch (e) { /* closed already */ }
      }
    }
    results.push({ name: step.name, ...r });
    document.title = `${results.length}/${plan.steps.length}`;
  }
  await fetch('/report', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ run: id, env, results }) });
}
