//! The command table (dulse-design docs/148 §148.2 item 1): every `dory` command, its arguments with their types,
//! the level it needs, and the function it runs. The parser, the usage text, `dory commands` and the README's table
//! are made from this; tests/cli.rs checks the README against it and runs every command on a fake.

use crate::cli::groups::{CLOCK, E200, PROBE};
use crate::cli::Level::{self, *};
use crate::cli::Ty::*;
use crate::cli::{flag, many, need, opt, pos, pos_any, pos_many, pos_opt, Arg, Cmd, Run};
use crate::{arm_cli as arm, bscan_cli as bs, check_cli, e200_cli as e2, flash_cli as fl, part_cli, tck_cli};

const fn c(path: &'static [&'static str], args: &'static [Arg], groups: &'static [&'static [Arg]], level: Level, summary: &'static str, run: Run) -> Cmd {
    Cmd { path, args, groups, level, level_note: "", flag_levels: &[], summary, run }
}

const SWD: &[&[Arg]] = &[PROBE, CLOCK];
const JT: &[&[Arg]] = &[PROBE, E200];
const NOPROBE: &[&[Arg]] = &[];
/// An MPC5777C's two cores together, through ACCESS_AUX_PAR (e200_multi.rs)
const BOTH: Arg = flag("--both", "an MPC5777C: both cores on one scan (ACCESS_AUX_PAR), not --cpu's");
const TB: Arg = flag("--tb", "an MPC5777C with --both: each halted core's timebase (a stuffed mfspr), and Core0's less Core1's");

const BS_BSDL: Arg = opt("--bsdl", File, "", "the part's BSDL: the cell map (and on an Arm part, the opcodes)");
const BS_MAP: Arg = opt("--map", File, "MAP.json", "a cell map `dory bs measure --out` wrote");
const BS_DP_BSDL: Arg = opt("--dp-bsdl", File, "", "a BSDL for the JTAG-DP's TAP (ST's CortexMx.bsd), for `bs ir`");
const LIST: Arg = opt("--list", File, "LIST.json", "a pin list (dulsec debug pins) instead of the part file's pins");
const BOARD: Arg = opt("--board", File, "BOARD.csv", "the board file: pins to skip, never drive, expect (docs/147 §147.7)");
const ROUTINE: Arg = opt("--routine", File, "FILE.flm", "an FLM to use instead of the part file's routine (a vendor's, from its CMSIS pack)");
const VDD: Arg = opt("--vdd", Num, "MV", "Cortex-M: the board's supply in mV, which picks the routine by the part file's [flash] vdd_mv (default: its supply_mv)");
const PARTS_DIR: Arg = opt("--parts", File, "DIR", "part files that add to the built-in set or replace one of it");
const PKG: Arg = opt("--package", Text, "NAME|FILE.toml", "the package: the part's by name (lqfp144), or a package file (the part's only one if none)");
const VIA: Arg = opt("--via", Choice(&["core", "bs"]), "", "core: the part file's GPIO writes over SWD (default); bs: boundary scan over JTAG");
const BUS_VIA: Arg = opt("--via", Choice(&["core", "core-direct", "bs"]), "", "core: a routine in the target's RAM, on its own peripheral where the pins have one, else a bit-bang timed by the core (default); core-direct: the probe bit-bangs the GPIO registers over SWD; bs: boundary scan over JTAG");
const BUS_HSE: Arg = opt("--hse-hz", Num, "HZ", "the board's HSE crystal, needed when the core runs from it (core only)");
const BUS_BANG: Arg = flag("--bang", "the core's bit-bang even where the pins have the peripheral (core only)");
const BUS_PULL: Arg = opt("--pull", Text, "up|none", "a released line: the GPIO's weak pull-up (up, the default) or none, the board's own pull-ups only (boundary scan has no pull cells either way)");
const LA_PINS: Arg = opt("--pins", Text, "GPn,..", "Dory's pins to show, GP5,GP13 or GP0-GP15; captured as one block of up to 16 (GP0-GP15)");
const LA_RATE: Arg = opt("--rate", Text, "HZ", "samples a second, 1M, 500k (1M; 50M at most with 8 pins, 25M with 16)");
const LA_DEPTH: Arg = opt("--depth", Text, "T|N", "200ms, 2s or a number of samples (as much as the probe's 288 KB holds)");
const LA_TRIGGER: Arg = opt("--trigger", Text, "WHEN", "now, low:GPn, high:GPn, script (the engine's next script) or start (its LASTART op) (now)");
const LA_PRE: Arg = opt("--pre", Text, "N%", "with a pin trigger, this much of the capture from before it");
const LA_OUT: Arg = opt("--out", File, "FILE", ".vcd, .sr (sigrok, PulseView) or .bin (the raw words)");
const LA_UART: Arg = opt("--uart", Text, "GPn[:BAUD]", "decode 8N1 on that pin (the baud measured if not given)");
const LA_I2C: Arg = opt("--i2c", Text, "SCL,SDA", "decode I2C on those pins");
const LA_SPI: Arg = opt("--spi", Text, "CS,SCK,MOSI[,MISO][,MODE]", "decode SPI on those pins (mode 0)");
const BUS_CAPTURE: Arg = opt("--capture", Text, "GPn,..", "Dory's pins wired to the bus's, in its order (TX; SCL,SDA; CS,SCK,MOSI[,MISO]): the transaction captured and set against what was meant (docs/153)");
const BUS_RATE: Arg = opt("--rate", Text, "HZ", "--capture's samples a second (1M)");
const BUS_CAPTURE_OUT: Arg = opt("--capture-out", File, "FILE", "--capture's samples as .vcd, .sr or .bin");
const ALLOW_PINS: Arg = opt("--allow", Text, "P,Q", "pins to allow driving with no board file saying so (after checking the schematic)");
const SAFE: Arg = opt("--safe", Text, "P,Q", "the pins the board allows driving (all others refused)");
const ALLOW: Arg = opt("--allow", Text, "P", "a pin the drive policy refuses, allowed for this run");
/// The e200's flash flags (a Cortex-M refuses them)
const FLASH_E200: [Arg; 3] = [
    flag("--read-verify", "e200: every byte read back as well as the CRCs"),
    flag("--reset-after", "e200: a reset, running, at the end"),
    flag("--no-reset", "e200: no reset into debug first"),
];
/// The flash commands: SWD's clock, and an e200's JTAG flags
const FL: &[&[Arg]] = &[PROBE, CLOCK, E200_WIRE];
const E200_WIRE: &[Arg] = &[flag("--tlr", "e200: a Test-Logic-Reset first (forgets the OnCE's breakpoints)"), flag("--slow", "e200: no engine, every word by plain CMSIS-DAP")];
const FLASH_ALLOW: [Arg; 4] = [
    flag("--shadow", "e200: the shadow sector's user area (0x200000-0x203DCF)"),
    flag("--i-understand-censorship", "with --shadow: its NVPWD/NVSCC/NVPFAPR/NVUSRO words, or a shadow erase while they hold a value"),
    flag("--i-accept-debug-lockout", "as well, when the new words close JTAG (both states are printed first)"),
    flag("--i-understand-otp", "TestFlash's OTP areas and NVLML/NVHBL/NVSLL (never erased, programmed once)"),
];

const SESSION: [Arg; 2] = [
    opt("--max-level", Choice(&["inspect", "pintest", "debug", "full"]), "LEVEL", "the session goes no higher, whatever the probe allows (full)"),
    opt("--core", Choice(&["cortex-m", "e200"]), "CORE", "the core the tools talk to (cortex-m; e200 on --fake e200)"),
];

