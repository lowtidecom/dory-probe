import sys
root=sys.argv[1]
p=root+"/firmware/src/jtag_pio.c"; s=open(p,encoding="latin-1").read()
a="uint32_t __not_in_flash_func(dory_jtag_sequences)(const uint8_t *request, uint8_t *response, uint32_t half)\n{\n"
assert s.count(a)==1
s=s.replace(a,"uint32_t dory_diag_pre, dory_diag_stream;\n"+a+"    const uint32_t t0 = time_us_32();\n")
a="    pio_sm_put_blocking(JPIO, sm, n - 1);\n"
k=s.rfind(a)
s=s[:k]+"    const uint32_t t1 = time_us_32();\n"+s[k:]
a="    if (n % 32) ms_tdo[n / 32] >>= 32 - n % 32;\n"
assert s.count(a)==1
s=s.replace(a,a+"    dory_diag_pre += tb - t0;\n    dory_diag_stream += ta - tb;\n")
a="    const uint32_t words = ms_pack("
assert s.count(a)==1
s=s.replace(a,"    const uint32_t tb = time_us_32();\n"+a)
a="    /* jtag_seq_program_init, with the OUT group TMS..TDI and the pull threshold a whole number of TCKs */\n"
assert s.count(a)==1
s=s.replace(a,"    const uint32_t ta = time_us_32();\n"+a)
s=s.replace('#include "hardware/pio.h"\n','#include "hardware/pio.h"\n#include "hardware/timer.h"\n',1)
open(p,"w",encoding="latin-1").write(s)
p=root+"/firmware/src/dory_engine.c"; s=open(p,encoding="latin-1").read()
a="        wr32(d + 18, st_daps);\n        wr32(d + 22, st_emits);\n"
assert s.count(a)==1
s=s.replace(a,"        { extern uint32_t dory_diag_pre, dory_diag_stream; wr32(d + 18, dory_diag_pre); wr32(d + 22, dory_diag_stream); dory_diag_pre = dory_diag_stream = 0; }\n")
open(p,"w",encoding="latin-1").write(s)
print("patched")
