import struct, sys, time
import usb.core, usb.util

SER = "1C3EB85637B5D9F5"
dev = [d for d in usb.core.find(find_all=True, idVendor=0x2E8A, idProduct=0x000C)
       if usb.util.get_string(d, d.iSerialNumber) == SER][0]
intf = [i for i in dev.get_active_configuration()
        if i.bInterfaceClass == 0xFF and "CMSIS-DAP" in (usb.util.get_string(dev, i.iInterface) or "")][0]
if dev.is_kernel_driver_active(intf.bInterfaceNumber):
    dev.detach_kernel_driver(intf.bInterfaceNumber)
usb.util.claim_interface(dev, intf.bInterfaceNumber)
eout = [e for e in intf if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_OUT][0]
ein = [e for e in intf if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_IN][0]

def cmd(b):
    eout.write(bytes(b))
    return bytes(ein.read(1024, timeout=5000))

def pins(out, sel, wait=0):
    return cmd([0x10, out, sel] + list(struct.pack("<I", wait)))[1]

def seq(n, tms, tdi=0, capture=False):
    info = (n & 0x3F) | (0x40 if tms else 0) | (0x80 if capture else 0)
    nb = ((n or 64) + 7) // 8
    return [info] + list(tdi.to_bytes(8, "little")[:nb])

def clock(khz):
    cmd([0x11] + list(struct.pack("<I", khz * 1000)))

def idcode(tdi_val):
    # TLR -> RTI -> Shift-DR, read 64 bits (IDCODE is the DR after TLR)
    cmd([0x14, 4] + seq(6, 1) + seq(1, 0) + seq(1, 1) + seq(2, 0))
    r = cmd([0x14, 1] + seq(0, 0, tdi_val, True))
    cmd([0x14, 1] + seq(6, 1))
    return int.from_bytes(r[2:10], "little")

def ir():
    cmd([0x14, 4] + seq(6, 1) + seq(1, 0) + seq(2, 1) + seq(2, 0))
    r = cmd([0x14, 1] + seq(32, 0, 0xFFFFFFFF, True))
    cmd([0x14, 1] + seq(6, 1))
    return int.from_bytes(r[2:6], "little")

def show(tag):
    a = idcode((1 << 64) - 1)
    b = idcode(0)
    print(f"{tag:38s} DR(ones in) {a:016x}  DR(zeros in) {b:016x}  IR {ir():08x}  pins {pins(0,0):08b}")

cmd([0x02, 2])
for khz in (10, 100):
    clock(khz)
    show(f"{khz} kHz, running")
clock(100)
# reset held low (bit 7 = nRESET)
pins(0x00, 0x80)
time.sleep(0.05)
show("100 kHz, nRESET held low")
pins(0x80, 0x80)
time.sleep(0.002)
show("100 kHz, 2 ms after nRESET release")
time.sleep(0.5)
show("100 kHz, 500 ms after nRESET release")
cmd([0x03])
