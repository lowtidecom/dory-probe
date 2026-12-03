// Files in and out (docs/152 §152.2 items 4 and 5). A file the user picks (a BSDL, an ELF, an image, a stub, an
// SVD) is kept in the browser's own storage (OPFS), in a folder for the part it was picked for, and handed to the
// session under its name, so `--bsdl STM32F429.bsd` works as natively. Nothing is uploaded anywhere. A file a
// command writes (`--out`, `bs write-bsdl`) comes back as a download.
//
// Folders: `dory-files/<part>/<name>`; `any` for a file picked with no part known.

const ROOT = 'dory-files';

async function dir(part, create) {
  const root = await navigator.storage.getDirectory();
  const top = await root.getDirectoryHandle(ROOT, { create: true });
  return top.getDirectoryHandle(part || 'any', { create });
}

function safe(name) {
  return name.replace(/[\\/:*?"<>|]/g, '_');
}

export class Files {
  constructor(session, log) {
    this.s = session;
    this.log = log;
    this.part = null;
    this.have = new Map(); // name -> {part, size}
    this.listeners = new Set();
    this.opfs = !!(navigator.storage && navigator.storage.getDirectory);
  }

  onChange(f) {
    this.listeners.add(f);
  }

  changed() {
    for (const f of this.listeners) f(this);
  }

  // Load what was kept for `part` (and `any`) into the session's transport
  async usePart(part) {
    this.part = part || null;
    if (!this.opfs) return;
    for (const p of ['any', ...(part ? [part] : [])]) {
      let d;
      try { d = await dir(p, false); } catch (e) { continue; }
      for await (const [name, h] of d.entries()) {
        if (h.kind !== 'file') continue;
        const b = new Uint8Array(await (await h.getFile()).arrayBuffer());
        await this.give(name, b, p);
      }
    }
    this.changed();
  }

  async give(name, bytes, part) {
    const t = this.s.t;
    if (t.putFile) await t.putFile(name, bytes);
    this.have.set(name, { part, size: bytes.length });
  }

  // A picked File (from <input type=file>), kept for the part
  async add(file, part = this.part) {
    const bytes = new Uint8Array(await file.arrayBuffer());
    const name = safe(file.name);
    if (this.opfs) {
      try {
        const d = await dir(part, true);
        const h = await d.getFileHandle(name, { create: true });
        const w = await h.createWritable();
        await w.write(bytes);
        await w.close();
      } catch (e) {
        this.log(`OPFS: ${e.message} (the file is used, not kept)`);
      }
    }
    await this.give(name, bytes, part || 'any');
    this.changed();
    return name;
  }

  async remove(name) {
    const f = this.have.get(name);
    if (!f) return;
    if (this.opfs) {
      try { await (await dir(f.part, false)).removeEntry(name); } catch (e) { /* not kept */ }
    }
    const t = this.s.t;
    if (t.removeFile) await t.removeFile(name);
    this.have.delete(name);
    this.changed();
  }

  // A file to the user's downloads
  static download(name, bytes) {
    const url = URL.createObjectURL(new Blob([bytes]));
    const a = document.createElement('a');
    a.href = url;
    a.download = name;
    document.body.append(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 10000);
  }
}

// The Files panel: what is kept for this part, a picker, and remove
export function filesView(el, files) {
  el.innerHTML = `
    <h2>Files</h2>
    <p>Files a command takes (a BSDL for <code>bs</code>, an image for <code>flash</code>, an ELF for symbols, an SVD) are
    picked here once and kept in this browser's own storage for the part, never uploaded. A command names them by file
    name, as <code>--bsdl STM32F429.bsd</code>. Files a command writes come back as downloads.</p>
    <p><input type="file" id="f-pick" multiple> <span id="f-part"></span></p>
    <table class="grid"><thead><tr><th>name</th><th>bytes</th><th>kept for</th><th></th></tr></thead><tbody id="f-list"></tbody></table>`;
  const draw = () => {
    el.querySelector('#f-part').textContent = files.opfs ? `kept for part: ${files.part || 'any'}` : 'no OPFS in this browser: picked files last until the page closes';
    const tb = el.querySelector('#f-list');
    tb.innerHTML = '';
    for (const [name, f] of files.have) {
      const tr = document.createElement('tr');
      tr.innerHTML = `<td><code></code></td><td>${f.size}</td><td>${f.part}</td><td><button>remove</button></td>`;
      tr.querySelector('code').textContent = name;
      tr.querySelector('button').onclick = () => files.remove(name);
      tb.append(tr);
    }
  };
  el.querySelector('#f-pick').onchange = async e => {
    for (const f of e.target.files) await files.add(f);
    e.target.value = '';
  };
  files.onChange(draw);
  draw();
}