const LEVEL: Arg = pos("LEVEL", Choice(&["inspect", "pintest", "debug", "full"]), "the level");
const LOCK_LIST: Arg = opt("--list", Choice(&["stm32f42x", "none"]), "LIST", "the dangerous list to keep with it (none)");
const UART_PORT: Arg = opt("--port", Choice(&["0", "1"]), "N", "the probe's UART (0)");
const UART_BAUD: Arg = opt("--baud", Num, "B", "(115200)");

pub static TABLE: &[Cmd] = &[
    c(&["commands"], &[flag("--markdown", "the README's table")], NOPROBE, None, "every command: its arguments, level and summary", crate::base_cli::cmd_commands),
    // ---- a session
    c(
        &["serve"],
        &[
            SESSION[0],
            SESSION[1],
            opt("--ws", Num, "PORT", "a WebSocket on 127.0.0.1:PORT instead of stdin: a session a connection, for the bench page (web/page, ?ws=PORT)"),
            many("--origin", Text, "URL", "with --ws: a page origin let in besides this computer's own"),
        ],
        &[PROBE],
        None,
        "a session on JSON lines (stdin, stdout, or a WebSocket with --ws) that holds the probe open: one request a line, one answer a line",
        crate::serve::cmd_serve,
    ),
    c(&["mcp"], &SESSION, &[PROBE], None, "an MCP server on stdio over the same session: about a dozen tools by intent, those the level allows", crate::mcp::cmd_mcp),
    // ---- the probe
    c(&["list"], &[], &[PROBE], None, "the CMSIS-DAP probes attached, and any Pico in BOOTSEL", crate::base_cli::cmd_list),
    c(
        &["scan"],
        &[flag("--jtag-only", "skip SWD"), flag("--swd-only", "skip JTAG"), opt("--khz", Num, "N", "the scan clock in kHz (1000)")],
        &[PROBE],
        Inspect,
        "the JTAG chain (IDCODEs, IR lengths) and the SWD DP and APs, with no model",
        crate::base_cli::cmd_scan,
    ),
    c(&["parts", "list"], &[PARTS_DIR], NOPROBE, None, "the part files this dory knows (built in, and --parts), and how far each section has been checked", part_cli::list),
    c(&["parts", "show"], &[pos("NAME", Text, "the part (dory parts list)"), flag("--pins", "the pin table too, in --json"), PARTS_DIR], NOPROBE, None, "one part file as dory read it", part_cli::show),
    c(&["info"], &[], &[PROBE], None, "Dory's engine version, its limits, the firmware's commit and op table, the probe's chip", crate::base_cli::cmd_info),
    c(&["pads"], &[], &[PROBE], Inspect, "each debug pin pulled up then down by Dory: held by the target, or floating", crate::base_cli::cmd_pads),
    c(
        &["doctor"],
        &[
            opt("--addr", Addr, "ADDR", "where the speed sweep reads (0x08000000)"),
            opt("--reads", Num, "N", "1 KB reads at each clock (50)"),
            opt("--map", Text, "SWCLK,SWDIO,TDI,TDO", "the GP pins the board is wired to (2,3,6,7)"),
            opt("--khz", Num, "N", "step 7's clock (4000)"),
        ],
        &[PROBE],
        Inspect,
        "the wiring: pins, SWD and JTAG (swapped and moved wires found), the speed sweep, pads, sample point",
        crate::base_cli::cmd_doctor,
    ),
    c(&["bootsel"], &[], &[PROBE], Full, "restart the probe into its boot ROM (UF2 drive), to reflash it with no button", crate::base_cli::cmd_bootsel),
    c(&["reboot"], &[], &[PROBE], None, "the probe restarts its own firmware: a watchdog reboot, no reflash", crate::base_cli::cmd_reboot),
    c(&["tck-scan"], &[
        flag("--swd", "over SWD (else JTAG, the chain or an e200)"),
        opt("--ram", Text, "ADDR:WORDS", "target RAM in the full checks (saved and put back)"),
        flag("--thorough", "every step upward, every check, until the first failure"),
        opt("--repeats", Num, "N", "with --thorough: repeats a step (3)"),
        opt("--bits", Num, "N", "BYPASS loopback length (8192)"),
    ], &[PROBE], Inspect, "find the highest clean debug clock and pick half of it (what --khz auto does)", tck_cli::scan),
    c(&["tck-cache"], &[], &[PROBE], None, "what --khz auto has kept for this probe (its RAM, or a host file with older firmware)", tck_cli::cache),
    c(&["tck-cache", "clear"], &[], &[PROBE], None, "forget it", tck_cli::cache_clear),
    // ---- the probe's lock (docs/148 §148.4) and the UART tap (Q6)
    c(&["lock", "status"], &[], &[PROBE], None, "the probe's level, what it refuses, the last refusal", crate::lock_cli::status),
    c(&["lock", "show"], &[], &[PROBE], None, "the level and the dangerous list the probe keeps", crate::lock_cli::show),
    c(&["lock", "set"], &[LEVEL, LOCK_LIST], &[PROBE], None, "lower the probe's level (no button)", crate::lock_cli::set),
    c(&["lock", "raise"], &[LEVEL, LOCK_LIST], &[PROBE], Full, "ask to raise it: somebody presses the probe's BOOTSEL button within 10 s", crate::lock_cli::raise),
    c(&["uart", "read"], &[UART_PORT, UART_BAUD, opt("--seconds", Float, "", "how long (1)"), opt("--until", Text, "TEXT", "stop when this comes (timeout if it doesn't)"), opt("--since", Text, "WHEN", "in a session: from its tap buffer, \"session start\" or \"last read\" (then --seconds defaults to 0)")], &[PROBE], Inspect, "what the target sends on a UART, from the probe's tap, with the probe's microsecond times", crate::lock_cli::read),
    c(&["la", "capture"], &[LA_PINS, LA_RATE, LA_DEPTH, LA_TRIGGER, LA_PRE, opt("--wait", Float, "S", "for the trigger and the capture, then stop it (its length + 5)"), LA_OUT, LA_UART, LA_I2C, LA_SPI], &[PROBE], Inspect, "a logic-analyser capture of the probe's own pins: armed, taken, brought back, decoded (docs/153; RP2350 only)", crate::la_cli::capture),
    c(&["la", "arm"], &[LA_PINS, LA_RATE, LA_DEPTH, LA_TRIGGER, LA_PRE], &[PROBE], Inspect, "a capture armed, to read after a transaction (in a `dory serve` session)", crate::la_cli::arm),
    c(&["la", "read"], &[opt("--wait", Float, "S", "for the capture to finish, then stop it (5)"), opt("--pins", Text, "GPn,..", "the rows to show (every pin in the capture)"), LA_OUT, LA_UART, LA_I2C, LA_SPI], &[PROBE], Inspect, "the capture `la arm` started, back from the probe", crate::la_cli::read),
    c(&["la", "decode"], &[pos("FILE", File, "a .vcd, .sr or .bin"), opt("--pins", Text, "GPn,..", "the rows to show (every pin in the file); a .bin's block"), opt("--rate", Text, "HZ", "a .bin's rate"), LA_OUT, LA_UART, LA_I2C, LA_SPI], NOPROBE, None, "a capture file decoded (or written as another format)", crate::la_cli::decode_file),
    c(&["uart", "send"], &[pos("TEXT", Text, r"the bytes (\r \n \t as escapes)"), UART_PORT, UART_BAUD], &[PROBE], Inspect, "send bytes on a UART", crate::lock_cli::send),
    c(
        &["uart", "reset-capture"],
        &[UART_PORT, UART_BAUD, opt("--seconds", Float, "", "how long after the reset (2)"), opt("--low-ms", Num, "MS", "nRESET held low (20)"), opt("--until", Text, "TEXT", "stop when this comes")],
        &[PROBE],
        Inspect,
        "the boot log: the tap armed on the probe, then nRESET pulsed by it, times from the release",
        crate::lock_cli::reset_capture,
    ),
    Cmd {
        path: &["trigger"],
        args: &[
            opt("--after-reset", Float, "US", "the delay from nRESET's release, in microseconds (0: the next clock)"),
            opt("--cycles", Num, "N", "the delay in probe clocks instead, exactly (dory info has the clock)"),
            opt("--at", Text, "POINT", "the other trigger: the bit of an SWD transaction the pin is asserted on, as rising edges of SWCLK after the arm, or request, ack, data, parity (+N for an offset)"),
            opt("--until", Text, "POINT", "with --at: release on that bit instead of after --width"),
            opt("--dp", Num, "REG", "with --at: the watched transaction is a DP register read (0, DPIDR: the one a locked part still answers)"),
            opt("--peek", Addr, "ADDR", "with --at: a word read through the MEM-AP (its TAR is set up before the arm)"),
            opt("--poke", Text, "ADDR=VALUE", "with --at: a word write, the shape an unlock or a password write has"),
            opt("--on-pin", Choice(&["rising", "falling"]), "EDGE", "the third trigger: the edge on GP15 (trigger in) the shot is counted from, so the glitch lands against something the target's own firmware signals"),
            opt("--delay", Float, "US", "with --on-pin: the watched edge to the assert, in microseconds (0: as soon as the machine can)"),
            opt("--delay-cycles", Num, "N", "with --on-pin: that delay in probe clocks instead, exactly"),
            flag("--measure", "with --on-pin: the probe counts its own wait for the edge as well, to 3 clk_sys cycles (the target's variability, not the trigger's jitter)"),
            opt("--seconds", Float, "", "with --on-pin: how long to wait for the edge (2)"),
            opt("--width", Float, "US", "how long the pin is asserted (1)"),
            opt("--active", Choice(&["high", "low"]), "LEVEL", "the asserted level (high: a ChipWhisperer's trigger-in)"),
            opt("--low-ms", Num, "MS", "nRESET held low first (20)"),
            opt("--shots", Num, "N", "repeat the shot this many times (1)"),
        ],
        groups: SWD,
        level: Inspect,
        level_note: "with --poke: debug",
        flag_levels: &[("--poke", Debug)],
        summary: "a trigger for a glitcher on GP14: N probe clocks after nRESET's release, on a chosen bit of an SWD transaction, or after an edge the target raises on GP15, all counted in PIO",
        run: crate::trig_cli::trigger,
    },
    c(&["uart", "selftest"], &[UART_PORT, UART_BAUD, opt("--bytes", Num, "N", "(1024)")], &[PROBE], None, "the UART's own loopback inside the probe: every byte back in the tap?", crate::lock_cli::selftest),
    // ---- a Cortex-M over SWD
    c(&["read"], &[pos("ADDR", Addr, "the first byte"), pos("BYTES", Num, "how many"), opt("--out", File, "", "to a file, not a hex dump"), opt("--khz", Num, "N", "the clock (4000)")], &[PROBE], Inspect, "a fast read through the engine (block reads, split at 1 KB)", crate::base_cli::cmd_read),
    c(&["peek"], &[pos("ADDR", Addr, "a word's address")], SWD, Inspect, "read a word", arm::peek),
    c(&["poke"], &[pos("ADDR", Addr, "a word's address"), pos("VALUE", Num, "the word")], SWD, Debug, "write a word", arm::poke),
    c(&["halt"], &[], SWD, Inspect, "halt the core; its pc", arm::halt),
    c(&["go"], &[], SWD, Inspect, "resume the core", arm::go),
    c(&["step"], &[pos_opt("N", Num, "instructions (1)"), flag("--ints", "let interrupts in while stepping")], SWD, Inspect, "single-step, halting first", arm::step),
    c(&["regs"], &[], SWD, Inspect, "the core registers (halted for the read and resumed, if it was running)", arm::regs),
    c(&["why"], &[], SWD, Inspect, "the core's state, DFSR, and the breakpoints and watchpoints set", arm::why),
    c(&["cont"], &[opt("--seconds", Float, "", "how long to wait (10)")], SWD, Inspect, "resume and wait for a halt (exit 3 if it is still running)", arm::cont),
    c(&["reset"], &[flag("--halt", "stop at the reset vector"), flag("--pin", "by nRESET (Dory GP1), not SYSRESETREQ")], SWD, Inspect, "reset the target", arm::reset),
    c(&["bp"], &[pos_any("ADDR", Addr, "set one at each"), flag("--list", "list them (also with no address)"), flag("--clear", "clear those given, or all")], SWD, Inspect, "FPB breakpoints", arm::bp),
    c(
        &["wp"],
        &[pos_any("ADDR", Addr, "set one at each"), opt("--size", Num, "N", "bytes watched (4)"), flag("--read", "reads"), flag("--write", "writes (the default)"), flag("--rw", "both"), flag("--list", "list them"), flag("--clear", "clear those given, or all")],
        SWD,
        Inspect,
        "DWT watchpoints",
        arm::wp,
    ),
    c(&["watch"], &[pos_many("ADDR", Addr, "words to watch"), opt("--every-us", Num, "N", "read period (1000)"), opt("--seconds", Float, "", "how long (2)")], SWD, Inspect, "words read on the probe while the core runs; only changes come back, timestamped", arm::watch),
    c(&["capture"], &[pos("ADDR", Addr, "the word"), opt("--count", Num, "N", "hits (10)"), flag("--host", "driven from the host instead, for comparison")], SWD, Inspect, "a write watchpoint; at each hit the engine reads PC, LR, r0-r3 and the word and resumes", arm::capture),
    c(
        &["profile"],
        &[opt("--seconds", Float, "", "how long (1)"), opt("--syms", File, "", "\"name 0xaddr\" lines, for functions"), opt("--base", Addr, "ADDR", "the histogram's start (0x20000000)"), opt("--shift", Num, "N", "bucket size as a power of two (2)")],
        SWD,
        Inspect,
        "DWT_PCSR sampled on the probe into a histogram",
        arm::profile,
    ),
    c(&["faults"], &[opt("--seconds", Float, "", "how long to wait (10)"), opt("--syms", File, "", "for the faulting pc's function"), flag("--now", "no wait: the fault registers as they are now, decoded")], SWD, Inspect, "a vector catch on HardFault: CFSR, HFSR, the fault addresses and the stacked frame", arm::faults),
    c(&["run-ram"], &[pos("FILE", File, "an image with a vector table"), opt("--at", Addr, "ADDR", "where (0x20000000)"), flag("--no-reset", "skip the reset first")], SWD, Debug, "load an image into RAM and run it from its vector table", arm::run_ram),
    c(
        &["stub"],
        &[need("--image", File, "", "a placed stub (dulsec debug stub)"), pos_many("CALL", Text, "NAME[:ARG..], numbers by the one rule"), flag("--no-reset", "halt only, no reset first")],
        SWD,
        Debug,
        "load a stub into RAM and call its exports in order; r0 of each",
        arm::stub,
    ),
    c(
        &["pins"],
        &[
            LIST,
            BOARD,
            opt("--skip", Text, "PIN,..", "pins left out"),
            flag("--no-walk", "the pull pass only"),
            opt("--settle-us", Num, "N", "time a pull is given"),
            opt("--out", File, "", "the report, for --against later"),
            opt("--against", File, "GOOD.json", "a known-good board's --out"),
        ],
        SWD,
        Pintest,
        "the pull pass and the walking test through the core (docs/144)",
        arm::pins,
    ),
    c(
        &["pins", "find"],
        &[
            need("--pins", Text, "GP,..", "the Pico pins the target's unknown pins are wired to (Dory's own refused by name)"),
            opt("--khz", Num, "N", "the search clock (1000; slow for unknown wiring)"),
            flag("--swd-only", "skip the JTAG search"),
            flag("--reset-search", "then pull each other listed pin low for 5 ms and see which resets the core (opt in: it resets the target)"),
        ],

        &[PROBE],
        Full,
        "which listed pins SWD (then JTAG) is on, JTAGulator style; drives every listed pin, so wire through ~100 R",
        crate::find_cli::find,
    ),
    c(&["rom"], &[], SWD, Inspect, "each MEM-AP's ROM table, walked", arm::rom),
    Cmd {
        path: &["flash"],
        args: &[
            pos("FILE", File, "a binary"),
            pos("ADDR", Addr, "where in flash"),
            opt("--commit", Text, "HASH", "Cortex-M: only if the plan comes out as `dory flash plan` said (else nothing is written)"),
            ROUTINE,
            VDD,
            FLASH_E200[0],
            FLASH_E200[1],
            FLASH_E200[2],
            FLASH_ALLOW[0],
            FLASH_ALLOW[1],
            FLASH_ALLOW[2],
            FLASH_ALLOW[3],
        ],
        groups: FL,
        level: Debug,
        level_note: "an e200's shadow sector and OTP: full",
        flag_levels: &[("--shadow", Full), ("--i-understand-otp", Full)],
        summary: "the flash, by the part file's sectors and routine: reads first, skips what is there, erases only what changes, verifies",
        run: fl::write,
    },
    c(&["flash", "plan"], &[pos("FILE", File, "a binary"), pos("ADDR", Addr, "where in flash"), ROUTINE, VDD], FL, Inspect, "what `dory flash` would erase and program (a Cortex-M's with the plan's hash; a C55's read over Nexus); nothing written, the core left running", fl::plan),
    c(&["flash", "verify"], &[pos("FILE", File, "a binary"), pos("ADDR", Addr, "where in flash"), ROUTINE, VDD], FL, Inspect, "the flash against a file", fl::verify),
    Cmd {
        path: &["flash", "erase"],
        args: &[
            pos_many("ADDR", Addr, "a sector's first address (an e200's shadow sector: its base, alone)"),
            ROUTINE,
            VDD,
            FLASH_E200[1],
            FLASH_E200[2],
            FLASH_ALLOW[0],
            FLASH_ALLOW[1],
            FLASH_ALLOW[2],
            FLASH_ALLOW[3],
        ],
        groups: FL,
        level: Debug,
        level_note: "an e200's shadow sector: full",
        flag_levels: &[("--shadow", Full)],
        summary: "whole sectors, by the part file's routine",
        run: fl::erase,
    },
    c(
        &["flash", "crc"],
        &[pos("BYTES", Num, "how many"), need("--at", Addr, "ADDR", "where"), opt("--file", File, "", "compare with this file's"), FLASH_E200[1], FLASH_E200[2]],
        FL,
        Inspect,
        "the target's CRC-32 of a range, by the routine (an e200's), after a reset into debug",
        fl::crc,
    ),
    c(&["swo"], &[opt("--baud", Num, "B", "(1000000)"), opt("--cpu-hz", Num, "H", "the core clock (16000000)")], SWD, Debug, "SWO in UART mode, ITM port 0, to the Dory data port (the pin routed by the part file's [trace])", arm::swo),
    c(&["swo", "off"], &[], SWD, Inspect, "the Dory data port back to RTT", arm::swo_off),
    Cmd {
        path: &["check"],
        args: &[
            flag("--pins", "add the pin pull pass on the part file's pins"),
            opt("--board", File, "BOARD.csv", "add the pin pull pass, with the board file's limits"),
            opt("--list", File, "LIST.json", "add the pin pull pass on a pin list (dulsec debug pins)"),
            flag("--walk", "with the pin pass: the walking test too"),
            opt("--against", File, "GOOD.json", "with the pin pass: a known-good board's pins"),
            BS_BSDL,
            BS_MAP,
            opt("--samples", Num, "N", "PC samples (256; 32 on an e200, each one a halt)"),
            opt("--syms", File, "", "\"name 0xaddr\" lines, for the PCs"),
        ],
        groups: SWD,
        level: Inspect,
        level_note: "with the pin pass: pintest",
        flag_levels: &[("--pins", Pintest), ("--board", Pintest), ("--list", Pintest)],
        summary: "a board's quick status with no test: the wire, the core, the pins, the boundary TAP",
        run: check_cli::run,
    },
    // ---- the package view (docs/152 W8)
    c(&["pkg", "show"], &[pos_opt("PART", Text, "the part (dory parts list); else the package file's"), PKG, opt("--bsdl", File, "", "check the pads against this BSDL's PIN_MAP")], NOPROBE, None, "the part's package: each pad's number, name, kind and place (no probe)", crate::pkg_cli::show),
    Cmd {
        path: &["pkg", "get"],
        args: &[
            pos_any("PIN", Text, "pads by name or number (every io pad if none)"),
            VIA,
            flag("--setup", "core: halt, turn the ports' clocks on, read, then put it all back and resume (pintest)"),
            PKG,
            LIST,
            BOARD,
            BS_BSDL,
            BS_MAP,
        ],
        groups: SWD,
        level: Inspect,
        level_note: "with --setup: pintest",
        flag_levels: &[("--setup", Pintest)],
        summary: "each pad's level and mode, by the core's registers or by SAMPLE; nothing written (but --setup's clocks, put back)",
        run: crate::pkg_cli::get,
    },
    c(&["pkg", "take"], &[PKG, BOARD], SWD, Pintest, "a session's hold (the page's Take control): the core halted and the ports' clocks on until pkg release or the session ends", crate::pkg_cli::take),
    c(
        &["pkg", "release"],
        &[opt("--left", File, "HOLD.json", "a hold's record a closed page or a killed dory left (default: the temp folder's for this probe)")],
        SWD,
        Pintest,
        "the session's hold put back (every register, the clocks, the core resumed if it ran); or one a dead process left",
        crate::pkg_cli::release,
    ),
    c(
        &["pkg", "set"],
        &[pos_many("PIN=STATE", Text, "in, up, down, high or low; the pin by name or pad number"), VIA, opt("--hold", Float, "S", "keep them set this long, read every 0.25 s (0)"), ALLOW_PINS, PKG, LIST, BOARD, BS_BSDL, BS_MAP],
        SWD,
        Pintest,
        "set pins (input with the pull up, down or off; output high or low), read back, then put everything back",
        crate::pkg_cli::set,
    ),
    c(&["pkg", "cross"], &[pos_many("PIN", Text, "pads by name or number"), ALLOW_PINS, PKG, LIST, BOARD, BS_BSDL, BS_MAP], SWD, Pintest, "each pin set by the core and read by SAMPLE, then driven by EXTEST and read back: the two back ends against each other", crate::pkg_cli::cross),
    // ---- buses on pins (docs/152 W9)
    c(&["bus", "i2c"], &[pos("ADDR", Num, "the 7-bit address"), need("--scl", Text, "PIN", ""), need("--sda", Text, "PIN", ""), opt("--write", Text, "HEX", "bytes to write first (a register: d0)"), opt("--read", Num, "N", "bytes to read after a repeated start"), opt("--hz", Num, "HZ", "the clock, core only (100000; 400000 at most)"), opt("--half-us", Num, "US", "at least this half a clock, core-direct only (0: as fast as the probe goes)"), BUS_VIA, BUS_HSE, BUS_BANG, BUS_PULL, BUS_CAPTURE, BUS_RATE, BUS_CAPTURE_OUT, ALLOW_PINS, PKG, LIST, BOARD, BS_BSDL, BS_MAP], SWD, Pintest, "I2C master: write, then read after a repeated start (the target's own I2C, or bit-banged)", crate::pkg_cli::i2c),
    c(&["bus", "i2c-scan"], &[need("--scl", Text, "PIN", ""), need("--sda", Text, "PIN", ""), opt("--hz", Num, "HZ", "the clock, core only (100000; 400000 at most)"), opt("--half-us", Num, "US", "at least this half a clock, core-direct only (0: as fast as the probe goes)"), BUS_VIA, BUS_HSE, BUS_BANG, BUS_PULL, ALLOW_PINS, PKG, LIST, BOARD, BS_BSDL, BS_MAP], SWD, Pintest, "which I2C addresses 0x08-0x77 ACK", crate::pkg_cli::i2c_scan),
    c(&["bus", "spi"], &[need("--cs", Text, "PIN", ""), need("--sck", Text, "PIN", ""), need("--mosi", Text, "PIN", ""), need("--miso", Text, "PIN", ""), opt("--write", Text, "HEX", "bytes out"), opt("--read", Num, "N", "bytes in after them"), flag("--jedec", "write 9f, read 3: a SPI flash's JEDEC ID"), opt("--hz", Num, "HZ", "the clock at most, core only (1000000)"), opt("--half-us", Num, "US", "at least this half a clock, core-direct only (0: as fast as the probe goes)"), BUS_VIA, BUS_HSE, BUS_BANG, BUS_PULL, BUS_CAPTURE, BUS_RATE, BUS_CAPTURE_OUT, ALLOW_PINS, PKG, LIST, BOARD, BS_BSDL, BS_MAP], SWD, Pintest, "SPI master (mode 0) on four pins: the target's own SPI, or bit-banged", crate::pkg_cli::spi),
    c(&["bus", "uart"], &[pos("PIN", Text, "the TX pin"), need("--text", Text, "TEXT", r"the bytes (\r \n \t as escapes)"), opt("--baud", Num, "B", "(9600; 19200 at most with core-direct)"), BUS_VIA, BUS_HSE, BUS_BANG, BUS_CAPTURE, BUS_RATE, BUS_CAPTURE_OUT, ALLOW_PINS, PKG, LIST, BOARD], SWD, Pintest, "a UART transmitter (8N1) on one pin: the target's own USART, or bit-banged (not boundary scan)", crate::pkg_cli::uart),
    // ---- boundary scan
    c(&["bs", "length"], &[BS_BSDL, BS_MAP], SWD, Inspect, "the boundary register's length, by shifting", bs::bs_length),
    c(&["bs", "sample"], &[pos_any("PIN", Text, "pins to show (all if none)"), BS_BSDL, BS_MAP], SWD, Inspect, "SAMPLE: each pin's level", bs::bs_sample),
    c(&["bs", "ir"], &[opt("--max", Num, "N", "longest register looked for (1024)"), opt("--out", File, "F.json", "the table"), BS_BSDL, BS_MAP, BS_DP_BSDL], SWD, Inspect, "every instruction's register length, on each TAP", bs::bs_ir),
    c(&["bs", "survey"], &[LIST, BOARD, opt("--out", File, "", "the result"), BS_BSDL, BS_MAP], SWD, Pintest, "the CPU's input register against SAMPLE, pulled up then down", bs::bs_survey),
    c(&["bs", "pulls-off"], &[LIST, BOARD, opt("--out", File, "", "the result"), BS_BSDL, BS_MAP], SWD, Pintest, "how long floating pins keep a level with SAMPLE loaded", bs::bs_pulls_off),
    c(
        &["bs", "pins"],
        &[LIST, BOARD, flag("--no-walk", "the pull pass only"), opt("--settle-us", Num, "N", "time a pull is given"), opt("--out", File, "R.json", "the report"), opt("--against", File, "GOOD.json", "a known-good board's --out"), BS_BSDL, BS_MAP],
        SWD,
        Pintest,
        "the pull pass and walking test through the adapter",
        bs::bs_pins,
    ),
    c(
        &["bs", "measure"],
        &[LIST, BOARD, flag("--held", "drive held pins too"), flag("--no-extest", "SAMPLE only"), opt("--out", File, "MAP.json", "the measured cell map"), BS_BSDL, BS_MAP],
        SWD,
        Pintest,
        "learn the cell map from the chain: each pin's input, output and control cells",
        bs::bs_measure,
    ),
    c(&["bs", "drive"], &[pos_many("PIN=LEVEL", Text, "PIN=0 or PIN=1"), SAFE, ALLOW, BS_BSDL, BS_MAP], SWD, Pintest, "EXTEST: drive pins and read them back", bs::bs_drive),
    c(&["bs", "toggle"], &[pos("PIN", Text, "the pin"), opt("--scans", Num, "N", "(1000)"), SAFE, ALLOW, BS_BSDL, BS_MAP], SWD, Pintest, "EXTEST: toggle a pin, host-driven and on the probe, and compare", bs::bs_toggle),
    c(
        &["bs", "write-bsdl"],
        &[need("--map", File, "MAP.json", "measure's map"), opt("--bsdl", File, "REF", "opcodes and package pins from here"), opt("--entity", Text, "NAME", "the entity's name"), need("--out", File, "F.bsd", "the BSDL")],
        NOPROBE,
        None,
        "a BSDL from a measured map, with nothing in it that wasn't measured (no probe)",
        bs::bs_write_bsdl,
    ),
    c(&["bs", "diff"], &[need("--bsdl", File, "MEASURED.bsd", "the measured one"), need("--ref", File, "REF.bsd", "the reference"), flag("--all", "every port difference, not the first 12")], NOPROBE, None, "a measured BSDL against a reference, by cell and by port (no probe)", bs::bs_diff),
    // ---- an e200 over JTAG and the OnCE
    c(&["e200", "doctor"], &[opt("--khz", Num, "N", "TCK for the checks (1000)")], &[PROBE], Inspect, "the JTAGC, the OnCE hand-over, the core, SRAM, and the speed sweep", e2::doctor),
    c(&["e200", "id"], &[], JT, Inspect, "the JTAGC IDCODE, OnCE JTAG ID, SIUL MIDR and PFCR0", e2::id),
    c(&["e200", "status"], &[BOTH, TB], JT, Inspect, "the OSR, and the CPUSCR if halted", e2::status),
    c(&["e200", "halt"], &[BOTH, TB], JT, Inspect, "halt the core", e2::halt),
    c(&["e200", "go"], &[BOTH], JT, Inspect, "resume the core", e2::go),
    c(&["e200", "step"], &[pos_opt("N", Num, "instructions (1)"), flag("--ints", "let interrupts in while stepping (--both always does)"), BOTH, TB], JT, Inspect, "single-step", e2::step),
    c(&["e200", "regs"], &[], JT, Inspect, "the GPRs, CR, LR, CTR, XER and the exception SPRs", e2::regs),
    c(&["e200", "spr"], &[pos("NAME", Text, "an SPR by name (mcsr, srr0, esr, ...) or decimal number")], JT, Inspect, "read one SPR of the halted core (a stuffed mfspr)", e2::spr),
    c(&["e200", "set-spr"], &[pos("NAME", Text, "an SPR by name or decimal number"), pos("VALUE", Num, "the value (MCSR, ESR and DBSR clear the bits written)")], JT, Debug, "write one SPR of the halted core (a stuffed mtspr), read back", e2::set_spr),
    c(&["e200", "set-pc"], &[pos("ADDR", Addr, "the new pc")], JT, Debug, "set the pc of the halted core", e2::set_pc),
    c(&["e200", "reset"], &[flag("--halt", "into debug mode, at the reset vector"), flag("--entry", "an MPC5777C with --halt: on, through the BAM, to a stop on the first instruction at the RCHW's start address"), flag("--keep-mmu", "an e200z7 with --halt: leave the MMU as the reset left it (by default the BAM's map is written, RM Table 51-2)")], JT, Inspect, "reset the part", e2::reset),
    c(&["e200", "break"], &[pos("ADDR", Addr, "the instruction")], JT, Inspect, "an IAC breakpoint (kept until clear, or a --tlr)", e2::set_break),
    c(&["e200", "watchpoint"], &[pos("ADDR", Addr, "the address"), flag("--read", "reads only"), flag("--write", "writes only")], JT, Inspect, "a DAC watchpoint", e2::watchpoint),
    c(&["e200", "clear"], &[pos_opt("WHAT", Text, "an address, or all (the default)")], JT, Inspect, "clear breakpoints and watchpoints", e2::clear),
    c(&["e200", "breaks"], &[], JT, Inspect, "the breakpoints and watchpoints set", e2::breaks),
    c(&["e200", "wait"], &[opt("--seconds", Float, "", "(10)")], JT, Inspect, "wait for a halt (exit 3 if still running)", e2::wait),
    c(&["e200", "clocks"], &[opt("--seconds", Float, "", "the STM measurement (1)")], JT, Inspect, "MPC5606BK: the core clock from ME/CGM, measured with the STM, and the crystal it implies", e2::clocks),
    c(&["e200", "faults"], &[], JT, Inspect, "the exception registers and the reset flags", e2::faults),
    c(
        &["e200", "profile"],
        &[opt("--samples", Num, "N", "(200)"), opt("--gap-ms", Num, "MS", "between PC FIFO reads (2)"), flag("--halt", "an e200z7: halt for each sample, not the PC FIFO")],
        JT,
        Inspect,
        "where the core spends its time: on an e200z7 its latest branch targets from the PC FIFO, the core never stopped; otherwise PC samples, each by halting it",
        e2::profile,
    ),
    c(
        &["e200", "top"],
        &[opt("--samples", Num, "N", "(200)"), opt("--gap-ms", Num, "MS", "between samples (2)")],
        JT,
        Inspect,
        "an MPC5777C: both cores' latest branch targets (PC FIFO) and eTPU engine A's channel in service (CSSR), sampled together, nothing halted",
        e2::top,
    ),
    c(
        &["e200", "pmc"],
        &[
            opt("--events", Text, "E,..", "up to four, PMC0 first: cycles, insns, branches, bl, cond, taken, taken-cond, loads, stores, load-uops, store-uops, int, or an event number (CRM Table 8-10)"),
            opt("--seconds", Float, "", "with --events: how long the core runs counting (1)"),
            opt("--word", Addr, "ADDR", "with --events: a word read halted before and after (the program's own count)"),
        ],
        JT,
        Inspect,
        "an e200z7's performance monitor: its registers, or with --events a count with the core running (halts only to set up and to read the end)",
        e2::pmc,
    ),
    c(
        &["e200", "ecc-inject"],
        &[
            pos("ADDR", Addr, "a doubleword in a blank scratch block (Large 1-31)"),
            opt("--first", Text, "DW", "the doubleword programmed first (16 hex digits)"),
            opt("--second", Text, "DW", "programmed over it, no erase between: the cells get the AND, data and ECC"),
        ],
        JT,
        Debug,
        "an MPC5777C: an ECC error in code flash on purpose, by programming a doubleword twice, then read over Nexus and from Core0 with the C55, ERM and FCCU read around each step; refused outside Large 1-31, on a block that isn't blank, or if an FCCU flash/ERM fault would reset the part",
        e2::ecc_inject,
    ),
    c(
        &["e200", "pins"],
        &[pos("PADS", Text, "pad numbers or pin names from the part file, comma separated (445,440,EMIOS14)")],
        JT,
        Inspect,
        "an MPC5777C: each pad's SIU PCR (function, buffers, pulls), GPDO and GPDI, and the SIU_IMUX registers; over Nexus, nothing halted, nothing written",
        e2::pins,
    ),
    c(
        &["e200", "safety"],
        &[
            flag("--watch", "keep polling and print only what changes, each with the time"),
            opt("--interval-ms", Num, "MS", "--watch: time between polls (1000)"),
            opt("--seconds", Float, "", "--watch: how long (0: until Ctrl-C)"),
        ],
        JT,
        Debug,
        "an MPC5777C: lockstep, the FCCU (state by OP3, NCF status by OP10, each set NCF named and its reaction), the ERM channels, PMC and CMU events, SIU_RSR; over Core0's Nexus, nothing halted",
        e2::safety,
    ),
    c(
        &["e200", "coverage"],
        &[
            opt("--seconds", Float, "", "how long to sample (10)"),
            opt("--gap-ms", Num, "MS", "between reads (0)"),
            opt("--elf", File, "", "the running image's ELF: its function symbols"),
            opt("--walk", File, "WALK.json", "with --elf: `dulsec check IMAGE.elf --board .. --json` of the same image, to list what the walk reaches that never ran and what ran that it says can't"),
            opt("--trace", File, "TRACE.json", "an `e200 trace` file: its stepped PCs count as Core0's (start-up code runs once, before any read)"),
        ],
        JT,
        Inspect,
        "an MPC5777C: which code runs, from both cores' PC FIFOs (all eight targets a read) sampled with nothing halted, by function, against dulse's walk of the image",
        e2::coverage,
    ),
    c(
        &["e200", "edma"],
        &[
            opt("--instance", Text, "A|B", "one instance (both)"),
            opt("--channel", Text, "N,..", "these channels, in use or not (the ones in use: a TCD not all zero, or a request, interrupt or error bit)"),
            flag("--all", "every channel"),
        ],
        JT,
        Inspect,
        "an MPC5777C's eDMA: CR, ES with the error channel, the ERQ/INT/ERR/HRS sets and each channel's TCD decoded in the view its bits pick (NBYTES MLNO/MLOFFNO/MLOFFYES, CITER/BITER ELINKNO/YES); over Core0's Nexus, nothing halted",
        e2::edma,
    ),
    c(
        &["e200", "dis"],
        &[
            pos_opt("ADDR", Addr, "where to start (default: the pc if halted, else the newest PC FIFO target: nothing halted)"),
            opt("--count", Num, "N", "instructions (16)"),
            opt("--before", Num, "BYTES", "start this far before ADDR (0: VLE has 16- and 32-bit words, so a start before it may be mid-instruction)"),
            flag("--booke", "Book E code (default VLE)"),
            opt("--objdump", Text, "PATH", "a powerpc objdump (default: DORY_OBJDUMP, then powerpc-linux-gnu-objdump etc on PATH, then WSL's)"),
        ],
        JT,
        Inspect,
        "VLE disassembly around the pc, read over Nexus (the core keeps running), by binutils' objdump",
        e2::dis,
    ),
    c(&["e200", "pcfifo"], &[], JT, Inspect, "an e200z7: the last eight change-of-flow targets, oldest first, read without stopping the core", e2::pcfifo),
    c(
        &["e200", "count"],
        &[
            opt("--dac", Addr, "ADDR", "loads and stores at this word (DAC1)"),
            opt("--end", Addr, "ADDR", "with --dac: every access from ADDR up to this one, not included (DAC1-2 as a range)"),
            flag("--read", "with --dac: loads only"),
            flag("--write", "with --dac: stores only"),
            opt("--iac", Addr, "ADDR", "the instruction there completing (IAC1)"),
            flag("--insns", "every completed instruction"),
            flag("--irqs", "interrupts taken"),
            opt("--seconds", Float, "", "how long (1)"),
            opt("--every", Float, "", "seconds between running reads (0.25)"),
            opt("--word", Addr, "ADDR", "a word read at the start and the end, both halted"),
        ],
        JT,
        Inspect,
        "an e200z7: count events with the debug counter (DBCR3/DBCNT) while the core runs; halts only to set up and to read the end",
        e2::count,
    ),
    c(&["e200", "sample"], &[pos_many("ADDR", Addr, "words"), opt("--count", Num, "N", "(10)"), opt("--seconds", Float, "", "over this long")], JT, Inspect, "words read at intervals, halting the core for each", e2::sample),
    c(
        &["e200", "capture"],
        &[
            pos("ADDR", Addr, "the word, or the range's start"),
            opt("--end", Addr, "ADDR", "a range, ADDR up to this (not included): DAC1-2 as one range (DBCR2 DAC12M), r0-r31 and the code before the pc at each hit"),
            opt("--count", Num, "N", "(10)"),
            opt("--seconds", Float, "", "the longest wait for a hit (5)"),
            flag("--quiet", "a wait with no hit ends the capture with what it has, not an error"),
            flag("--read", "loads instead of stores (the loaded word is in the hit's GPRs, for a range)"),
        ],
        JT,
        Inspect,
        "a data watchpoint, stores (or loads with --read): pc, lr and the word at each hit (with --end, every access in a range)",
        e2::capture,
    ),
    c(
        &["e200", "once"],
        &[pos("RS", Num, "the OnCE register select (7 bits)"), pos_opt("VALUE", Num, "write this first"), opt("--bits", Num, "N", "the register's length (32)"), flag("--halted", "halt the core for it (resumed after, if it was running)")],
        JT,
        Debug,
        "one OnCE register by its select, raw: read, or write and read back",
        e2::once_reg,
    ),
    c(
        &["e200", "exec"],
        &[pos("WORD", Num, "the instruction word"), opt("--wbbr", Num, "V", "WBBRlow before it (0)"), flag("--ffra", "WBBRlow stands in for rA (rS for a logical op)"), flag("--booke", "a Book E word (CTL IRSTAT8 clear), not VLE")],
        JT,
        Debug,
        "run one instruction word on the halted core, as the program (its registers are changed); WBBRlow and the OSR after",
        e2::exec,
    ),
    c(
        &["e200", "nexus", "reg"],
        &[pos("INDEX", Num, "the Nexus register index (7 bits: RWCS 7, RWA 9, RWD 10)"), pos_opt("VALUE", Num, "write this first")],
        JT,
        Debug,
        "one Nexus 3 register through the OnCE (NEXUS3-ACCESS), raw: read, or write and read back; the core isn't stopped",
        e2::nexus_reg,
    ),
    c(
        &["e200", "nexus", "watch"],
        &[
            pos("ADDR", Addr, "the range's start"),
            opt("--end", Addr, "ADDR", "its last byte (ADDR|3)"),
            flag("--read", "loads only"),
            flag("--write", "stores only"),
            opt("--seconds", Float, "", "how long to wait (5)"),
            opt("--every-ms", Num, "MS", "between polls of DC1 (10)"),
        ],
        JT,
        Inspect,
        "an e200z7: Nexus data-trace range 1 as a watchpoint, latched in DC1 through WT/DTSTC; the core never stopped (exit 3 if no hit)",
        e2::nexus_watch,
    ),
    c(
        &["e200", "nexus", "bus-watch"],
        &[
            pos("ADDR", Addr, "the address the master's access is compared with"),
            opt("--client", Choice(&["nxdm", "nxdm-b", "sipi"]), "", "whose bus: eDMA_A (nxdm, the default), eDMA_B or SIPI"),
            flag("--read", "reads only"),
            flag("--write", "writes only"),
            opt("--seconds", Float, "", "how long to poll (5)"),
            opt("--every-ms", Num, "MS", "between polls (10)"),
        ],
        JT,
        Inspect,
        "an MPC5777C: a bus Nexus client's watchpoint #1 starting data trace (WT), its registers polled for anything that moves (exit 3 if nothing)",
        e2::bus_watch,
    ),
    c(
        &["e200", "gdbserver"],
        &[
            opt("--port", Num, "PORT", "on 127.0.0.1 (3333; 0 picks one, said on stderr)"),
            flag("--log", "each packet and reply on stderr"),
            opt("--cpu", Num, "N", "1: an MPC5777C's Core1 read-only, never halted (memory over Nexus, the pc from the PC FIFO, nothing else)"),
            flag("--allow-ncf42", "a session that halts Core1 too (both cores halted and resumed together), NCF 42 or not (G7398)"),
        ],
        JT,
        Debug,
        "GDB's remote protocol for one connection: registers, memory, hardware breakpoints, watchpoints (Core0's two DACs), step; an MPC5777C's two cores as threads 1 and 2: Core0 halted and run as usual, Core1 read-only and never halted (--allow-ncf42: both halted and resumed together; --cpu 1: Core1 alone, read-only); `monitor` status, flash, reset [halt], dis, safety, edma [a|b], etpu status [a|b|c]",
        e2::gdbserver,
    ),
    c(
        &["e200", "etpu", "id"],
        &[],
        JT,
        Inspect,
        "an MPC5777C: which JTAGC instruction reaches the eTPU Nexus (NDEDI, NSEDI): each candidate client's DID",
        e2::etpu_id,
    ),
    c(
        &["e200", "etpu", "status"],
        &[opt("--engine", Choice(&["a", "b", "c"]), "", "eTPU_A (a, the default), eTPU_B or eTPU_C")],
        JT,
        Inspect,
        "an MPC5777C eTPU engine through its Nexus (NDEDI): running or halted, DC, DS, and when halted the microPC and CFSR (flags, channel)",
        e2::etpu_status,
    ),
    c(
        &["e200", "etpu", "halt"],
        &[opt("--engine", Choice(&["a", "b", "c"]), "", "eTPU_A (a, the default), eTPU_B or eTPU_C"), opt("--seconds", Float, "", "how long to wait for DS DBS (1)")],
        JT,
        Debug,
        "halt an MPC5777C eTPU engine (DC DBE + DBR) at the end of its microcycle; the halt lasts while the TAP enable does (a session)",
        e2::etpu_halt,
    ),
    c(
        &["e200", "etpu", "step"],
        &[pos_opt("N", Num, "microcycles (1)"), opt("--engine", Choice(&["a", "b", "c"]), "", "eTPU_A (a, the default), eTPU_B or eTPU_C"), opt("--seconds", Float, "", "how long to wait for each halt (1)"), flag("--go", "resume at the end (DBE off)")],
        JT,
        Debug,
        "single-step an MPC5777C eTPU engine (halted first if running): the microPC, DS and CFSR after each microcycle",
        e2::etpu_step,
    ),
    c(
        &["e200", "etpu", "force"],
        &[pos("WORD", Num, "the 32-bit microinstruction"), opt("--engine", Choice(&["a", "b", "c"]), "", "eTPU_A (a, the default), eTPU_B or eTPU_C")],
        JT,
        Debug,
        "force one microinstruction into a halted MPC5777C eTPU engine (NDEDI INST): a jump moves the microPC, others leave it; the engine stays halted",
        e2::etpu_force,
    ),
    c(
        &["e200", "etpu", "break"],
        &[pos_opt("MPC", Num, "the microinstruction's byte address (word x 4)"), opt("--slot", Num, "", "breakpoint 1 (the default) or 2"), flag("--clear", "turn the slot off"), opt("--wait", Float, "", "then poll this many seconds for the halt (exit 3 if none)"), opt("--engine", Choice(&["a", "b", "c"]), "", "eTPU_A (a, the default), eTPU_B or eTPU_C")],
        JT,
        Debug,
        "an MPC5777C eTPU instruction breakpoint (NDEDI BWC/BWA), DC DBE on so it halts; the engine halts before the word runs",
        e2::etpu_break,
    ),
    c(
        &["e200", "etpu", "regs"],
        &[opt("--cpba", Num, "N", "the serviced channel's CPBA (frame at SDM + N x 8); by default found with a nonce"), opt("--aid", Num, "K", "the first of 21 scratch parameter slots in that frame (0x20): they are overwritten"), opt("--engine", Choice(&["a", "b", "c"]), "", "eTPU_A (a, the default), eTPU_B or eTPU_C")],
        JT,
        Debug,
        "an MPC5777C eTPU engine's registers (P, A-D, SR, DIOB, TCR1/2, ERTA/B, TPR, TRR, RAR, MACH/L, CHAN, bases), halted inside a thread: forced into the serviced channel's frame (found by a nonce) and read from SDM, P put back",
        e2::etpu_regs,
    ),
    c(
        &["e200", "etpu", "cbi"],
        &[pos("STATE", Choice(&["on", "off"]), "on or off"), flag("--dbe", "DC DBE with it (the debug enable)"), opt("--engine", Choice(&["a", "b", "c"]), "", "eTPU_A (a, the default), eTPU_B or eTPU_C")],
        JT,
        Debug,
        "an MPC5777C eTPU engine's DC CBI: halt it on the device's debug request (off out of reset on the DEVB), DC read back; lasts while the TAP enable does",
        e2::etpu_cbi,
    ),
    c(
        &["e200", "etpu", "go"],
        &[opt("--engine", Choice(&["a", "b", "c"]), "", "eTPU_A (a, the default), eTPU_B or eTPU_C"), flag("--keep-debug", "leave DC DBE set, so a breakpoint still halts")],
        JT,
        Debug,
        "resume an MPC5777C eTPU engine (DBR, SS clear, CBR; DBE off unless --keep-debug)",
        e2::etpu_go,
    ),
    c(
        &["e200", "nexus", "read"],
        &[pos("ADDR", Addr, "the first word"), pos("BYTES", Num, "how many (a multiple of 4)"), opt("--out", File, "", "to a file"), flag("--double", "64-bit accesses, not 32")],
        JT,
        Inspect,
        "read memory over the Nexus read/write access (RWA/RWCS/RWD), with the core running or halted as it is",
        e2::nexus_read,
    ),
    c(
        &["e200", "nexus", "write"],
        &[pos("ADDR", Addr, "the first word"), pos_many("VALUE", Num, "words"), flag("--double", "64-bit accesses (an even count of words): for SRAM whose ECC is per doubleword"), flag("--no-readback", "write only: no read after (a flash interlock write, a register with side effects on read)")],
        JT,
        Debug,
        "write words over the Nexus read/write access, with the core running or halted as it is; read back the same way",
        e2::nexus_write,
    ),
    c(
        &["e200", "peek"],
        &[
            pos("ADDR", Addr, "the first word"),
            pos_opt("WORDS", Num, "how many (1)"),
            opt("--view", Choice(&["nexus", "bypass", "cached", "mmu"]), "", "an e200z7: Nexus RWA (the bus, core not stopped); bypass (1:1, cache inhibited, the usual halted way); cached (1:1 through the D-cache); mmu (the program's TLB)"),
        ],
        JT,
        Inspect,
        "read words: halting the core for it, except a running e200z7, read over Nexus",
        e2::peek,
    ),
    c(&["e200", "poke"], &[pos("ADDR", Addr, "the first word"), pos_many("VALUE", Num, "words")], JT, Debug, "write words, read back", e2::poke),
    c(&["e200", "read"], &[pos("ADDR", Addr, "the first byte"), pos("BYTES", Num, "how many"), opt("--out", File, "", "to a file")], JT, Inspect, "read bytes: halting the core for it, except a running e200z7, read over Nexus (whole words)", e2::read),
    c(&["e200", "load"], &[pos("FILE", File, "big-endian words"), need("--at", Addr, "ADDR", "where")], JT, Debug, "write a file into RAM and read it back", e2::load),
    c(
        &["e200", "run-ram"],
        &[
            pos("FILE", File, "big-endian words"),
            need("--at", Addr, "ADDR", "where"),
            opt("--entry", Addr, "ADDR", "where it starts (--at)"),
            opt("--stop", Addr, "ADDR", "halt there"),
            opt("--seconds", Float, "", "with --stop: how long to wait (2)"),
            flag("--swt-off", "the software watchdog off first"),
            flag("--keep-mmu", "an e200z7: leave the MMU as it is (by default the BAM's map is written first, RM Table 51-2)"),
        ],
        JT,
        Debug,
        "load code into RAM and run it",
        e2::run_ram,
    ),
    c(
        &["e200", "stub"],
        &[
            need("--image", File, "", "a placed stub"),
            pos_many("CALL", Text, "NAME[:ARG..]"),
            flag("--swt-off", "the software watchdog off first"),
            flag("--keep-mmu", "an e200z7: leave the MMU as it is (by default the BAM's map is written first, RM Table 51-2)"),
        ],
        JT,
        Debug,
        "load a stub and call its exports in order",
        e2::stub,
    ),
    c(
        &["e200", "trace"],
        &[
            pos("FILE", File, "big-endian words"),
            need("--at", Addr, "ADDR", "where"),
            opt("--entry", Addr, "ADDR", "where it starts (--at)"),
            need("--steps", Num, "N", "instructions"),
            many("--fill", Text, "ADDR:BYTES", "zeroed first, read at the end"),
            many("--window", Text, "ADDR:BYTES", "recorded after each step"),
            opt("--spr", Text, "NAME,..", "the SPRs recorded"),
            flag("--through-exceptions", "record a step onto a vector and go on"),
            need("--out", File, "FILE.json", "the trace (dory-e200-trace/1)"),
        ],
        JT,
        Debug,
        "reset into debug, load, and step one instruction at a time, recording the state after each",
        e2::trace,
    ),
];
