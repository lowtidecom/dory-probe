# pyOCD: JTAG over CMSIS-DAP assumes one TAP with IR 4

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that real-life touch and typos.*

Ready to submit to pyOCD. Nothing has been posted yet. Note there's already an open issue that lists the missing
option as a to-do, [pyocd/pyOCD#593](https://github.com/pyocd/pyOCD/issues/593) "Support user selection of JTAG
protocol" (2019), so this is probably best as a comment there with the patch, or as a PR referencing it, rather than
a new issue. The text below is written so it works either way.

## Setup

- pyOCD 0.45.1 (pip), Python 3.14, Windows 11. The same code is in pyOCD main at 0ce0fbd (2026-11-02) and in the
  newest release, v0.46.1 (code checked on main, not run).
- Probe: a Raspberry Pi Pico 2 running our own CMSIS-DAP v2 firmware (Dory, built on ARM's DAP.c). It advertises
  SWD and JTAG. The same thing should happen on any CMSIS-DAP probe, since the IR length goes to the probe in
  DAP_JTAG_Configure and the probe just does what it's told.
- Target: NUCLEO-F429ZI (STM32F429ZI), probe wired to PA13/PA14/PA15/PB3/PB4 and NRST, the on-board ST-LINK's
  SWD jumpers (CN4) off.
- Command:

```
python -m pyocd commander -u <serial> -t cortex_m -O dap_protocol=jtag -c "read32 0xE0042000"
```

## What happens

```
0001713 E Error while initing target: SWD/JTAG communication failure (Unexpected ACK '0'); check USB cable, reduce debugger clock [commander]
```

The same board and probe work over SWD, and work over JTAG with the user script below (`read32 0xE0042000` gives
0x20036419, halt, `reg pc`, go all fine). So it's not the cable or the clock.

## The chain

An STM32F4 has two TAPs in series once the SWJ-DP is in JTAG mode (RM0090, the debug chapter's 'JTAG TAP connection' section):

```
TDI --> boundary-scan TAP (IR 5, IDCODE 0x06419041) --> Cortex-M4 JTAG-DP (IR 4, IDCODE 0x4BA00477) --> TDO
```

So the IR chain is 9 bits and every DR scan to the DP needs one extra bit for the boundary-scan TAP in BYPASS. In
CMSIS-DAP terms (DAP_JTAG_Configure counts devices from TDO) that's `[4, 5]` with the DP at index 0.

## The cause

pyOCD always configures the chain as one device with IR 4:

- `pyocd/probe/pydapaccess/cmsis_dap_core.py`, `CMSISDAPProtocol.jtag_configure()`, lines 491-494 in 0.45.1 (492-495
  on main): `if devices_irlen is None: devices_irlen = [4]`.
- `pyocd/probe/pydapaccess/dap_access_cmsis_dap.py`, `DAPAccessCMSISDAP.connect()`, line 929: calls
  `self.configure_jtag()` with no argument, which passes `None` straight through (`configure_jtag()`, lines 940-942).
  Nothing else in pyOCD calls `configure_jtag()` or `jtag_configure()`, and there's no option that feeds it.
- DAP index 0 is assumed for every transfer: `read_reg()` / `write_reg()` default `dap_index=0`
  (`dap_access_cmsis_dap.py` lines 1054, 1067) and `CMSISDAPProbe` never passes one (`pyocd/probe/cmsis_dap_probe.py`
  lines 540, 566, 595, 621), or passes 0 outright (lines 651, 679). Same line numbers on main.

With `[4]` the probe shifts 4 IR bits where the chain needs 9, and 35 DR bits where it needs 36. So the DP's IR never
gets DPACC/APACC (it gets bits that were sitting in the boundary-scan TAP's IR), and the ACK is read from the wrong
three bits. The first DP read fails with ACK 0, which pyOCD reports at `dap_access_cmsis_dap.py` line 375.

Once the probe knows the chain is `[4, 5]`, index 0 is right for an STM32F4 (the DP is the TAP nearest TDO), which is
why the workaround below needs nothing else. A chain where the DP isn't nearest TDO would also need a DAP index option
plumbed through `CMSISDAPProbe`; I haven't tried to do that here.

## Workaround

A user script that fills in the default (it's `scripts/pyocd_jtag_chain.py` in our repo):

```python
import os

from pyocd.probe.pydapaccess import cmsis_dap_core

_IRLEN = [int(x) for x in os.environ.get("DORY_JTAG_IRLEN", "4,5").split(",")]
_orig = cmsis_dap_core.CMSISDAPProtocol.jtag_configure


def _jtag_configure(self, devices_irlen=None):
    return _orig(self, _IRLEN if devices_irlen is None else devices_irlen)


cmsis_dap_core.CMSISDAPProtocol.jtag_configure = _jtag_configure
```

```
python -m pyocd commander -u <serial> -t cortex_m -O dap_protocol=jtag --script pyocd_jtag_chain.py -c "read32 0xE0042000"
```

## Proposed fix

A probe option giving the chain, applied right after connect. Against main 0ce0fbd:

```diff
--- a/pyocd/probe/cmsis_dap_probe.py
+++ b/pyocd/probe/cmsis_dap_probe.py
@@ -344,6 +344,10 @@
 
         try:
             self._link.connect(port)
+            # The JTAG chain, TDO first (CMSIS-DAP's device order). The DAP must be device 0.
+            irlen = self.session.options.get('cmsis_dap.jtag_irlen') if self.session else None
+            if port == DAPAccess.PORT.JTAG and irlen:
+                self._link.configure_jtag([int(x, 0) for x in irlen.split(',')])
         except DAPAccess.Error as exc:
             raise self._convert_exception(exc) from exc
 
@@ -752,4 +756,7 @@
                 "Whether the CMSIS-DAP probe backend will use deferred transfers for improved performance."),
             OptionInfo('cmsis_dap.limit_packets', bool, False,
                 "Restrict CMSIS-DAP backend to using a single in-flight command at a time."),
+            OptionInfo('cmsis_dap.jtag_irlen', str, None,
+                "IR length of each TAP in the JTAG chain, TDO first, comma separated (e.g. '4,5' for an "
+                "STM32F4). The debug port must be the TAP nearest TDO. Default is one TAP with IR 4."),
             ]
```

Tested 2026-11-30 on the bench above by applying it to a copy of 0.45.1 (that file is the same in 0.45.1 and main):

- `-O dap_protocol=jtag` with no new option: still "Unexpected ACK '0'", as before.
- `-O dap_protocol=jtag -O cmsis_dap.jtag_irlen=4,5`: `read32 0xE0042000` = 0x20036419, halt, `reg pc`, go all fine.

The nicer fix is to scan the chain at connect (IDCODEs from Test-Logic-Reset, IR lengths from the 0b...01 capture
pattern, the way OpenOCD and probe-rs do) and pick the ARM JTAG-DP by IDCODE, so nobody has to know the IR lengths.
That's more code, and a target-side default (the STM32F4 family packs could carry `[4, 5]`) would cover the common
case too. The option above is the smallest change and still useful as an override once a scan exists.

## Notes for whoever submits

- #593 already says "Add user options to adjust the JTAG device count and IR length", and a comment there (from the
  probe-rs JTAG work) walks through the same STM32F4 two-TAP chain. So the new information is the exact failure,
  where it comes from in the source, and a tested patch.
- [pyocd/pyOCD#592](https://github.com/pyocd/pyOCD/issues/592) (closed) is someone hitting the same wall on a
  JTAG-only Cortex-M; the maintainer pointed at the hardcoded IR 4 there.
- Line numbers checked against the installed 0.45.1 and against main's files fetched from GitHub on 2026-11-30.
