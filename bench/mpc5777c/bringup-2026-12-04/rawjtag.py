import struct, sys, time
import usb.core, usb.util

SER = "1C3EB85637B5D9F5"
dev = None
for d in usb.core.find(find_all=True, idVendor=0x2E8A, idProduct=0x000C):
    if usb.util.get_string(d, d.iSerialNumber) == SER:
        dev = d
cfg = dev.get_active_configuration()
intf = None
for i in cfg:
    if i.bInterfaceClass == 0xFF:
        try:
            name = usb.util.get_string(dev, i.iInterface) or ""
        except Exception:
            name = ""
        if "CMSIS-DAP" in name:
            intf = i
            break
if dev.is_kernel_driver_active(intf.bInterfaceNumber):
    dev.detach_kernel_driver(intf.bInterfaceNumber)
usb.util.claim_interface(dev, intf.bInterfaceNumber)
eout = [e for e in intf if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_OUT][0]
ein = [e for e in intf if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_IN][0]

def cmd(b):
    eout.write(bytes(b))
    return bytes(ein.read(1024, timeout=2000))

def pins(out, sel, wait=0):
    r = cmd([0x10, out, sel] + list(struct.pack("<I", wait)))
    v = r[1]
    return dict(TCK=v & 1, TMS=(v >> 1) & 1, TDI=(v >> 2) & 1, TDO=(v >> 3) & 1, nRESET=(v >> 7) & 1)

khz = int(sys.argv[1]) if len(sys.argv) > 1 else 100
print("connect", cmd([0x02, 2])[:2].hex())
print("clock", cmd([0x11] + list(struct.pack("<I", khz * 1000)))[:2].hex())
print("pins idle", pins(0, 0))
# drive TCK high/low, TMS high/low, read back (pin input reads the pad)
for name, bit in (("TCK", 1), ("TMS", 2), ("TDI", 4)):
    hi = pins(bit, bit)
    lo = pins(0, bit)
    print(f"{name}: driven 1 reads {hi[name]}, driven 0 reads {lo[name]}; TDO {hi['TDO']}/{lo['TDO']}")
print("nRESET read (not driven):", pins(0, 0)["nRESET"])

def seq(n, tms, tdi=0xFF * 8, capture=False):
    info = (n & 0x3F) | (0x40 if tms else 0) | (0x80 if capture else 0)
    nbytes = ((n or 64) + 7) // 8
    return [info] + list(tdi.to_bytes(8, "little")[:nbytes] if isinstance(tdi, int) else tdi[:nbytes])

# TLR (6 TMS=1), RTI (TMS 0), Sel-DR (1), Capture-DR (0), Shift-DR (0)
s = []
s += seq(6, 1, 0)
s += seq(1, 0, 0)
s += seq(1, 1, 0)
s += seq(2, 0, 0)
r = cmd([0x14, 4] + s)
print("to Shift-DR", r[:2].hex())
# shift 64 bits of ones then 64 zeros, capture TDO
r = cmd([0x14, 2] + seq(0, 0, (1 << 64) - 1, True) + seq(0, 0, 0, True))
print("status", r[1], "TDO (64 ones in, then 64 zeros in):", r[2:10].hex(), r[10:18].hex())
# back to TLR
cmd([0x14, 1] + seq(6, 1, 0))
# IR: TLR -> RTI -> SelDR -> SelIR -> Capture-IR -> Shift-IR ; capture 32 bits
s = seq(6, 1, 0) + seq(1, 0, 0) + seq(2, 1, 0) + seq(2, 0, 0)
cmd([0x14, 4] + s)
r = cmd([0x14, 1] + seq(32, 0, 0xFFFFFFFF, True))
print("IR capture with ones in:", r[2:6].hex())
cmd([0x14, 1] + seq(6, 1, 0))
cmd([0x03])
