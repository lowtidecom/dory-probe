"""The e200 flash routine's bytes and entry points out of mwasmeppc's object file, as a dory stub image (JSON)

  mwasmeppc -proc zen -big -vle mpc56_prog.s -o mpc56_prog.o
  python mpc56_extract.py mpc56_prog.o ../../parts/flash/mpc56.json

Refuses an object with relocations against the code: the routine has to run wherever it is loaded.
"""
import json, struct, sys

LOAD = 0x40000100   # where flash_mpc56.rs puts it: SRAM, after the no-ops the debugger's own instructions run at
STACK_TOP = 0x40001000  # the routine uses no stack; the buffer starts here

def main(obj, out):
    b = open(obj, 'rb').read()
    assert b[:4] == b'\x7fELF' and b[4] == 1 and b[5] == 2, 'not a 32-bit big-endian ELF'
    shoff, = struct.unpack_from('>I', b, 32)
    shentsize, shnum, shstrndx = struct.unpack_from('>HHH', b, 46)
    secs = []
    for k in range(shnum):
        secs.append(struct.unpack_from('>IIIIIIIIII', b, shoff + k * shentsize))
    strtab = secs[shstrndx][4]
    name = lambda off, base: b[base + off:b.index(b'\0', base + off)].decode()
    names = [name(s[0], strtab) for s in secs]
    text = names.index('.text_vle')
    for k, s in enumerate(secs):
        if s[1] in (4, 9) and s[7] == text:  # SHT_RELA / SHT_REL whose sh_info is the code
            raise SystemExit(f'relocations against .text_vle in {names[k]}: not position independent')
    code = b[secs[text][4]:secs[text][4] + secs[text][5]]
    sym = next(s for s in secs if s[1] == 2)
    strs = secs[sym[6]][4]
    funcs = {}
    for k in range(sym[5] // 16):
        st_name, value, size, info, other, shndx = struct.unpack_from('>IIIBBH', b, sym[4] + 16 * k)
        if shndx == text and info >> 4 == 1:  # global
            funcs[name(st_name, strs)] = value
    for need in ('init', 'erase', 'prog', 'uninit', 'sum', 'crc', 'stop'):
        assert need in funcs, f'no {need} in the object'
    img = {
        'part': 'mpc560xb',
        'source': 'host/flash/mpc56_prog.s, mwasmeppc -proc zen -big -vle (CodeWarrior MCU 10.5), host/flash/mpc56_extract.py',
        'load': f'{LOAD:#010x}',
        'bytes': code.hex(),
        'zero_from': f'{LOAD + len(code):#010x}',
        'zero_len': 0,
        'stop': f'{LOAD + funcs["stop"]:#010x}',
        'stack_top': f'{STACK_TOP:#010x}',
        'functions': {n: {'addr': f'{LOAD + v:#010x}'} for n, v in sorted(funcs.items()) if n != 'stop'},
    }
    open(out, 'w', newline='\n').write(json.dumps(img, indent=1) + '\n')
    print(len(code), 'bytes;', ', '.join(f'{n} +{v:#x}' for n, v in sorted(funcs.items(), key=lambda x: x[1])))

if __name__ == '__main__':
    main(sys.argv[1], sys.argv[2])
