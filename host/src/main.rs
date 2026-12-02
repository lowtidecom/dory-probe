//! `dory`: the probe on its own, with no chip model (dulse-design docs/141 §141.5).
//!
//! Every command is one entry of the table in commands.rs (name, typed arguments, the level it needs, the function
//! it runs); the parser, `dory COMMAND --help`, `dory commands` and the README's command table are made from it
//! (cli.rs). `dory commands` lists them all. A few, by what they're for:
//!
//!     dory list | scan | doctor | check            what is attached and how it's wired
//!     dory peek | read | regs | watch | profile    a Cortex-M over SWD
//!     dory flash FILE ADDR                         the flash, from the part file's sectors and routine: reads
//!                                                  first, skips what is there, verifies
//!     dory bs ...                                  boundary scan, over the adapter the chain's IDCODEs pick
//!     dory e200 ... | flash ... (e200)             an e200 (MPC56xx) over JTAG and the OnCE
//!     dory serve | mcp                             a session holding the probe: JSON lines, or MCP over stdio
//!
//! Numbers are hex with 0x and decimal without. `--fake BENCH` runs against a simulated probe and target
//! (src/fake_bench.rs). `bootsel` restarts a running Dory into its boot ROM so it can be reflashed with no button
//! (scripts/reflash.ps1). The commands live in the library (src/cli.rs and the *_cli.rs files).

fn main() {
    dory_probe::cli::main(dory_probe::commands::TABLE)
}
