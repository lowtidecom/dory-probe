# pyOCD user script: tell CMSIS-DAP the whole JTAG chain, so pyOCD works over JTAG on a part with more than one TAP.
#
# pyOCD (0.45.1 checked) always sends DAP_JTAG_Configure for one device with IR 4 and talks to DAP index 0. On a
# chain of two TAPs (an STM32F4: the Cortex-M4's JTAG-DP, IR 4, nearest TDO, then the boundary-scan TAP, IR 5) the
# probe then shifts 4 IR bits where the chain needs 9 and leaves out the second TAP's bypass bit in every DR scan, so
# the first DP read comes back with ACK 0: "Unexpected ACK '0'". That's pyOCD's set-up, not the probe's: through Dory
# with this script, pyOCD reads, halts and resumes the F429 over JTAG.
#
#     DORY_JTAG_IRLEN=4,5 python -m pyocd commander -u SERIAL -t cortex_m -O dap_protocol=jtag \
#         --script scripts/pyocd_jtag_chain.py -c "read32 0xE0042000"
#
# DORY_JTAG_IRLEN lists each TAP's IR length, TDO first (CMSIS-DAP's order), with the debug port's TAP first: pyOCD
# only uses index 0. `dory scan --jtag-only` gives the lengths. Unset, it's 4,5 (STM32F4).
import os

from pyocd.probe.pydapaccess import cmsis_dap_core

_IRLEN = [int(x) for x in os.environ.get("DORY_JTAG_IRLEN", "4,5").split(",")]
_orig = cmsis_dap_core.CMSISDAPProtocol.jtag_configure


def _jtag_configure(self, devices_irlen=None):
    return _orig(self, _IRLEN if devices_irlen is None else devices_irlen)


cmsis_dap_core.CMSISDAPProtocol.jtag_configure = _jtag_configure
