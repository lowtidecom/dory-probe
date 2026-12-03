"""part_bus_from_af.py PART.toml AF.json [--fltr] : print a part file's [bus] section (docs/152 W10) for an STM32F4

AF.json is dulse's alternate-function table (dulse hw/docs/DS_STM32F407/af.json, DS_STM32F429/af.json: the data
sheet's AF table, pin -> {AFn: "SIGNAL/SIGNAL"}). Only the part file's own pins ([[pins.pin]] names) go in, and only
the bus signals the routine uses: USARTn/UARTn TX, I2Cn SCL/SDA, SPIn SCK/MISO/MOSI. A peripheral goes in when one
of its signals is on one of those pins. --fltr: I2C has FLTR (+0x24), the F42x/F43x's only (RM0090 §27.6.10).

The peripherals' bases and RCC bits are RM0090 rev 22's (Table 1 the memory map; §6.3.13/14 and §7.3.13/14
RCC_APB1ENR/APB2ENR: the same bits on the F42x and F40x). The paste
point is up to you: it prints the section only.
"""
import json, re, sys

APB1 = 0x40023840
APB2 = 0x40023844
# name: (base, bus, bit)
PERIPH = {
    "SPI2": (0x40003800, "apb1", 14), "SPI3": (0x40003C00, "apb1", 15),
    "USART2": (0x40004400, "apb1", 17), "USART3": (0x40004800, "apb1", 18),
    "UART4": (0x40004C00, "apb1", 19), "UART5": (0x40005000, "apb1", 20),
    "I2C1": (0x40005400, "apb1", 21), "I2C2": (0x40005800, "apb1", 22), "I2C3": (0x40005C00, "apb1", 23),
    "UART7": (0x40007800, "apb1", 30), "UART8": (0x40007C00, "apb1", 31),
    "USART1": (0x40011000, "apb2", 4), "USART6": (0x40011400, "apb2", 5),
    "SPI1": (0x40013000, "apb2", 12), "SPI4": (0x40013400, "apb2", 13),
    "SPI5": (0x40015000, "apb2", 20), "SPI6": (0x40015400, "apb2", 21),
}
# what each kind saves and puts back, in put-back order; the last is the one that turns it on (written 0 first)
SAVE = {
    "uart": [0x08, 0x10, 0x14, 0x18, 0x0C],  # BRR CR2 CR3 GTPR, then CR1 (UE)
    "i2c": [0x04, 0x08, 0x0C, 0x1C, 0x20, 0x00],  # CR2 OAR1 OAR2 CCR TRISE, then CR1 (PE)
    "spi": [0x04, 0x10, 0x1C, 0x20, 0x00],  # CR2 CRCPR I2SCFGR I2SPR, then CR1 (SPE)
}
WANT = {"uart": {"TX"}, "i2c": {"SCL", "SDA"}, "spi": {"SCK", "MISO", "MOSI"}}

part, af_path = sys.argv[1], sys.argv[2]
fltr = "--fltr" in sys.argv
pins = re.findall(r'^name = "(P[A-K]\d+)"', open(part, encoding="utf-8").read(), re.M)
af = json.load(open(af_path, encoding="utf-8"))
table = af["pins"]

found = {}
for p in pins:
    for k, sig in table.get(p, {}).items():
        n = int(k[2:])
        # the table runs a cell's names together ("SPI2_SCKI2S2_CK", "SPI2_MOSII2S2_SD"), so find the signals in it
        # rather than split it; and the F42x table has "UART7_Tx", so the signal ignores case
        for m in re.finditer(r"((?:USART|UART|I2C|SPI)\d)_(?i:(TX|RX|SCL|SDA|SCK|MISO|MOSI|NSS|CK|CTS|RTS|SMBA))", sig):
            if m.group(1) not in PERIPH:
                continue
            name, what = m.group(1), m.group(2).upper()
            kind = "i2c" if name.startswith("I2C") else "spi" if name.startswith("SPI") else "uart"
            if what not in WANT[kind]:
                continue
            found.setdefault(name, (kind, []))[1].append((p, what, n))

def port_order(p):
    return (p[0][1], int(p[0][2:]))

out = []
for name in sorted(found, key=lambda n: PERIPH[n][0]):
    kind, ps = found[name]
    base, bus, bit = PERIPH[name]
    en = APB1 if bus == "apb1" else APB2
    save = SAVE[kind] + []
    if kind == "i2c" and fltr:
        save = save[:-1] + [0x24, 0x00]
    out.append("")
    out.append("[[bus.periph]]")
    out.append(f'name = "{name}"')
    out.append(f'kind = "{kind}"')
    out.append(f"base = 0x{base:08X}")
    out.append(f'clock = "{bus}"')
    out.append(f"enable = {{ addr = 0x{en:08X}, mask = 0x{1 << bit:08X}, value = 0x{1 << bit:08X} }}")
    out.append("save = [" + ", ".join(f"0x{o:02X}" for o in save) + "]")
    out.append("pins = [")
    for p, what, n in sorted(ps, key=lambda x: (x[1], port_order(x))):
        out.append(f'    {{ pin = "{p}", signal = "{what}", af = {n} }},')
    out.append("]")
print("\n".join(out))
print(f"# {len(found)} peripherals, from {af_path} ({af.get('source', '?')})", file=sys.stderr)
