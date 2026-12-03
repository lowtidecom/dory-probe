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
  const t = step.kind === 'usb' ? null : await UsbTransport.load(log);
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
    await t.connect(dev);
    const s = new Session(t, log);
    const o = await open(s, {});
    const res = { open: o.error ? { error: o.error } : { said: o.facts.said, level: o.facts.level }, results: [] };
    if (!o.error) for (const c of step.commands) res.results.push(await lines(t, s, c));
    s.close();
    await t.disconnect();
    return res;
  }
  for (const f of step.files || []) await t.putFile(f, await fileFrom(f));
  const s = new Session(t, log);
  const o = await open(s, { fake: step.bench });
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

export async function run(id, log) {
  const plan = await (await fetch(`/plan/${encodeURIComponent(id)}`)).json();
  const results = [];
  for (const step of plan.steps) {
    let r;
    try {
      r = await runStep(step, log);
    } catch (e) {
      r = { error: `${e.name}: ${e.message}` };
    }
    results.push({ name: step.name, ...r });
    document.title = `${results.length}/${plan.steps.length}`;
  }
  await fetch('/report', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ run: id, env, results }) });
}
