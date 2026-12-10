import sys, struct
import usb.core, usb.util

SER = "1C3EB85637B5D9F5"
mode = {"in": 0, "low": 1, "high": 2}[sys.argv[1]]
dev = [d for d in usb.core.find(find_all=True, idVendor=0x2E8A, idProduct=0x000C)
       if usb.util.get_string(d, d.iSerialNumber) == SER][0]
for i in dev.get_active_configuration():
    if i.bInterfaceClass == 0xFF:
        print(i.bInterfaceNumber, usb.util.get_string(dev, i.iInterface) if i.iInterface else None)
intf = [i for i in dev.get_active_configuration()
        if i.bInterfaceClass == 0xFF and i.bInterfaceSubClass == 0x44 and i.bInterfaceProtocol == 1][0]
if dev.is_kernel_driver_active(intf.bInterfaceNumber):
    dev.detach_kernel_driver(intf.bInterfaceNumber)
usb.util.claim_interface(dev, intf.bInterfaceNumber)
eout = [e for e in intf if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_OUT][0]
ein = [e for e in intf if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_IN][0]
p = bytes([0x05, 8, mode])
eout.write(struct.pack("<H", len(p)) + p)
print("reply", bytes(ein.read(512, timeout=2000)).hex())
