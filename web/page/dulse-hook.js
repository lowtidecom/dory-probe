// Where dulse comes in (docs/152 Q6): its wasm build gives the disassembly (Thumb, VLE, Xtensa, RV32) and
// `dulsec check` before a flash, loaded only when a view asks. The module is d152-dulse-wasm's work; until it lands
// this says so and the views show a placeholder. Nothing here decodes an instruction itself.
//
// The shape the views expect (adapt here when the module lands, not in the views):
//   loadDulse() -> {version, disasm(arch, bytes, addr) -> [{addr, bytes, text}], check(image, {part, name}) -> {ok, findings}}

let loading = null;

export function loadDulse() {
  if (!loading) {
    loading = import('./dulse.js')
      .then(m => m.loadDulse())
      .catch(e => {
        loading = null;
        throw new Error(`dulse's wasm module isn't in the page yet (docs/152 Q6, being built in its own session): ${e.message}`);
      });
  }
  return loading;
}
