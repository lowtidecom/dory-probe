// Where dulse comes in (docs/152 Q6): its wasm build gives the disassembly (Thumb, VLE, Xtensa, RV32) and
// `dulsec check` before a flash, loaded only when a view asks. The module is d152-dulse-wasm's (dulse
// scripts/wasm-demo/dory/, its WASM-DORY.md): `dulse.js`, `wasi.js`, `tar.js`, `dulsec.wasm` and a hw bundle per
// board (`bundles/<board>.tar`), copied into `web/page/dulse/` from a dulse build (not in this repository: the
// wasm alone is 29 MB, and .gitignore keeps the folder out). Until those are in the page this says so, and the views
// show a placeholder. Nothing here decodes an instruction or checks an image itself.
//
// The views call one shape, adapted here from the module's:
//   loadDulse() -> {version, disasm(arch, bytes, addr, {elf}) -> [{addr, text, ok, where}],
//                   check(image, {part, name}) -> {ok, code, findings, report}}
//
// The module has no version of its own: the page shows `dulse/version.txt` (written beside the wasm when it's
// copied in) or 'version not recorded'.

// Dory's part file -> dulse's board, whose bundle `check` reads (WASM-DORY.md Q1: proposed to ask the user; until
// there's a picker these are the two bench boards)
export const BOARD = { stm32f42x: 'nucleo-f429zi', stm32f40x: 'custom-f407vg' };

let loading = null;
const tars = new Map();

async function bundle(board) {
  if (!tars.has(board)) {
    const r = await fetch(`dulse/bundles/${board}.tar`);
    if (!r.ok) throw new Error(`no dulse bundle for ${board} in the page (dulse/bundles/${board}.tar: ${r.status})`);
    tars.set(board, new Uint8Array(await r.arrayBuffer()));
  }
  return tars.get(board);
}

async function adapt(m) {
  const d = await m.load(new URL('dulse/dulsec.wasm', import.meta.url));
  let version = 'version not recorded';
  try {
    const v = await fetch('dulse/version.txt');
    if (v.ok) version = (await v.text()).trim();
  } catch (e) { /* none */ }
  return {
    version,
    async disasm(arch, bytes, addr, opts = {}) {
      const r = await d.disasm(bytes, addr, arch, opts.elf ? { elf: opts.elf } : {});
      return (r.lines || []).filter(l => l.addr !== undefined).map(l => ({
        addr: typeof l.addr === 'string' ? parseInt(l.addr, 16) : l.addr,
        text: `${l.hex || ''}  ${l.text}`,
        ok: l.ok !== false,
        where: l.function ? `${l.function}${l.offset ? `+0x${l.offset.toString(16)}` : ''}${l.file ? ` ${l.file}:${l.line}` : ''}` : '',
      }));
    },
    async check(image, { part, name }) {
      const board = BOARD[part];
      if (!board) throw new Error(`no dulse board for part ${part || '(none picked)'}: dulsec check needs a board`);
      const r = await d.check(image, { board, hw: await bundle(board) });
      const diags = (r.report && (r.report.diagnostics || r.report.findings)) || [];
      const findings = diags.map(x => (typeof x === 'string' ? x : [x.code, x.severity, x.message].filter(Boolean).join(' ')));
      if (r.trap || r.oom) findings.push(`dulsec stopped: ${r.trap || 'out of memory'}`);
      return { ok: r.code === 0, code: r.code, findings, report: r.report, board, name };
    },
  };
}

export function loadDulse() {
  if (!loading) {
    loading = import('./dulse/dulse.js')
      .then(adapt)
      .catch(e => {
        loading = null;
        throw new Error(`dulse's wasm module isn't in the page yet (docs/152 Q6; d152-dulse-wasm's, waiting to land on dulse main): ${e.message}`);
      });
  }
  return loading;
}
