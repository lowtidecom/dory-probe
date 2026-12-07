// A fake navigator.usb with one Dory on it, for the headless test (serve.py --test). Its interfaces are
// laid out as fold2's (firmware/src/usb_descriptors.c): CMSIS-DAP v2 at 0, three CDCs, the reset
// interface (vendor class, protocol 1, no endpoints) at 7, Dory's own at 8, so picking by class,
// subclass and protocol is tested, not just "the first vendor interface".
//
// Modes:
//   good      every DAP_Info string set (a CMSIS-DAP that fills them)
//   emptyinfo every DAP_Info string empty, as fold2 answers (the morning run of 2026-12-01 on the real
//             Dory); the page fills product, serial and firmware from the USB descriptor, as native scan does
//   stale     two old answers wait on the CMSIS-DAP IN endpoint before the first request (the sync drops them)
//   bad       DAP_Info answers carry the wrong command byte (the crate must call that malformed)
//   nodory    no Dory interface (CMSIS-DAP works, `info` fails)
//   locked    the probe's lock at debug: PADS (op 0x03) answered 0x83, a refusal, as fold2 at `debug` does
//
// The Dory interface also answers the LOCK status op and the TAP op, which a session sends when it opens.

const ITF = (n, c, s, p, eps) => ({
  interfaceNumber: n,
  alternates: [{ alternateSetting: 0, interfaceClass: c, interfaceSubclass: s, interfaceProtocol: p,
    endpoints: eps.map(([num, dir]) => ({ endpointNumber: num, direction: dir, type: 'bulk', packetSize: 64 })) }],
});

const enc = new TextEncoder();

class FakeDevice {
  constructor(mode, serial) {
    this.mode = mode;
    this.serialNumber = serial;
    this.vendorId = 0x2e8a;
    this.productId = 0x000c;
    this.productName = 'Dory CMSIS-DAP (fake)';
    // bcdDevice 0x0d03, as fold2's
    this.deviceVersionMajor = 13;
    this.deviceVersionMinor = 0;
    this.deviceVersionSubminor = 3;
    this.opened = false;
    this.claimed = new Set();
    const itfs = [
      ITF(0, 0xff, 0x00, 0x00, [[4, 'out'], [5, 'in']]),
      ITF(1, 0x02, 0x02, 0x00, []), ITF(2, 0x0a, 0x00, 0x00, [[2, 'out'], [3, 'in']]),
      ITF(3, 0x02, 0x02, 0x00, []), ITF(4, 0x0a, 0x00, 0x00, [[7, 'out'], [7, 'in']]),
      ITF(5, 0x02, 0x02, 0x00, []), ITF(6, 0x0a, 0x00, 0x00, [[10, 'out'], [10, 'in']]),
      ITF(7, 0xff, 0x00, 0x01, []),
    ];
    if (mode !== 'nodory') itfs.push(ITF(8, 0xff, 0x44, 0x01, [[8, 'out'], [8, 'in']]));
    this._config = { configurationValue: 1, interfaces: itfs };
    this.configuration = null;
    this.queues = { 5: [], 8: [] };   // IN endpoint -> answers waiting
    this.waiters = { 5: [], 8: [] };
    this.log = [];
    if (mode === 'stale') {
      this.queues[5].push(Uint8Array.of(0x00, 0x00), Uint8Array.of(0x01, 0x00));
    }
  }

  async open() { this.opened = true; this.configuration = this._config; }
  async close() { this.opened = false; this.claimed.clear(); }
  async selectConfiguration(v) { this.configuration = this._config; }
  async claimInterface(n) {
    if (!this.opened) throw new DOMException('device not open', 'InvalidStateError');
    if (!this._config.interfaces.some(i => i.interfaceNumber === n)) throw new DOMException(`no interface ${n}`, 'NotFoundError');
    this.claimed.add(n);
  }

  push(ep, bytes) {
    const w = this.waiters[ep].shift();
    if (w) w(bytes); else this.queues[ep].push(bytes);
  }

  dap(req) {
    const cmd = req[0];
    if (cmd === 0x09) return Uint8Array.of(0x09, 0x00);
    if (cmd === 0x00) {
      const id = req[1];
      const s = { 0x01: 'Dulse', 0x02: 'Dory CMSIS-DAP (fake)', 0x03: this.serialNumber, 0x09: '2.3.1-fake' }[id];
      let body;
      if (id === 0xf0) body = Uint8Array.of(0x13);
      // emptyinfo: every string empty, as debugprobe answers (the strings are left to the USB descriptor)
      else if (s !== undefined && this.mode !== 'emptyinfo') body = new Uint8Array([...enc.encode(s), 0]);
      else body = new Uint8Array(0);
      const head = this.mode === 'bad' ? 0x01 : 0x00;
      return new Uint8Array([head, body.length, ...body]);
    }
    return Uint8Array.of(cmd, 0xff);
  }

  async transferOut(ep, data) {
    const d = new Uint8Array(data.buffer ? data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength) : data);
    this.log.push(['out', ep, [...d]]);
    if (ep === 4) {
      if (!this.claimed.has(0)) throw new DOMException('interface 0 not claimed', 'InvalidStateError');
      this.push(5, this.dap(d));
    } else if (ep === 8) {
      if (!this.claimed.has(8)) throw new DOMException('interface 8 not claimed', 'InvalidStateError');
      const n = d[0] | (d[1] << 8);
      const f = d.subarray(2, 2 + n);
      if (f[0] === 0x00) {
        // INFO: version 2, then sizes and clocks as fold2 sends them (values here are made up)
        // then the op table (host link.rs OPS) and the build, as firmware from 2026-12-04 on sends them
        const body = Uint8Array.of(0x00, 2, 0x00, 0x04, 4, 0x00, 0x10, 0x01, 0x20, 0x00, 0x00, 0x00, 0xe1, 0xf5, 0x05, 1, ...new TextEncoder().encode('fake-usb'));
        this.push(8, new Uint8Array([body.length, 0, ...body]));
      } else if (f[0] === 0x03 && this.mode === 'locked') {
        this.push(8, Uint8Array.of(1, 0, 0x83));
      } else if (f[0] === 0x0b && f[1] === 0x00) {
        // LOCK status, as host/src/fake_link.rs lays it out: full, or debug when locked
        const body = new Uint8Array(40);
        body.set([0x0b, 0x00, this.mode === 'locked' ? 2 : 3, 0, 0, 0, 0, 0, 0, 1]);
        this.push(8, new Uint8Array([body.length, 0, ...body]));
      } else if (f[0] === 0x0c) {
        // the UART tap a session holds: the op alone, as the firmware answers
        this.push(8, Uint8Array.of(1, 0, 0x0c));
      }
    } else {
      throw new DOMException(`no OUT endpoint ${ep}`, 'NotFoundError');
    }
    return { status: 'ok', bytesWritten: d.length };
  }

  transferIn(ep, len) {
    if (!(ep in this.queues)) return Promise.reject(new DOMException(`no IN endpoint ${ep}`, 'NotFoundError'));
    const wrap = b => ({ status: 'ok', data: new DataView(b.buffer, b.byteOffset, Math.min(b.length, len)) });
    const q = this.queues[ep];
    if (q.length) return Promise.resolve(wrap(q.shift()));
    return new Promise(res => this.waiters[ep].push(b => res(wrap(b))));
  }
}

export function installFake(mode, serial) {
  const dev = new FakeDevice(mode, serial);
  const usb = {
    getDevices: async () => [dev],
    requestDevice: async () => dev,
    addEventListener() {},
  };
  Object.defineProperty(navigator, 'usb', { value: usb, configurable: true });
  return dev;
}
