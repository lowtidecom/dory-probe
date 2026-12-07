# FCCU NCF table in `e200 safety`
*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that real-life touch and typos.*

## NT1, pre-registered: M's NCF table on the board (nineteenth list, 2026-12-07)

M's per-NCF table (G8009) landed on dulse dev 64a9b99f as hw/docs/mpc5777c/ledger/fccu_ncf.toml: 47 `[[ncf]]`
entries, copied here as `fccu_ncf-64a9b99f.toml` (sha256 06785bed...). Dory's `e200 safety --ncf-table` (0cd57de)
reads it; on the fake it prints NCF 42's and 43's lines and the names agree with Dory's.

`nt1.sh`, 3 boots, each: reset to stock, `safety --ncf-table`; then reset --halt, devb_dual (as CD1) by run-ram,
`safety --clear-ncf 42`, `safety --ncf-table` again; reset to stock.

| # | Prediction |
|---|---|
| stock | rc 0; NCF 42 LOCKSTEP_MODE and NCF 43 ERROR_IN set, each with its 'seen:' line (42: set after every reset while Core1 is held in reset ...; 43: always set on the DEVB ...) and its note; no 'the ledger calls it' line (the names agree); `ncf_table.entries` 47 in the JSON |
| devb_dual, 42 cleared | NCF 42 'cleared'; the table run shows NCF 43 alone, with its line |
| nothing else | no other NCF set in either; stock at the end, OSR 0x201 |
