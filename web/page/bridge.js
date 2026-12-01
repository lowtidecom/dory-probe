// The USB side: one opened WebUSB device, its two vendor interfaces found by class, subclass and protocol
// (as host/src/usb.rs does), and bulk transfers with a timeout. WebUSB can't cancel a transfer, so an IN
// that times out stays pending and the next IN on that interface takes its data (the native host does the
// same since G6920).

export const IFACE_DAP = 0;  // CMSIS-DAP v2: 0xFF / 0x00 / 0x00
export const IFACE_DORY = 1; // Dory's own: 0xFF / 0x44 / 0x01
const WANT = [[0xff, 0x00, 0x00], [0xff, 0x44, 0x01]];

export const ERR_TIMEOUT = -1, ERR_STATUS = -2, ERR_THROWN = -3, ERR_NO_IFACE = -4;

export const F429_DORY = 'D63AAE3CF3F431C4';
export const FILTER = { vendorId: 0x2e8a, productId: 0x000c };

// The granted device with this serial (no chooser: getDevices only lists what was granted before)
export async function findGranted(serial) {
  const all = await navigator.usb.getDevices();
  return all.find(d => d.serialNumber === serial) || null;
}

export class Bridge {
  constructor(dev) {
    this.dev = dev;
    this.ifs = [];
    this.lastError = '';
  }

  async open() {
    const d = this.dev;
    await d.open();
    // Windows can't set a configuration (Chrome's usb_device_handle_win.cc says so), and the device
    // has one, so only ask when none is set
    if (d.configuration === null) await d.selectConfiguration(1);
    for (const [k, [c, s, p]] of WANT.entries()) {
      for (const itf of d.configuration.interfaces) {
        const a = itf.alternates[0];
        if (a.interfaceClass !== c || a.interfaceSubclass !== s || a.interfaceProtocol !== p) continue;
        const ep = dir => a.endpoints.find(e => e.type === 'bulk' && e.direction === dir);
        if (!ep('in') || !ep('out')) continue;
        await d.claimInterface(itf.interfaceNumber);
        this.ifs[k] = { n: itf.interfaceNumber, epIn: ep('in').endpointNumber, epOut: ep('out').endpointNumber, pending: null };
        break;
      }
    }
    return this.ifs.map(i => (i ? i.n : null));
  }

  async close() {
    try { await this.dev.close(); } catch (e) { /* closed already, or unplugged */ }
  }

  // the error for an interface the device hasn't got (k: IFACE_DAP or IFACE_DORY)
  missing(k) {
    return this.fail(ERR_NO_IFACE, k === IFACE_DORY
      ? 'the device has no Dory interface (vendor class, subclass 0x44, protocol 0x01): not Dory firmware, or older than it'
      : 'the device has no CMSIS-DAP v2 interface (vendor class, subclass 0, protocol 0)');
  }

  fail(code, text) {
    this.lastError = text;
    return { code };
  }

  async out(k, data) {
    const i = this.ifs[k];
    if (!i) return this.missing(k);
    try {
      const r = await this.dev.transferOut(i.epOut, data);
      if (r.status !== 'ok') return this.fail(ERR_STATUS, `transferOut: ${r.status}`);
      return { code: 0 };
    } catch (e) {
      return this.fail(ERR_THROWN, `transferOut: ${e.name}: ${e.message}`);
    }
  }

  async in(k, cap, ms) {
    const i = this.ifs[k];
    if (!i) return this.missing(k);
    if (!i.pending) i.pending = this.dev.transferIn(i.epIn, cap);
    let timer;
    const late = new Promise(res => { timer = setTimeout(() => res(null), ms); });
    let r;
    try {
      r = await Promise.race([i.pending, late]);
    } catch (e) {
      i.pending = null;
      return this.fail(ERR_THROWN, `transferIn: ${e.name}: ${e.message}`);
    } finally {
      clearTimeout(timer);
    }
    if (r === null) return this.fail(ERR_TIMEOUT, `transferIn: nothing within ${ms} ms`);
    i.pending = null;
    if (r.status !== 'ok') return this.fail(ERR_STATUS, `transferIn: ${r.status}`);
    return { code: 0, data: new Uint8Array(r.data.buffer, r.data.byteOffset, r.data.byteLength) };
  }
}
