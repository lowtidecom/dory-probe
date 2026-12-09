//! The command line, end to end on the fake benches (src/fake_bench.rs): every command in the table has a golden
//! `--json` result (tests/golden/), an unknown flag is a `usage` error with exit code 2 on every one of them, and the
//! README's command table is the one the table makes.
//!
//! The goldens are the whole result shape (docs/148 §148.2) with the timings zeroed. After a change that is meant to
//! change them: `DORY_BLESS=1 cargo test --test cli`, then read the diff of tests/golden before committing it.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

const DORY: &str = env!("CARGO_BIN_EXE_dory");

/// A folder of fixtures the commands read, written fresh for each run (no binaries and no vendor files committed)
fn fixtures() -> PathBuf {
    // once a process: the tests run on threads, and one that saw the folder already there used to go on while the
    // first was still writing it (a missing fixture, now and then, under load)
    static ONCE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ONCE.get_or_init(write_fixtures).clone()
}

fn write_fixtures() -> PathBuf {
    let d = std::env::temp_dir().join(format!("dory-cli-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let w = |n: &str, b: &[u8]| std::fs::write(d.join(n), b).unwrap();
    w("t8.bsd", include_bytes!("data/dory_t8.bsd"));
    w("etpu.map", br"etpu_func_06        0x0180    0x0040,   64        SPARK (..\src\etpuc_spark.c)
                    0x0010    0x0040,   16        obj\etpuc_spark.eao
etpu_thread         0x0010    0x0040,   16            INIT
");
    // G9664/G9665: an image with CRANK (function 0, as the fake's ch0 CnCR reads), its globals and frame
    w("etpu-crank.map", br"etpu_func_00        0x0000    0x0040,   64        CRANK (..\src\etpuc_crank.c)
                    0x0010    0x0040,   16        obj\etpuc_crank.eao
etpu_thread         0x0010    0x0040,   16            INIT
.data (SDM)

                    Origin    Size      Scope             Name
uint8               0x0000    0x0001                          eng_pos_state
uint24              0x0001    0x0003                          eng_cycle_tcr2_ticks

SDM Segment Summary

Channel Frame Address Space Segments (one per eTPU Function / Class)

                    Origin    Size      Scope             Name
                    0x0000    0x0028                          CRANK (.chanframe_CRANK)
uint24              0x0001    0x0003                              blank_time
sint24              0x0021    0x0003                              tcr2_adjustment
uint8               0x0024    0x0001                              error
");
    std::fs::create_dir_all(d.join("lst")).unwrap();
    w("lst/etpuc_spark.lst", b"0014: 0x00287419   alu    p = p+0x8;;
");
    w("rises.log", b"2026-12-09T10:40:41Z rise cmd=e200_safety probe=P1 pin=GP8 ncf9=set released=yes
2026-12-09T10:40:42Z rise cmd=e200_safety probe=P1 pin=GP8 ncf9=clear released=yes
2026-12-10T09:00:00Z rise cmd=e200_status probe=P1 pin=GP8 ncf9=unread released=no
not a rise
");
    w("batch.txt", b"# G9572
e200 status
dory e200 halt
e200 go --tap-release
");
    // N list 15: an IAC5 enable written by dreg outlives the next command's attach, and `clear` drops it
    w("batch-dreg.txt", b"e200 dreg dbcr0 0x4000
e200 dreg dbcr0
e200 clear
e200 dreg dbcr0
");
    w("batch-fail.txt", b"e200 status
e200 peek 0xfffc0000 8 --view bypass
e200 status
");
    w("t8-qfn24.toml", include_bytes!("data/dory_t8-qfn24.toml"));
    // a Cortex-M image: SP, then the reset vector (Thumb), then a word
    let img: Vec<u8> = [0x2000_1000u32, 0x2000_0009, 0xE7FE_E7FE].iter().flat_map(|v| v.to_le_bytes()).collect();
    w("m4.bin", &img);
    // 20 KB for dory flash: over two 16 KB sectors of an F4, the second only partly
    let app: Vec<u8> = (0..0x5000u32).map(|k| (k.wrapping_mul(7) >> 2) as u8 | 1).collect();
    w("app.bin", &app);
    // e200 code, big-endian words: e_b . (a branch to itself), twice
    w("e200.bin", &[0x78, 0, 0, 0, 0x78, 0, 0, 0]);
    // the e200 fake's two-instruction stub (src/e200.rs's test): add(a, b), then the stop
    w("e200-stub.json", br#"{"part":"mpc5606bk","load":"0x40001000","bytes":"04430004000000000000","zero_from":"0x40001010","zero_len":16,"stop":"0x40001004","stack_top":"0x40002000","functions":{"add":{"addr":"0x40001000"}}}"#);
    // the same stub for the MPC5777C fake: 10 bytes, so the load ends mid-doubleword in SRAM never written (G8367)
    w("z7-stub.json", br#"{"part":"mpc5777c","load":"0x40001000","bytes":"04430004000000000000","zero_from":"0x40001010","zero_len":16,"stop":"0x40001004","stack_top":"0x40002000","functions":{"add":{"addr":"0x40001000"}}}"#);
    // three e_b . words: a load that ends mid-doubleword (G8367)
    w("e200-12.bin", &[0x78, 0, 0, 0, 0x78, 0, 0, 0, 0x78, 0, 0, 0]);
    w("m4-stub.json", br#"{"part":"fake","load":"0x20000100","bytes":"7047000000be0000","zero_from":"0x20000108","zero_len":0,"stop":"0x20000104","stack_top":"0x20001000","functions":{"ret":{"addr":"0x20000101"}}}"#);
    w("syms.txt", b"main 0x08000100\nloop 0x08000104\n");
    // docs/153's spike: run 3's capture of PD5 on the F407 board (GP0-GP7 at 1 MHz), hello 9600 and CR LF
    w("uart-9600.bin", &std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../bench/la-2026-12-03/f407-uart/run3-fixed-delay/gp0-7-9600.bin")).unwrap());
    // two pins of the fake F4's GPIOA, STM32-style (tests/pins.rs)
    let pin = |n: u32| {
        let f2 = |v: u32| (format!("{:#x}", 3u32 << (2 * n)), format!("{:#x}", v << (2 * n)));
        let op = |a: u32, (m, v): (String, String)| format!(r#"{{"addr":"{a:#010x}","mask":"{m}","value":"{v}"}}"#);
        let b = |v: u32| (format!("{:#x}", 1u32 << n), format!("{:#x}", v << n));
        format!(
            r#"{{"name":"PA{n}","read":"0x40020010","bit":{n},"ops":{{"pull_up":[{},{}],"pull_down":[{},{}],"drive_high":[{},{},{}],"drive_low":[{},{},{}]}}}}"#,
            op(0x4002_0000, f2(0)),
            op(0x4002_000C, f2(1)),
            op(0x4002_0000, f2(0)),
            op(0x4002_000C, f2(2)),
            op(0x4002_0014, b(1)),
            op(0x4002_000C, f2(0)),
            op(0x4002_0000, f2(1)),
            op(0x4002_0014, b(0)),
            op(0x4002_000C, f2(0)),
            op(0x4002_0000, f2(1)),
        )
    };
    let list = format!(r#"{{"part":"fake","source":"tests/cli.rs","setup":[{{"addr":"0x40023830","mask":"0x1","value":"0x1"}}],"registers":["0x40020014","0x4002000c","0x40020000"],"pins":[{},{}]}}"#, pin(9), pin(10));
    w("f4-pins.json", list.as_bytes());
    // the T8's pins by their BSDL names, with the same STM32-style ops: the Arm shape's adapter runs them on its core
    w("t8-pins.json", list.replace("PA9", "P0").replace("PA10", "P1").as_bytes());
    // a dulse hw folder for `e200 audit` (G8473): a CRC-like block laid over the FCCU words the fake has (it bus-errors
    // at the real CRC): CFG1 on NCF_TO 0xFFFF (POLYG 3, ERR007116's never), ST.K on CFG_TO 6 (not 1 or 2), and a
    // store-order rule; MODX on the same word is a module with MDIS 1, for `periph --survey` (G9214); an SIU.HLT1 on the
    // fake's HLT2 word (0x8000e333) with a field MODY at bit 0, and a block MODY the model gives no gate (G9218)
    std::fs::create_dir_all(d.join("audit-hw/svd/nxp")).unwrap();
    w("audit-hw/mpc5777c.protocols.toml", b"device = \"MPC5777C\"\nprotocols_files = [\"rules.toml\"]\n");
    w("audit-hw/rules.toml", b"[field_constraints]\n\"MODY.CR.EN\" = { never = true, when_value = 1, cite = \"G9218 fixture\" }\n\"CRC.CFG1.POLYG\" = { never = true, when_value = 3, cite = \"ERR007116\" }\n\"CRC.ST.K\" = { only = [1, 2], fix = \"K 1 or 2\" }\n\"CRC.CFG1.INV\" = { requires = \"CFG1.POLYG==1\" }\n[peripherals.MODZ]\ntransitions = [{ from = \"Running\", to = \"Halted\", on = \"write SIU.HLT1.MODY=1 && SIU.HLT1.MODW=1\" }]\n[peripherals.MODV]\ntransitions = [{ from = \"Running\", to = \"Halted\", on = \"write SIU.HLT1.MODY=1 && SIU.HLT1.MODU=1\" }]\n");
    w("audit-hw/svd/nxp/MPC5777C.svd", b"<peripheral>\n<name>CRC</name>\n<baseAddress>0xC3F800B4</baseAddress>\n<registers>\n<register>\n<name>CFG1</name>\n<addressOffset>0x0</addressOffset>\n<size>32</size>\n<resetValue>0x00000000</resetValue>\n<fields>\n<field>\n<name>POLYG</name>\n<bitOffset>2</bitOffset>\n<bitWidth>2</bitWidth>\n</field>\n<field>\n<name>INV</name>\n<bitOffset>5</bitOffset>\n<bitWidth>1</bitWidth>\n</field>\n</fields>\n</register>\n<register>\n<name>ST</name>\n<addressOffset>0x6</addressOffset>\n<size>16</size>\n<resetValue>0x0003</resetValue>\n<fields>\n<field>\n<name>K</name>\n<bitOffset>0</bitOffset>\n<bitWidth>4</bitWidth>\n</field>\n</fields>\n</register>\n</registers>\n</peripheral>\n<peripheral>\n<name>MODX</name>\n<baseAddress>0xC3F800B4</baseAddress>\n<registers>\n<register>\n<name>MCR</name>\n<addressOffset>0x0</addressOffset>\n<size>32</size>\n<resetValue>0x00000000</resetValue>\n<fields>\n<field>\n<name>MDIS</name>\n<bitOffset>0</bitOffset>\n<bitWidth>1</bitWidth>\n</field>\n</fields>\n</register>\n<register>\n<name>DATA</name>\n<addressOffset>0x4</addressOffset>\n<size>32</size>\n<resetValue>0x00000000</resetValue>\n</register>\n</registers>\n</peripheral>\n<peripheral>\n<name>SIU</name>\n<baseAddress>0xC3F909BC</baseAddress>\n<registers>\n<register>\n<name>HLT1</name>\n<addressOffset>0x0</addressOffset>\n<size>32</size>\n<resetValue>0x00000000</resetValue>\n<fields>\n<field>\n<name>MODY</name>\n<bitOffset>0</bitOffset>\n<bitWidth>1</bitWidth>\n</field>\n<field>\n<name>MODW</name>\n<bitOffset>1</bitOffset>\n<bitWidth>1</bitWidth>\n</field>\n<field>\n<name>MODU</name>\n<bitOffset>2</bitOffset>\n<bitWidth>1</bitWidth>\n</field>\n</fields>\n</register>\n</registers>\n</peripheral>\n<peripheral>\n<name>MODY</name>\n<baseAddress>0xC3F800B4</baseAddress>\n<registers>\n<register>\n<name>CR</name>\n<addressOffset>0x0</addressOffset>\n<size>32</size>\n<resetValue>0x00000000</resetValue>\n<fields>\n<field>\n<name>EN</name>\n<bitOffset>0</bitOffset>\n<bitWidth>1</bitWidth>\n</field>\n</fields>\n</register>\n</registers>\n</peripheral>\n<peripheral>\n<name>MODZ</name>\n<baseAddress>0xC3F800B4</baseAddress>\n<registers>\n<register>\n<name>CR</name>\n<addressOffset>0x0</addressOffset>\n<size>32</size>\n<resetValue>0x00000000</resetValue>\n</register>\n</registers>\n</peripheral>\n<peripheral>\n<name>MODV</name>\n<baseAddress>0xC3F800B4</baseAddress>\n<registers>\n<register>\n<name>CR</name>\n<addressOffset>0x0</addressOffset>\n<size>32</size>\n<resetValue>0x00000000</resetValue>\n</register>\n</registers>\n</peripheral>\n");
    // `periph --survey --at-reset --expect` files (G9841): FLEXCAN_A.MCR as the fake has it, then one bit off; with a
    // register Dory doesn't read, one it never reads (G4) and one not in the SVD
    let ex = |mcr: &str| format!(r#"{{"source":"tests/cli.rs","registers":{{"FLEXCAN_A.MCR":{{"value":"{mcr}","mask":"0xFFFFFFFF","from":"SVD"}},"FLEXCAN_A.RXFIR":{{"value":"0x0","mask":"0xFFFFFFFF","from":"SVD"}},"TDM.TDRSR":{{"value":"0x0","mask":"0x1","from":"SVD"}},"NOPE.X":{{"value":"0x0","mask":"0x1","from":"SVD"}}}}}}"#);
    w("expect-ok.json", ex("0x5980000F").as_bytes());
    w("expect-off.json", ex("0x5980000E").as_bytes());
    // G9848: a 16-bit register sharing its word with a read-effect one (ESCI CR2 beside SDR), laid over FlexCAN_A's
    // MCR (0x5980000F): HI reads 0x5980 and has the effect, LO is 0x000F and gets read alone
    std::fs::create_dir_all(d.join("half-hw/svd/nxp")).unwrap();
    w("half-hw/mpc5777c.protocols.toml", b"device = \"MPC5777C\"
protocols_files = []
[read_effects]
\"HALF.HI\" = \"fixture: a read pops something\"
");
    w("half-hw/svd/nxp/MPC5777C.svd", b"<peripheral>
<name>HALF</name>
<baseAddress>0xFFFC0000</baseAddress>
<registers>
<register>
<name>HI</name>
<addressOffset>0x0</addressOffset>
<size>16</size>
<resetValue>0x0</resetValue>
</register>
<register>
<name>LO</name>
<addressOffset>0x2</addressOffset>
<size>16</size>
<resetValue>0x0</resetValue>
</register>
</registers>
</peripheral>
");
    w("expect-half.json", br#"{"registers":{"HALF.LO":{"value":"0x000F","mask":"0xFFFF","from":"fixture"}}}"#);
    // a dulse hw folder with FlexCAN_A's MCR, RXFGMASK and RXFIR, for `periph` leaving RXFIR unread (G9831)
    std::fs::create_dir_all(d.join("can-hw/svd/nxp")).unwrap();
    w("can-hw/mpc5777c.protocols.toml", b"device = \"MPC5777C\"
protocols_files = []
");
    w("can-hw/svd/nxp/MPC5777C.svd", b"<peripheral>
<name>FLEXCAN_A</name>
<baseAddress>0xFFFC0000</baseAddress>
<registers>
<register>
<name>MCR</name>
<addressOffset>0x0</addressOffset>
<size>32</size>
<resetValue>0x5980000F</resetValue>
</register>
<register>
<name>RXFGMASK</name>
<addressOffset>0x48</addressOffset>
<size>32</size>
<resetValue>0x00000000</resetValue>
</register>
<register>
<name>RXFIR</name>
<addressOffset>0x4C</addressOffset>
<size>32</size>
<resetValue>0x00000000</resetValue>
</register>
</registers>
</peripheral>
<peripheral>
<name>SSCM</name>
<baseAddress>0xFFFF8000</baseAddress>
<registers>
<register>
<name>STATUS</name>
<addressOffset>0x0</addressOffset>
<size>16</size>
<resetValue>0x0</resetValue>
</register>
<register>
<name>LCSTAT</name>
<addressOffset>0x34</addressOffset>
<size>32</size>
<resetValue>0x0</resetValue>
</register>
</registers>
</peripheral>
<peripheral>
<name>TDM</name>
<baseAddress>0xFFF18000</baseAddress>
<registers>
<register>
<name>TDRSR</name>
<addressOffset>0x0</addressOffset>
<size>32</size>
<resetValue>0x0</resetValue>
</register>
</registers>
</peripheral>
");
    // a dulse hw folder for `e200 intc` (G8865), its enables laid over words the fake has: A's reads 1 (live), B's 0 (a
    // priority, not enabled), C's 1 with PRI 0, D's on DSPI_A.TCR, which the fake has no model of (bus error: unread), E's on IACKR_PRC0, which must
    // never be read (the fake bus-errors one, so a read would show as INTC in the bus errors)
    // G9537: two sources whose blocks are halted on the etpuoff fake (SIU_HLT1 0x5f38ff80): DSPI_A by its own bit
    // (DSPIA, the model's gate) and REACM2, which has no bit of its own and is halted with eTPU_C (RM §38.1)
    std::fs::create_dir_all(d.join("halt-hw/svd/nxp")).unwrap();
    w("halt-hw/mpc5777c.protocols.toml", b"device = \"MPC5777C\"
protocols_files = [\"irq.toml\"]
");
    w("halt-hw/irq.toml", b"[interrupts]
\"R\" = { value = 8 }
\"S\" = { value = 9 }
[interrupt_enables]
\"R\" = { fields = [\"REACM2.MCR.GIEN\"] }
\"S\" = { fields = [\"DSPI_A.RSER.TCF_RE\"] }
[peripherals.DSPI_A]
transitions = [{ to = \"Halted\", on = \"write SIU.HLT1.DSPIA=1\" }]
");
    w("halt-hw/svd/nxp/MPC5777C.svd", b"<peripheral>
<name>SIU</name>
<baseAddress>0xC3F90000</baseAddress>
<registers>
<register>
<name>HLT1</name>
<addressOffset>0x9A4</addressOffset>
<size>32</size>
<resetValue>0x00000000</resetValue>
<fields>
<field>
<name>DSPIA</name>
<bitOffset>8</bitOffset>
<bitWidth>1</bitWidth>
</field>
<field>
<name>ETPUC</name>
<bitOffset>27</bitOffset>
<bitWidth>1</bitWidth>
</field>
</fields>
</register>
</registers>
</peripheral>
<peripheral>
<name>CSE</name>
<baseAddress>0xFFF14000</baseAddress>
<registers>
<register>
<name>SR</name>
<addressOffset>0x4</addressOffset>
<size>32</size>
<resetValue>0x00000000</resetValue>
<fields>
<field>
<name>BSY</name>
<bitOffset>0</bitOffset>
<bitWidth>1</bitWidth>
</field>
</fields>
</register>
</registers>
</peripheral>
<peripheral>
<name>REACM2</name>
<baseAddress>0xFFE04000</baseAddress>
<registers>
<register>
<name>MCR</name>
<addressOffset>0x0</addressOffset>
<size>32</size>
<resetValue>0x00000000</resetValue>
<fields>
<field>
<name>GIEN</name>
<bitOffset>24</bitOffset>
<bitWidth>1</bitWidth>
</field>
</fields>
</register>
</registers>
</peripheral>
<peripheral>
<name>DSPI_A</name>
<baseAddress>0xFFF90000</baseAddress>
<registers>
<register>
<name>RSER</name>
<addressOffset>0x30</addressOffset>
<size>32</size>
<resetValue>0x00000000</resetValue>
<fields>
<field>
<name>TCF_RE</name>
<bitOffset>31</bitOffset>
<bitWidth>1</bitWidth>
</field>
</fields>
</register>
</registers>
</peripheral>
");
    std::fs::create_dir_all(d.join("intc-hw/svd/nxp")).unwrap();
    w("intc-hw/mpc5777c.protocols.toml", b"device = \"MPC5777C\"
protocols_files = [\"irq.toml\"]
");
    w("intc-hw/irq.toml", b"[interrupts]
\"INTC_SW1\" = { value = 1 }
\"A\" = { value = 8 }
\"B\" = { value = 9 }
\"C\" = { value = 10 }
\"D\" = { value = 11 }
\"E\" = { value = 300 }
[interrupt_enables]
\"A\" = { fields = [\"FCCU.NCF_S1.B10\"] }
\"B\" = { fields = [\"FCCU.NCF_S1.B0\"] }
\"C\" = { fields = [\"FCCU.CFG.B13\"] }
\"D\" = { fields = [\"DSPI_A.TCR.E\"] }
\"E\" = { fields = [\"INTC.IACKR_PRC0.INTVEC\"] }
");
    w("intc-hw/svd/nxp/MPC5777C.svd", b"<peripheral>
<name>FCCU</name>
<baseAddress>0xC3F80000</baseAddress>
<registers>
<register>
<name>NCF_S1</name>
<addressOffset>0x84</addressOffset>
<size>32</size>
<resetValue>0x00000000</resetValue>
<fields>
<field>
<name>B10</name>
<bitOffset>10</bitOffset>
<bitWidth>1</bitWidth>
</field>
<field>
<name>B0</name>
<bitOffset>0</bitOffset>
<bitWidth>1</bitWidth>
</field>
</fields>
</register>
<register>
<name>CFG</name>
<addressOffset>0x4C</addressOffset>
<size>32</size>
<resetValue>0x00000000</resetValue>
<fields>
<field>
<name>B13</name>
<bitOffset>13</bitOffset>
<bitWidth>1</bitWidth>
</field>
</fields>
</register>
</registers>
</peripheral>
<peripheral>
<name>DSPI_A</name>
<baseAddress>0xFFF90000</baseAddress>
<registers>
<register>
<name>TCR</name>
<addressOffset>0x8</addressOffset>
<size>32</size>
<resetValue>0x00000000</resetValue>
<fields>
<field>
<name>E</name>
<bitOffset>0</bitOffset>
<bitWidth>1</bitWidth>
</field>
</fields>
</register>
</registers>
</peripheral>
<peripheral>
<name>INTC</name>
<baseAddress>0xFFF48000</baseAddress>
<registers>
<register>
<name>IACKR_PRC0</name>
<addressOffset>0x10</addressOffset>
<size>32</size>
<resetValue>0x00000000</resetValue>
<fields>
<field>
<name>INTVEC</name>
<bitOffset>2</bitOffset>
<bitWidth>9</bitWidth>
</field>
</fields>
</register>
</registers>
</peripheral>
");
    // an etpu_crank_auto.h cut down (Set 2's names and offsets) for `e200 etpu params` (G8866), with a global the frame
    // mustn't show
    w("crank_auto.h", b"#define FS_ETPU_CRANK_FUNCTION_NUMBER  1
#define FS_ETPU_CRANK_NUM_PARMS 0x0060
#define FS_ETPU_CRANK_TOOTH_COUNT_OFFSET 0x0000
#define FS_ETPU_CRANK_TOOTH_TIME_OFFSET 0x0001
#define FS_ETPU_CRANK_PHYSICAL_CRANK_TEETH_OFFSET 0x0004
#define FS_ETPU_CRANK_TICKS_PER_TOOTH_OFFSET 0x0005
#define FS_ETPU_CRANK_LINK_1_OFFSET 0x0034
#define FS_ETPU_ENG_POS_SYNC_STATUS_GLOBAL_OFFSET 0x0005
");
    // a probe source's slot lines (session H's run.py format) for `e200 results` (G8874)
    w("p999.s", b"#@slots 6
#@ 0 | ran to the end | v == 0x999 |
#@ 2 | the count | v > 0 |
#@control 2 | the control | v == 0 |
#@ * | all | True |
");
    // a board file (docs/147 §147.7) for the f4 bench's part file
    w("board.csv", b"pin,test,net,expect,why\nPE9,yes,N1,,\nPE10,pull,N2,,a pull-up only\nPE11,skip,,,the debugger's\n");
    d
}

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

/// `dory ARGS` in the fixtures folder; one that runs past a minute is killed (a hang fails its case, not the run)
fn dory(args: &[&str]) -> Out {
    use std::io::Read;
    use std::process::Stdio;
    let mut child = Command::new(DORY).args(args).env_remove("DULSE_HW").env("DORY_FAKE_STRICT", "1").current_dir(fixtures()).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let (mut so, mut se) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let t_out = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = so.read_to_string(&mut s);
        s
    });
    let t_err = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = se.read_to_string(&mut s);
        s
    });
    let t0 = std::time::Instant::now();
    let code = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st.code().unwrap_or(-1);
        }
        if t0.elapsed() > std::time::Duration::from_secs(60) {
            let _ = child.kill();
            let _ = child.wait();
            break -2;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    Out { code, stdout: t_out.join().unwrap(), stderr: t_err.join().unwrap() }
}

/// A number followed by a unit of time or speed, in text, as N: "402136 B/s in 3 ms" -> "N B/s in N ms"
fn timeless(s: &str) -> String {
    let words: Vec<&str> = s.split(' ').collect();
    let unit = |w: &str| ["B/s", "KB/s", "ms", "s", "us"].iter().any(|u| w.trim_end_matches([')', ',', ';', ':']) == *u);
    words
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let num = !w.is_empty() && w.trim_start_matches('(').chars().all(|c| c.is_ascii_digit() || c == '.');
            if num && words.get(i + 1).is_some_and(|n| unit(n)) {
                if w.starts_with('(') { "(N".to_string() } else { "N".to_string() }
            } else {
                w.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Timings zeroed: they differ run to run
fn normalise(v: &mut Value) {
    if let Value::String(s) = v {
        *s = timeless(s);
        return;
    }
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                // polls: how many times a watch read its register in its time, so a count of wall-clock too
                let timing = ["elapsed_ms", "seconds", "us", "secs", "polls"].contains(&k.as_str()) || k.ends_with("_s") || k.ends_with("_ms") || k.ends_with("_us") || k.ends_with("_secs");
                if timing && x.is_number() {
                    *x = Value::from(0);
                } else if timing && x.is_array() {
                    // erase_s: [[sector, seconds]..]
                    for e in x.as_array_mut().unwrap() {
                        if let Some(a) = e.as_array_mut() {
                            if let Some(last) = a.last_mut() {
                                *last = Value::from(0);
                            }
                        }
                    }
                } else {
                    normalise(x);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(normalise),
        _ => {}
    }
}

/// The cases: a name (the golden file's) and the arguments, `--json` added. Every command in the table is in here
/// at least once (checked by `every_command_has_a_case`).
const CASES: &[(&str, &[&str])] = &[
    ("commands", &["commands"]),
    ("list", &["list", "--fake", "f4"]),
    ("serve", &["serve", "--fake", "f4"]),
    ("serve-inspect", &["serve", "--fake", "e200", "--max-level", "inspect"]),
    ("mcp", &["mcp", "--fake", "f4"]),
    ("lock-status", &["lock", "status", "--fake", "f4"]),
    ("lock-show", &["lock", "show", "--fake", "f4"]),
    ("lock-set", &["lock", "set", "debug", "--fake", "f4"]),
    ("lock-set-same", &["lock", "set", "full", "--fake", "f4", "--list", "stm32f42x"]),
    ("lock-raise-no-press", &["lock", "raise", "full", "--fake", "f4"]),
    ("uart-read", &["uart", "read", "--seconds", "0.05", "--fake", "f4"]),
    ("uart-read-until-timeout", &["uart", "read", "--seconds", "0.05", "--until", "ready", "--fake", "f4"]),
    ("uart-send", &["uart", "send", r"hello\r\n", "--port", "1", "--fake", "f4"]),
    ("la-arm", &["la", "arm", "--pins", "GP0-GP7", "--rate", "1M", "--depth", "4096", "--trigger", "low:GP5", "--pre", "10%", "--fake", "f4"]),
    ("la-read", &["la", "read", "--wait", "0", "--fake", "f4"]),
    ("la-capture", &["la", "capture", "--pins", "GP5,GP13", "--rate", "2M", "--depth", "2ms", "--uart", "GP5:9600", "--fake", "f4"]),
    ("la-too-fast", &["la", "capture", "--pins", "GP0-GP15", "--rate", "50M", "--fake", "f4"]),
    ("la-pre-needs-pin", &["la", "arm", "--pre", "10%", "--fake", "f4"]),
    ("la-decode-bin", &["la", "decode", "uart-9600.bin", "--pins", "GP0-GP7", "--rate", "1M", "--uart", "GP5"]),
    ("bus-uart-capture", &["bus", "uart", "PA9", "--text", "hi", "--via", "core-direct", "--baud", "9600", "--allow", "PA9", "--capture", "GP5", "--fake", "f4", "--khz", "4000"]),
    ("uart-reset-capture", &["uart", "reset-capture", "--seconds", "0.05", "--until", "boot", "--fake", "f4"]),
    ("trigger", &["trigger", "--cycles", "150", "--width", "0.1", "--shots", "2", "--fake", "f4"]),
    ("trigger-at", &["trigger", "--at", "ack", "--until", "parity", "--poke", "0x20000000=0xdeadbeef", "--fake", "f4"]),
    ("trigger-on-pin", &["trigger", "--on-pin", "falling", "--delay", "1.5", "--width", "0.2", "--measure", "--shots", "2", "--fake", "f4"]),
    ("uart-selftest", &["uart", "selftest", "--bytes", "100", "--baud", "1000000", "--fake", "f4"]),
    ("scan-f4", &["scan", "--fake", "f4"]),
    ("scan-e200", &["scan", "--fake", "e200"]),
    ("scan-not-arm", &["scan", "--fake", "not-arm"]),
    ("scan-not-arm-swd-only", &["scan", "--fake", "not-arm", "--swd-only"]),
    ("check-not-arm", &["check", "--fake", "not-arm"]),
    ("scan-swd-only", &["scan", "--fake", "f4", "--swd-only", "--khz", "4000"]),
    ("parts-list", &["parts", "list"]),
    ("parts-show-stm32f42x", &["parts", "show", "stm32f42x"]),
    ("parts-show-mpc5606b", &["parts", "show", "mpc5606b"]),
    ("info", &["info", "--fake", "f4"]),
    ("pads", &["pads", "--fake", "f4"]),
    ("doctor", &["doctor", "--fake", "f4", "--reads", "1"]),
    ("bootsel", &["bootsel", "--fake", "f4"]),
    ("reboot", &["reboot", "--fake", "f4"]),
    ("tck-scan-jtag", &["tck-scan", "--fake", "f4"]),
    ("tck-scan-swd", &["tck-scan", "--fake", "f4", "--swd", "--ram", "0x20000000:16"]),
    ("tck-scan-e200", &["tck-scan", "--fake", "e200", "--bits", "256"]),
    ("tck-cache", &["tck-cache", "--fake", "f4"]),
    ("tck-cache-clear", &["tck-cache", "clear", "--fake", "f4"]),
    ("read", &["read", "0x20000010", "8", "--fake", "f4"]),
    ("peek", &["peek", "0xE000ED00", "--fake", "f4"]),
    ("peek-decimal", &["peek", "0d536870928", "--fake", "f4", "--khz", "4000"]),
    ("peek-bare-address-refused", &["peek", "40000000", "--fake", "f4"]),
    ("poke", &["poke", "0x20000020", "0x12345678", "--fake", "f4", "--khz", "4000"]),
    ("halt", &["halt", "--fake", "f4", "--khz", "4000"]),
    ("go", &["go", "--fake", "f4", "--khz", "4000"]),
    ("step", &["step", "2", "--fake", "f4", "--khz", "4000"]),
    ("regs", &["regs", "--fake", "f4", "--khz", "4000"]),
    ("why", &["why", "--fake", "f4", "--khz", "4000"]),
    ("cont-timeout", &["cont", "--seconds", "0.1", "--fake", "f4", "--khz", "4000"]),
    ("reset-halt", &["reset", "--halt", "--fake", "f4", "--khz", "4000"]),
    ("reset-pin", &["reset", "--pin", "--fake", "f4", "--khz", "4000"]),
    ("bp-set", &["bp", "0x08000104", "--fake", "f4", "--khz", "4000"]),
    ("bp-list", &["bp", "--list", "--fake", "f4", "--khz", "4000"]),
    ("bp-clear", &["bp", "--clear", "--fake", "f4", "--khz", "4000"]),
    ("wp-set", &["wp", "0x20000010", "--write", "--fake", "f4", "--khz", "4000"]),
    ("wp-list", &["wp", "--list", "--fake", "f4", "--khz", "4000"]),
    ("wp-clear", &["wp", "--clear", "0x20000010", "--fake", "f4", "--khz", "4000"]),
    ("watch", &["watch", "0x20000010", "0xE000ED00", "--seconds", "0.002", "--every-us", "1000", "--fake", "f4", "--khz", "4000"]),
    ("capture", &["capture", "0x20000010", "--count", "2", "--fake", "f4", "--khz", "4000"]),
    ("capture-host", &["capture", "0x20000010", "--count", "2", "--host", "--fake", "f4", "--khz", "4000"]),
    ("profile", &["profile", "--seconds", "0.001", "--base", "0x08000000", "--syms", "syms.txt", "--fake", "f4", "--khz", "4000"]),
    ("faults", &["faults", "--seconds", "0.001", "--fake", "f4", "--khz", "4000"]),
    ("run-ram", &["run-ram", "m4.bin", "--fake", "f4", "--khz", "4000"]),
    ("stub-unknown-call", &["stub", "--image", "m4-stub.json", "nope", "--fake", "f4", "--khz", "4000"]),
    ("pins", &["pins", "--list", "f4-pins.json", "--fake", "f4", "--khz", "4000"]),
    ("pins-part-file", &["pins", "--board", "board.csv", "--no-walk", "--fake", "f4", "--khz", "4000"]),
    ("pins-find", &["pins", "find", "--pins", "2,3,6,7,8,9", "--fake", "f4"]),
    ("pins-find-swd-only", &["pins", "find", "--pins", "8,9,10", "--swd-only", "--fake", "f4"]),
    ("pins-find-refused", &["pins", "find", "--pins", "2,3,5,25", "--fake", "f4"]),
    ("pins-find-reset", &["pins", "find", "--pins", "2,3,6,7,8,9,10", "--reset-search", "--fake", "f4-rst"]),
    ("pins-find-reset-none", &["pins", "find", "--pins", "2,3,8,9", "--swd-only", "--reset-search", "--fake", "f4"]),
    ("rom", &["rom", "--fake", "f4", "--khz", "4000"]),
    ("flash", &["flash", "app.bin", "0x08008000", "--fake", "f4", "--khz", "4000"]),
    ("flash-f407", &["flash", "app.bin", "0x080E0000", "--fake", "f407", "--khz", "4000"]),
    ("flash-f407-past-1mb", &["flash", "app.bin", "0x08100000", "--fake", "f407", "--khz", "4000"]),
    ("flash-outside", &["flash", "m4.bin", "0x20000000", "--fake", "f4", "--khz", "4000"]),
    ("flash-commit-stale", &["flash", "app.bin", "0x08008000", "--commit", "0123456789abcdef", "--fake", "f4", "--khz", "4000"]),
    ("flash-plan", &["flash", "plan", "app.bin", "0x08008000", "--fake", "f4", "--khz", "4000"]),
    ("flash-verify", &["flash", "verify", "app.bin", "0x08008000", "--fake", "f4", "--khz", "4000"]),
    ("flash-erase", &["flash", "erase", "0x08004000", "0x08100000", "--fake", "f4", "--khz", "4000"]),
    ("swo", &["swo", "--fake", "f4", "--khz", "4000"]),
    ("swo-off", &["swo", "off", "--fake", "f4", "--khz", "4000"]),
    ("check-f4", &["check", "--fake", "f4", "--samples", "8"]),
    ("check-f4-pins", &["check", "--fake", "f4", "--samples", "8", "--list", "f4-pins.json", "--walk"]),
    ("check-e200", &["check", "--fake", "e200", "--samples", "2"]),
    ("check-bs-t8", &["check", "--fake", "bs-t8", "--bsdl", "t8.bsd"]),
    ("pkg-show", &["pkg", "show", "stm32f40x"]),
    ("pkg-show-t8", &["pkg", "show", "--package", "t8-qfn24.toml", "--bsdl", "t8.bsd"]),
    ("pkg-get", &["pkg", "get", "PA9", "PA10", "PA13", "--fake", "f4", "--khz", "4000"]),
    ("pkg-get-setup", &["pkg", "get", "PA9", "PE2", "PG13", "--setup", "--fake", "f4", "--khz", "4000"]),
    ("pkg-get-setup-bs", &["pkg", "get", "--setup", "--via", "bs", "--package", "t8-qfn24.toml", "--fake", "bs-t8", "--bsdl", "t8.bsd", "--khz", "1000"]),
    ("pkg-take-not-a-session", &["pkg", "take", "--fake", "f4", "--khz", "4000"]),
    ("pkg-release-nothing", &["pkg", "release", "--fake", "f4", "--khz", "4000"]),
    ("pkg-get-bs", &["pkg", "get", "--via", "bs", "--package", "t8-qfn24.toml", "--fake", "bs-t8", "--bsdl", "t8.bsd", "--khz", "1000"]),
    ("pkg-set", &["pkg", "set", "PA9=high", "PA10=up", "41=down", "--allow", "PA9", "--fake", "f4", "--khz", "4000"]),
    ("pkg-set-no-board", &["pkg", "set", "PA9=high", "--fake", "f4", "--khz", "4000"]),
    ("pkg-set-debug-pin", &["pkg", "set", "PA13=up", "--fake", "f4", "--khz", "4000"]),
    ("pkg-set-supply", &["pkg", "set", "VDD=low", "--fake", "f4", "--khz", "4000"]),
    ("pkg-set-board-floats", &["pkg", "set", "PE9=high", "--board", "board.csv", "--fake", "f4", "--khz", "4000"]),
    ("pkg-set-board-pull", &["pkg", "set", "PE10=low", "--board", "board.csv", "--fake", "f4", "--khz", "4000"]),
    ("pkg-set-bs", &["pkg", "set", "P0=high", "P1=in", "--via", "bs", "--allow", "P0", "--package", "t8-qfn24.toml", "--fake", "bs-t8", "--bsdl", "t8.bsd", "--khz", "1000"]),
    ("pkg-set-bs-pull", &["pkg", "set", "P0=up", "--via", "bs", "--package", "t8-qfn24.toml", "--fake", "bs-t8", "--bsdl", "t8.bsd", "--khz", "1000"]),
    ("pkg-cross", &["pkg", "cross", "P0", "P1", "--allow", "P0,P1", "--list", "t8-pins.json", "--package", "t8-qfn24.toml", "--fake", "bs-t8", "--bsdl", "t8.bsd", "--khz", "1000"]),
    ("bus-i2c", &["bus", "i2c", "0x76", "--write", "d0", "--read", "1", "--scl", "PB8", "--sda", "PB9", "--allow", "PB8,PB9", "--fake", "f4-bus", "--khz", "4000"]),
    ("bus-i2c-pull-none", &["bus", "i2c", "0x76", "--write", "d0", "--read", "1", "--pull", "none", "--scl", "PB8", "--sda", "PB9", "--allow", "PB8,PB9", "--fake", "f4-bus", "--khz", "4000"]),
    ("bus-i2c-pull-bad", &["bus", "i2c", "0x76", "--pull", "down", "--scl", "PB8", "--sda", "PB9", "--allow", "PB8,PB9", "--fake", "f4-bus", "--khz", "4000"]),
    ("bus-i2c-refused", &["bus", "i2c", "0x76", "--read", "1", "--scl", "PB8", "--sda", "PB9", "--fake", "f4-bus", "--khz", "4000"]),
    ("bus-i2c-scan", &["bus", "i2c-scan", "--scl", "PB8", "--sda", "PB9", "--allow", "PB8,PB9", "--fake", "f4-bus", "--khz", "4000"]),
    ("bus-i2c-bang", &["bus", "i2c", "0x76", "--write", "d0", "--read", "2", "--bang", "--scl", "PB8", "--sda", "PB9", "--allow", "PB8,PB9", "--fake", "f4-bus", "--khz", "4000"]),
    ("bus-i2c-direct", &["bus", "i2c", "0x76", "--write", "d0", "--read", "1", "--via", "core-direct", "--scl", "PB8", "--sda", "PB9", "--allow", "PB8,PB9", "--fake", "f4-bus", "--khz", "4000"]),
    ("bus-i2c-mixed", &["bus", "i2c", "0x76", "--read", "1", "--scl", "PB8", "--sda", "PC9", "--allow", "PB8,PC9", "--fake", "f4-bus", "--khz", "4000"]),
    ("bus-i2c-read-5", &["bus", "i2c", "0x76", "--write", "d0", "--read", "5", "--scl", "PB8", "--sda", "PB9", "--allow", "PB8,PB9", "--fake", "f4-bus", "--khz", "4000"]),
    ("bus-i2c-fast", &["bus", "i2c", "0x76", "--read", "1", "--hz", "400000", "--scl", "PB8", "--sda", "PB9", "--allow", "PB8,PB9", "--fake", "f4-bus", "--khz", "4000"]),
    ("bus-i2c-scan-bang", &["bus", "i2c-scan", "--bang", "--scl", "PB8", "--sda", "PB9", "--allow", "PB8,PB9", "--fake", "f4-bus", "--khz", "4000"]),
    ("bus-spi", &["bus", "spi", "--jedec", "--cs", "PA4", "--sck", "PA5", "--mosi", "PA7", "--miso", "PA6", "--allow", "PA4,PA5,PA6,PA7", "--fake", "f4-bus", "--khz", "4000"]),
    ("bus-spi-bang", &["bus", "spi", "--jedec", "--bang", "--cs", "PA4", "--sck", "PA5", "--mosi", "PA7", "--miso", "PA6", "--allow", "PA4,PA5,PA6,PA7", "--fake", "f4-bus", "--khz", "4000"]),
    // MISO is only read: no --allow for it (the F407 board's PB14, held high, was refused 2026-12-03)
    ("bus-spi-miso-not-allowed", &["bus", "spi", "--jedec", "--cs", "PA4", "--sck", "PA5", "--mosi", "PA7", "--miso", "PA6", "--allow", "PA4,PA5,PA7", "--fake", "f4-bus", "--khz", "4000"]),
    ("bus-spi-direct", &["bus", "spi", "--jedec", "--via", "core-direct", "--cs", "PA4", "--sck", "PA5", "--mosi", "PA7", "--miso", "PA6", "--allow", "PA4,PA5,PA6,PA7", "--fake", "f4-bus", "--khz", "4000"]),
    ("bus-spi-bs", &["bus", "spi", "--jedec", "--via", "bs", "--cs", "P0", "--sck", "P1", "--mosi", "P2", "--miso", "P3", "--allow", "P0,P1,P2,P3", "--package", "t8-qfn24.toml", "--fake", "bs-t8", "--bsdl", "t8.bsd", "--khz", "1000"]),
    ("bus-spi-bs-pull-up", &["bus", "spi", "--jedec", "--via", "bs", "--pull", "up", "--cs", "P0", "--sck", "P1", "--mosi", "P2", "--miso", "P3", "--allow", "P0,P1,P2,P3", "--package", "t8-qfn24.toml", "--fake", "bs-t8", "--bsdl", "t8.bsd", "--khz", "1000"]),
    ("bus-uart", &["bus", "uart", "PD5", "--text", "hi", "--baud", "115200", "--allow", "PD5", "--fake", "f4", "--khz", "4000"]),
    ("bus-uart-bang", &["bus", "uart", "PD5", "--text", "hi", "--baud", "115200", "--bang", "--allow", "PD5", "--fake", "f4", "--khz", "4000"]),
    ("bus-uart-no-af", &["bus", "uart", "PE2", "--text", "hi", "--baud", "9600", "--allow", "PE2", "--fake", "f407", "--khz", "4000"]),
    ("bus-uart-usart1", &["bus", "uart", "PA9", "--text", "hi", "--baud", "9600", "--allow", "PA9", "--fake", "f407", "--khz", "4000"]),
    ("bus-uart-too-fast", &["bus", "uart", "PD5", "--text", "hi", "--baud", "2000000", "--allow", "PD5", "--fake", "f4", "--khz", "4000"]),
    ("bus-uart-direct", &["bus", "uart", "PA9", "--text", "hi", "--via", "core-direct", "--baud", "9600", "--allow", "PA9", "--fake", "f4", "--khz", "4000"]),
    ("bus-uart-bs", &["bus", "uart", "P0", "--text", "hi", "--via", "bs", "--fake", "bs-t8", "--khz", "1000"]),
    ("bs-length", &["bs", "length", "--fake", "bs-t8", "--bsdl", "t8.bsd", "--khz", "1000"]),
    ("bs-length-e200", &["bs", "length", "--fake", "e200", "--khz", "1000"]),
    ("bs-ir-e200", &["bs", "ir", "--max", "64", "--fake", "e200", "--khz", "1000"]),
    ("bs-sample", &["bs", "sample", "P0", "IN0", "--fake", "bs-t8", "--bsdl", "t8.bsd", "--khz", "1000"]),
    ("bs-sample-all", &["bs", "sample", "--fake", "bs-t8", "--bsdl", "t8.bsd", "--khz", "1000"]),
    ("bs-ir", &["bs", "ir", "--max", "64", "--fake", "bs-t8", "--bsdl", "t8.bsd", "--khz", "1000"]),
    ("bs-survey", &["bs", "survey", "--list", "t8-pins.json", "--fake", "bs-t8", "--bsdl", "t8.bsd", "--khz", "1000"]),
    ("bs-pulls-off", &["bs", "pulls-off", "--list", "t8-pins.json", "--fake", "bs-t8", "--bsdl", "t8.bsd", "--khz", "1000"]),
    ("bs-pins", &["bs", "pins", "--list", "t8-pins.json", "--fake", "bs-t8", "--bsdl", "t8.bsd", "--khz", "1000"]),
    ("bs-measure", &["bs", "measure", "--list", "t8-pins.json", "--out", "t8-map.json", "--fake", "bs-t8", "--bsdl", "t8.bsd", "--khz", "1000"]),
    ("bs-drive", &["bs", "drive", "P0=1", "P1=0", "--fake", "bs-t8", "--bsdl", "t8.bsd", "--khz", "1000"]),
    ("bs-drive-refused", &["bs", "drive", "P0=1", "--safe", "P1", "--fake", "bs-t8", "--bsdl", "t8.bsd", "--khz", "1000"]),
    ("bs-toggle", &["bs", "toggle", "P0", "--scans", "8", "--fake", "bs-t8", "--bsdl", "t8.bsd", "--khz", "1000"]),
    ("bs-write-bsdl", &["bs", "write-bsdl", "--map", "t8-map.json", "--bsdl", "t8.bsd", "--out", "t8-measured.bsd"]),
    ("bs-diff", &["bs", "diff", "--bsdl", "t8.bsd", "--ref", "t8.bsd"]),
    ("e200-doctor", &["e200", "doctor", "--fake", "e200"]),
    ("e200-id", &["e200", "id", "--fake", "e200", "--khz", "1000"]),
    ("e200-status-auto", &["e200", "status", "--fake", "e200"]),
    ("e200-peek-auto", &["e200", "peek", "0x40000000", "--fake", "e200"]),
    ("e200-halt", &["e200", "halt", "--fake", "e200", "--khz", "1000"]),
    ("e200-go", &["e200", "go", "--fake", "e200", "--khz", "1000"]),
    ("e200-step", &["e200", "step", "2", "--fake", "e200", "--khz", "1000"]),
    ("e200-regs", &["e200", "regs", "--fake", "e200", "--khz", "1000"]),
    ("e200-set-pc", &["e200", "set-pc", "0x40000000", "--fake", "e200", "--khz", "1000"]),
    ("e200-spr", &["e200", "spr", "mcsr", "--fake", "e200z7", "--khz", "1000"]),
    ("e200-pins", &["e200", "pins", "445,440,EMIOS14", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-audit", &["e200", "audit", "--model", "audit-hw", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-periph", &["e200", "periph", "crc", "--model", "audit-hw", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-stcu", &["e200", "stcu", "--unhalt", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-audit-no-model", &["e200", "audit", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-intc", &["e200", "intc", "--model", "intc-hw", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-intc-no-model", &["e200", "intc", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-params", &["e200", "etpu", "params", "1", "--names", "crank_auto.h", "--count", "3", "--every", "0", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-nexus-sub", &["e200", "nexus", "sub", "0x00800002", "--size", "16", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-set", &["e200", "etpu", "set", "1", "tooth_time=0x123456,link_1=0xdeadbeef", "--names", "crank_auto.h", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-params-raw", &["e200", "etpu", "params", "2", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-params-off", &["e200", "etpu", "params", "1", "--fake", "e200z7-etpuoff", "--khz", "1000"]),
    ("e200z7-results", &["e200", "results", "p999.s", "--at", "0x00800000", "--fake", "e200z7", "--khz", "1000"]),
    ("e200-set-spr", &["e200", "set-spr", "sprg0", "0x1234", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-dreg", &["e200", "dreg", "iac5", "0x40001000", "--fake", "e200z7", "--khz", "1000"]),
    ("e200-reset", &["e200", "reset", "--fake", "e200", "--khz", "1000"]),
    ("e200-reset-halt", &["e200", "reset", "--halt", "--fake", "e200", "--khz", "1000"]),
    ("e200-break", &["e200", "break", "0x00003000", "--fake", "e200", "--khz", "1000"]),
    ("e200-watchpoint", &["e200", "watchpoint", "0x40000000", "--write", "--fake", "e200", "--khz", "1000"]),
    ("e200-clear", &["e200", "clear", "all", "--fake", "e200", "--khz", "1000"]),
    ("e200-breaks", &["e200", "breaks", "--fake", "e200", "--khz", "1000"]),
    ("e200-wait-timeout", &["e200", "wait", "--seconds", "0.05", "--fake", "e200", "--khz", "1000"]),
    ("e200-clocks", &["e200", "clocks", "--seconds", "0.05", "--fake", "e200", "--khz", "1000"]),
    ("e200-faults", &["e200", "faults", "--fake", "e200", "--khz", "1000"]),
    ("e200-profile", &["e200", "profile", "--samples", "3", "--fake", "e200", "--khz", "1000"]),
    ("e200-sample", &["e200", "sample", "0xC3F90004", "--count", "2", "--seconds", "0.01", "--fake", "e200", "--khz", "1000"]),
    ("e200-capture", &["e200", "capture", "0x40000000", "--count", "1", "--seconds", "0.05", "--fake", "e200", "--khz", "1000"]),
    ("e200z7-capture-range-quiet", &["e200", "capture", "0xC3F80000", "--end", "0xC3F80114", "--count", "5", "--seconds", "0.05", "--quiet", "--fake", "e200z7", "--khz", "1000"]),
    ("e200-peek", &["e200", "peek", "0xC3F90004", "2", "--fake", "e200", "--khz", "1000"]),
    ("e200z7-nexus-reg-rwa", &["e200", "nexus", "reg", "9", "0x40000100", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-nexus-write-double", &["e200", "nexus", "write", "0x40000100", "0x11111111", "0x22222222", "--double", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-nexus-write-word-unwritten", &["e200", "nexus", "write", "0x40000200", "0x1", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-nexus-read-flash", &["e200", "nexus", "read", "0x0", "32", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-profile", &["e200", "profile", "--samples", "3", "--gap-ms", "0", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-profile-halt", &["e200", "profile", "--samples", "3", "--halt", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-pcfifo", &["e200", "pcfifo", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-cores", &["e200", "cores", "--fake", "e200z7-c1reset", "--khz", "1000"]),
    ("e200z7-safety-armed", &["e200", "safety", "--armed", "--fake", "e200z7-ncf42", "--khz", "1000"]),
    ("e200z7-boot", &["e200", "boot", "--fake", "e200z7", "--khz", "1000"]),
    ("rises-by-day", &["rises", "rises.log", "--by", "day"]),
    ("batch-e200z7", &["batch", "batch.txt", "--fake", "e200z7", "--each", "--khz 1000"]),
    ("e200z7-safety-ncf9", &["e200", "safety", "--fake", "e200z7-ncf9", "--khz", "1000"]),
    ("e200z7-peek-reserved", &["e200", "peek", "0xfffc0000", "8", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-pmc-read", &["e200", "pmc", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-pmc-count", &["e200", "pmc", "--events", "insns,stores,taken,cycles", "--seconds", "0.01", "--word", "0x3000", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-pmc-five-events", &["e200", "pmc", "--events", "insns,stores,taken,cycles,loads", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-pmc-bad-event", &["e200", "pmc", "--events", "insns,fish", "--fake", "e200z7", "--khz", "1000"]),
    ("e200-pmc-not-z7", &["e200", "pmc", "--fake", "e200", "--khz", "1000"]),
    ("e200z7-pmc-latch", &["e200", "pmc", "--events", "stores", "--latch", "100", "--seconds", "0.05", "--every-ms", "0", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-pmc-latch-two-events", &["e200", "pmc", "--events", "stores,loads", "--latch", "100", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-pmc-latch-zero", &["e200", "pmc", "--events", "stores", "--latch", "0", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-reset-entry", &["e200", "reset", "--halt", "--entry", "--fake", "e200z7-vector", "--khz", "1000"]),
    ("e200z7-reset-entry-needs-halt", &["e200", "reset", "--entry", "--fake", "e200z7", "--khz", "1000"]),
    ("e200-reset-entry-not-z7", &["e200", "reset", "--halt", "--entry", "--fake", "e200", "--khz", "1000"]),
    ("e200z7-bus-watch-nothing", &["e200", "nexus", "bus-watch", "0x40010300", "--write", "--seconds", "0.02", "--every-ms", "5", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-bus-watch-both-kinds", &["e200", "nexus", "bus-watch", "0x40010300", "--read", "--write", "--fake", "e200z7", "--khz", "1000"]),
    ("e200-bus-watch-not-mpc5777c", &["e200", "nexus", "bus-watch", "0x40010300", "--fake", "e200", "--khz", "1000"]),
    ("e200z7-etpu-id", &["e200", "etpu", "id", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-status", &["e200", "etpu", "status", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-profile", &["e200", "etpu", "profile", "--engine", "a,c", "--samples", "8", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-profile-off", &["e200", "etpu", "profile", "--engine", "a,c", "--samples", "8", "--fake", "e200z7-etpuoff", "--khz", "1000"]),
    ("e200z7-etpu-halt", &["e200", "etpu", "halt", "--engine", "c", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-step", &["e200", "etpu", "step", "3", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-step-go", &["e200", "etpu", "step", "--engine", "b", "--go", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-cbi", &["e200", "etpu", "cbi", "on", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-go", &["e200", "etpu", "go", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-go-to", &["e200", "etpu", "go", "--to", "0x80c", "--engine", "c", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-safety-inject-alarm", &["e200", "safety", "inject", "17", "--reaction", "alarm", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-safety-inject-none-6", &["e200", "safety", "inject", "6", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-safety-inject-irq", &["e200", "safety", "inject", "17", "--reaction", "irq", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-safety-inject-alarm-42", &["e200", "safety", "inject", "42", "--reaction", "alarm", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-safety-inject-44", &["e200", "safety", "inject", "44", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-go-data", &["e200", "etpu", "go", "--data", "0xffe08104", "--value", "0x123456", "--engine", "c", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-break-data", &["e200", "etpu", "break", "--data", "0x40", "--rw", "any", "--wait", "1", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-break-data-nowait", &["e200", "etpu", "break", "--data", "0x40", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-go-data-mask", &["e200", "etpu", "go", "--data", "0x180", "--mask", "0x3f80", "--engine", "c", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-go-data-read-value", &["e200", "etpu", "go", "--data", "0x40", "--rw", "read", "--value", "1", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-go-to-odd", &["e200", "etpu", "go", "--to", "0x80e", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-break", &["e200", "etpu", "break", "0x80c", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-break-neither", &["e200", "etpu", "break", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-gdbserver-bad-port", &["e200", "gdbserver", "--port", "70000", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-regs-running", &["e200", "etpu", "regs", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-etpu-force-running", &["e200", "etpu", "force", "0xf7c0407f", "--fake", "e200z7", "--khz", "1000"]),
    ("e200-etpu-not-mpc5777c", &["e200", "etpu", "status", "--fake", "e200", "--khz", "1000"]),
    ("e200z7-halt-both-tb", &["e200", "halt", "--both", "--tb", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-status-both", &["e200", "status", "--both", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-go-both-running", &["e200", "go", "--both", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-step-both-running", &["e200", "step", "2", "--both", "--fake", "e200z7", "--khz", "1000"]),
    // G7398: a Core1 halt with lockstep on (the fakes' SIU_LOCKSTEP LSE 1)
    ("e200z7-dis-bad-addr", &["e200", "dis", "0xZZ", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-safety", &["e200", "safety", "--fake", "e200z7", "--khz", "1000"]),
    // every MPC5777C command on its own fake (twentieth list): these had only the generic e200 fake's case
    ("e200z7-doctor", &["e200", "doctor", "--fake", "e200z7"]),
    ("e200z7-id", &["e200", "id", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-regs", &["e200", "regs", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-set-pc", &["e200", "set-pc", "0x40000000", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-watchpoint", &["e200", "watchpoint", "0x40000000", "--write", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-watchpoint-value", &["e200", "watchpoint", "0x40000000", "--write", "--value", "0x2a", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-watchpoint-value-half", &["e200", "watchpoint", "0x40000002", "--write", "--value", "0x1234", "--size", "2", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-watchpoint-size-alone", &["e200", "watchpoint", "0x40000000", "--size", "2", "--fake", "e200z7", "--khz", "1000"]),
    ("e200-watchpoint-value-z3", &["e200", "watchpoint", "0x40000000", "--write", "--value", "1", "--fake", "e200", "--khz", "1000"]),
    ("e200z7-breaks", &["e200", "breaks", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-wait-timeout", &["e200", "wait", "--seconds", "0.05", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-faults", &["e200", "faults", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-sample", &["e200", "sample", "0xC3F90004", "--count", "2", "--seconds", "0.01", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-once-jtag-id", &["e200", "once", "0x02", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-exec-e-ori", &["e200", "exec", "0x1BFFD000", "--wbbr", "0x1234", "--ffra", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-poke", &["e200", "poke", "0x40000000", "0x11223344", "0x55667788", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-poke-odd-fresh", &["e200", "poke", "0x40003000", "1", "2", "3", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-read", &["e200", "read", "0xC3F90004", "8", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-load", &["e200", "load", "e200.bin", "--at", "0x40000000", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-load-odd-fresh", &["e200", "load", "e200-12.bin", "--at", "0x40000000", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-run-ram", &["e200", "run-ram", "e200-12.bin", "--at", "0x40000000", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-run-ram-sw-dacs", &["e200", "run-ram", "e200-12.bin", "--at", "0x40000000", "--sw-dacs", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-stub", &["e200", "stub", "--image", "z7-stub.json", "add:40:2", "add:0x10:0x20", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-edma", &["e200", "edma", "--fake", "e200z7", "--khz", "1000", "--channel", "0,63"]),
    ("e200z7-coverage-none", &["e200", "coverage", "--fake", "e200z7", "--khz", "1000", "--seconds", "0"]),
    ("e200z7-top", &["e200", "top", "--samples", "5", "--gap-ms", "0", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-top-c1reset", &["e200", "top", "--samples", "5", "--gap-ms", "0", "--fake", "e200z7-c1reset", "--khz", "1000"]),
    ("e200z7-halt-cpu1", &["e200", "halt", "--cpu", "1", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-halt-cpu1-ncf42", &["e200", "halt", "--cpu", "1", "--fake", "e200z7-ncf42", "--khz", "1000"]),
    ("e200z7-halt-cpu1-ncf42-force", &["e200", "halt", "--cpu", "1", "--force", "--fake", "e200z7-ncf42", "--khz", "1000"]),
    ("e200z7-halt-both-ncf42", &["e200", "halt", "--both", "--fake", "e200z7-ncf42", "--khz", "1000"]),
    ("e200z7-break-cpu1-ncf42", &["e200", "break", "0x40010800", "--cpu", "1", "--fake", "e200z7-ncf42", "--khz", "1000"]),
    ("e200z7-gdbserver-cpu1-c1reset", &["e200", "gdbserver", "--cpu", "1", "--port", "0", "--wait-s", "0", "--fake", "e200z7-c1reset", "--khz", "1000"]),
    ("e200z7-gdbserver-cpu2", &["e200", "gdbserver", "--cpu", "2", "--port", "0", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-halt-cpu0-ncf42", &["e200", "halt", "--fake", "e200z7-ncf42", "--khz", "1000"]),
    // a hidden halt (clear's while_halted, lockstep-guard.md run 2) is refused the same way; a command that doesn't halt isn't
    ("e200z7-clear-cpu1-ncf42", &["e200", "clear", "--cpu", "1", "--fake", "e200z7-ncf42", "--khz", "1000"]),
    ("e200z7-status-cpu1-ncf42", &["e200", "status", "--cpu", "1", "--fake", "e200z7-ncf42", "--khz", "1000"]),
    ("e200-halt-both-not-mpc5777c", &["e200", "halt", "--both", "--fake", "e200", "--khz", "1000"]),
    ("e200-pcfifo-not-z7", &["e200", "pcfifo", "--fake", "e200", "--khz", "1000"]),
    // --every past --seconds: no readings whatever the machine's load (at 0.005 a loaded run's first sleep overshot
    // the 10 ms window now and then, and the golden's one reading came back as none)
    ("e200z7-count-dac", &["e200", "count", "--dac", "0x40000100", "--write", "--seconds", "0.01", "--every", "1", "--word", "0x3000", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-powercycle-pre", &["e200", "powercycle", "pre", "--fake", "e200z7", "--tap-enable", "GP8", "--khz", "1000"]),
    ("e200z7-powercycle-post", &["e200", "powercycle", "post", "--fake", "e200z7", "--tap-enable", "GP8", "--khz", "1000"]),
    ("e200z7-pins-follow", &["e200", "pins", "follow", "193", "--pads", "192,194,EMIOS19", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-count-insns", &["e200", "count", "--insns", "--seconds", "0.01", "--every", "1", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-count-two-kinds", &["e200", "count", "--insns", "--irqs", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-nexus-watch-no-hit", &["e200", "nexus", "watch", "0x40000100", "--write", "--seconds", "0.01", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-peek-running", &["e200", "peek", "0xC3F90004", "2", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-peek-view-nexus", &["e200", "peek", "0x0", "2", "--view", "nexus", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-peek-view-cached", &["e200", "peek", "0x0", "2", "--view", "cached", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-peek-view-mmu", &["e200", "peek", "0x0", "--view", "mmu", "--fake", "e200z7", "--khz", "1000"]),
    ("e200-peek-view-not-z7", &["e200", "peek", "0x0", "--view", "cached", "--fake", "e200", "--khz", "1000"]),
    ("e200z7-flash", &["flash", "e200.bin", "0x00801000", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-check-pins", &["check", "--pins", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-flash-plan", &["flash", "plan", "e200.bin", "0x00801000", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-flash-verify", &["flash", "verify", "e200.bin", "0x00801000", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-flash-erase", &["flash", "erase", "0x00800000", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-flash-erase-cse-refused", &["flash", "erase", "0x00600000", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-flash-crc-no-routine", &["flash", "crc", "4096", "--at", "0x00800000", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-pins-named-twice", &["e200", "pins", "193,EMIOS14", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-flash-shadow-refused", &["flash", "e200.bin", "0x00801000", "--shadow", "--fake", "e200z7", "--khz", "1000"]),
    ("e200-exec-e-ori", &["e200", "exec", "0x1BFFD000", "--wbbr", "0x1234", "--ffra", "--fake", "e200", "--khz", "1000"]),
    ("e200-once-jtag-id", &["e200", "once", "0x02", "--fake", "e200", "--khz", "1000"]),
    ("e200-once-iac2-halted", &["e200", "once", "0x21", "0x40000100", "--halted", "--fake", "e200", "--khz", "1000"]),
    ("e200-poke", &["e200", "poke", "0x40000000", "0x11223344", "0x55667788", "--fake", "e200", "--khz", "1000"]),
    ("e200-read", &["e200", "read", "0xC3F90004", "8", "--fake", "e200", "--khz", "1000"]),
    ("e200-load", &["e200", "load", "e200.bin", "--at", "0x40000000", "--fake", "e200", "--khz", "1000"]),
    ("e200-run-ram", &["e200", "run-ram", "e200.bin", "--at", "0x40000000", "--fake", "e200", "--khz", "1000"]),
    ("e200-run-ram-sw-dacs", &["e200", "run-ram", "e200.bin", "--at", "0x40000000", "--sw-dacs", "--fake", "e200", "--khz", "1000"]),
    ("e200-stub", &["e200", "stub", "--image", "e200-stub.json", "add:40:2", "add:0x10:0x20", "--fake", "e200", "--khz", "1000"]),
    ("e200-trace", &["e200", "trace", "e200.bin", "--at", "0x40000000", "--steps", "2", "--fill", "0x40000100:16", "--out", "trace.json", "--fake", "e200", "--khz", "1000"]),
    ("e200z7-ecc-inject", &["e200", "ecc-inject", "0x00840100", "--first", "FFFFFFFF_FFFFFFFE", "--second", "FFFFFFFF_FFFFFFFC", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-ecc-inject-large0-refused", &["e200", "ecc-inject", "0x00800100", "--first", "FFFFFFFF_FFFFFFFE", "--second", "FFFFFFFF_FFFFFFFC", "--fake", "e200z7", "--khz", "1000"]),
    ("e200z7-trace", &["e200", "trace", "e200.bin", "--at", "0x40000000", "--steps", "2", "--out", "trace.json", "--fake", "e200z7", "--khz", "1000"]),
    ("flash-e200-write", &["flash", "e200.bin", "0x00040000", "--fake", "e200", "--khz", "1000"]),
    ("flash-e200-write-shadow-refused", &["flash", "e200.bin", "0x00203E00", "--fake", "e200", "--khz", "1000"]),
    ("flash-e200-verify", &["flash", "verify", "e200.bin", "0x00040000", "--fake", "e200", "--khz", "1000"]),
    ("flash-e200-erase", &["flash", "erase", "0x00800000", "--fake", "e200", "--khz", "1000"]),
    ("flash-e200-erase-not-a-sector", &["flash", "erase", "0x00800100", "--fake", "e200", "--khz", "1000"]),
    ("flash-e200-crc", &["flash", "crc", "16", "--at", "0x00000000", "--fake", "e200", "--khz", "1000"]),
    ("flash-e200-plan-unsupported", &["flash", "plan", "e200.bin", "0x00040000", "--fake", "e200", "--khz", "1000"]),
    ("flash-e200-commit-refused", &["flash", "e200.bin", "0x00040000", "--commit", "0123456789abcdef", "--fake", "e200", "--khz", "1000"]),
    ("flash-crc-cortexm", &["flash", "crc", "16", "--at", "0x08000000", "--fake", "f4", "--khz", "4000"]),
    ("flash-f4-e200-flag-refused", &["flash", "app.bin", "0x08008000", "--shadow", "--fake", "f4", "--khz", "4000"]),
];

fn golden_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden").join(format!("{name}.json"))
}

#[test]
fn every_command_has_a_golden_json_result() {
    let bless = std::env::var("DORY_BLESS").is_ok();
    let mut bad = vec![];
    for (name, args) in CASES {
        let mut a: Vec<&str> = args.to_vec();
        a.push("--json");
        let o = dory(&a);
        // serve and mcp: no requests (stdin closed), so serve's one line is its standing facts and mcp says nothing;
        // tests/session.rs talks to both
        if ["serve", "mcp"].contains(&args[0]) {
            let mut lines: Vec<Value> = o.stdout.lines().map(|l| serde_json::from_str(l).unwrap_or(Value::String(l.into()))).collect();
            lines.iter_mut().for_each(normalise);
            let got = serde_json::json!({"exit": o.code, "stdout": lines});
            let path = golden_path(name);
            let text = serde_json::to_string_pretty(&got).unwrap() + "\n";
            if bless {
                std::fs::write(&path, &text).unwrap();
            } else if std::fs::read_to_string(&path).map(|w| w.replace("\r\n", "\n")).ok() != Some(text.clone()) {
                bad.push(format!("{name}: differs from {}\n--- got\n{text}", path.display()));
            }
            continue;
        }
        let mut v: Value = match serde_json::from_str(o.stdout.trim()) {
            Ok(v) => v,
            Err(e) => {
                bad.push(format!("{name}: stdout isn't one JSON object ({e}): {:?} (stderr {:?})", o.stdout, o.stderr));
                continue;
            }
        };
        normalise(&mut v);
        // the shape, on every result
        for k in ["ok", "command", "probe", "part", "level", "tck_khz", "result", "findings", "warnings", "elapsed_ms"] {
            if v.get(k).is_none() {
                bad.push(format!("{name}: no {k} in the result"));
            }
        }
        if v["ok"] == Value::Bool(false) {
            let kind = v["error"]["kind"].as_str().unwrap_or("");
            if !["usage", "no_probe", "probe_busy", "no_target", "wire_error", "target_fault", "timeout", "refused_by_level", "refused_by_policy", "unsupported"].contains(&kind) {
                bad.push(format!("{name}: error kind {kind:?} is not in the list"));
            }
        }
        let got = serde_json::json!({"exit": o.code, "json": v});
        let path = golden_path(name);
        let text = serde_json::to_string_pretty(&got).unwrap() + "\n";
        if bless {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &text).unwrap();
            continue;
        }
        match std::fs::read_to_string(&path) {
            Ok(want) if want.replace("\r\n", "\n") == text => {}
            Ok(want) => bad.push(format!("{name}: differs from {}\n--- want\n{want}\n--- got\n{text}", path.display())),
            Err(_) => bad.push(format!("{name}: no golden file {} (DORY_BLESS=1 makes it)", path.display())),
        }
    }
    assert!(bad.is_empty(), "{} of {} cases:\n{}", bad.len(), CASES.len(), bad.join("\n"));
}

fn table() -> Vec<Value> {
    let o = dory(&["commands", "--json"]);
    let v: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    v["result"]["commands"].as_array().unwrap().clone()
}

#[test]
fn every_command_has_a_case() {
    let names: Vec<String> = table().iter().map(|c| c["command"].as_str().unwrap().to_string()).collect();
    assert!(names.len() > 70, "{} commands", names.len());
    // the command a case runs: the longest name whose words start its arguments, as the parser picks it
    let ran: Vec<&String> = CASES
        .iter()
        .filter_map(|(_, a)| names.iter().filter(|n| n.split(' ').zip(a.iter()).all(|(x, y)| x == *y) && n.split(' ').count() <= a.len()).max_by_key(|n| n.split(' ').count()))
        .collect();
    let missing: Vec<&String> = names.iter().filter(|n| !ran.contains(n)).collect();
    assert!(missing.is_empty(), "no golden case for {missing:?}");
}

#[test]
fn an_unknown_flag_is_a_usage_error_on_every_command() {
    for c in table() {
        let name = c["command"].as_str().unwrap();
        let mut a: Vec<&str> = name.split(' ').collect();
        a.extend(["--no-such-flag", "--json"]);
        let o = dory(&a);
        assert_eq!(o.code, 2, "dory {name} --no-such-flag: exit {} ({})", o.code, o.stdout);
        let v: Value = serde_json::from_str(o.stdout.trim()).unwrap_or_else(|e| panic!("dory {name}: {e}: {:?}", o.stdout));
        assert_eq!(v["ok"], false);
        assert_eq!(v["error"]["kind"], "usage", "dory {name}");
        assert!(v["error"]["message"].as_str().unwrap().contains("--no-such-flag"), "dory {name}: {v}");
    }
    // and without --json: the message and the usage line on stderr, nothing on stdout
    let o = dory(&["flash", "m4.bin", "0x08000000", "--no-rest", "--fake", "f4"]);
    assert_eq!(o.code, 2);
    assert!(o.stdout.is_empty() && o.stderr.contains("--no-rest is not an option") && o.stderr.contains("usage: dory flash FILE ADDR"), "{}", o.stderr);
}

#[test]
fn a_plan_then_its_commit() {
    // dory flash plan, then dory flash --commit with its hash: the same fake flash, so the same plan, and it writes
    let o = dory(&["flash", "plan", "app.bin", "0x08008000", "--fake", "f4", "--khz", "4000", "--json"]);
    let v: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    let hash = v["result"]["plan"]["hash"].as_str().unwrap().to_string();
    assert_eq!(hash.len(), 16);
    let o = dory(&["flash", "app.bin", "0x08008000", "--commit", &hash, "--fake", "f4", "--khz", "4000", "--json"]);
    let v: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["result"]["report"]["hash"], hash.as_str());
    assert_eq!(v["result"]["report"]["sectors_programmed"].as_array().unwrap().len(), 2);
}

#[test]
fn numbers_are_hex_with_0x_and_decimal_without() {
    // an address says its base: 0x hex, 0d decimal, the same word both ways
    let a = dory(&["peek", "0x20000010", "--fake", "f4", "--khz", "4000", "--json"]);
    let b = dory(&["peek", "0d536870928", "--fake", "f4", "--khz", "4000", "--json"]);
    let va: Value = serde_json::from_str(&a.stdout).unwrap();
    let vb: Value = serde_json::from_str(&b.stdout).unwrap();
    assert_eq!(va["result"]["value"], "0x0000002a");
    assert_eq!(va["result"], vb["result"]);
    // an address with no prefix is refused, digits only or not, with both spellings in the message (owner 2026-12-01)
    for (cmd, bench) in [(&["peek", "40000000"][..], "f4"), (&["e200", "peek", "40000000"], "e200"), (&["e200", "peek", "c3f90004"], "e200"), (&["read", "536870928", "16"], "f4")] {
        let mut v = cmd.to_vec();
        v.extend(["--fake", bench, "--json"]);
        let o = dory(&v);
        assert_eq!(o.code, 2, "{cmd:?}: {}", o.stdout);
        let j: Value = serde_json::from_str(o.stdout.trim()).unwrap();
        let m = j["error"]["message"].as_str().unwrap();
        assert!(m.contains(&format!("`0x{}`", cmd[cmd.len() - 1 - (cmd[0] == "read") as usize])) && m.contains("`0d"), "{cmd:?}: {m}");
    }
    for bad in ["20000010a", "ff", "0x", "0d", "0dff", "-4", "1.5"] {
        let o = dory(&["peek", bad, "--fake", "f4", "--json"]);
        assert_eq!(o.code, 2, "peek {bad}");
    }
    // a count stays decimal without 0x (and hex with it)
    for n in ["16", "0x10"] {
        let o = dory(&["read", "0x20000000", n, "--fake", "f4", "--json"]);
        assert_eq!(o.code, 0, "read .. {n}: {}", o.stdout);
    }
    let o = dory(&["read", "0x20000000", "0d16", "--fake", "f4", "--json"]);
    assert_eq!(o.code, 2, "0d is for addresses: {}", o.stdout);
}

#[test]
fn missing_and_extra_arguments_are_usage_errors() {
    for a in [&["peek", "--fake", "f4"][..], &["peek", "0x0", "0x4", "--fake", "f4"], &["e200", "load", "e200.bin", "--fake", "e200"], &["e200"], &["nosuch"], &["bs", "drive", "--fake", "bs-t8"], &["scan", "--fake", "f4", "--fake", "f4"], &["scan", "--fake", "f5"]] {
        let mut v = a.to_vec();
        v.push("--json");
        let o = dory(&v);
        assert_eq!(o.code, 2, "{a:?}: {}", o.stdout);
        let j: Value = serde_json::from_str(o.stdout.trim()).unwrap();
        assert_eq!(j["error"]["kind"], "usage", "{a:?}");
    }
}

#[test]
fn the_readme_command_table_is_the_one_the_table_makes() {
    let readme = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("README.md")).unwrap().replace("\r\n", "\n");
    let (begin, end) = ("<!-- dory commands --markdown: begin -->\n", "<!-- dory commands --markdown: end -->");
    let a = readme.find(begin).expect("the README's begin marker") + begin.len();
    let b = readme.find(end).expect("the README's end marker");
    let made = dory(&["commands", "--markdown"]).stdout.replace("\r\n", "\n");
    assert!(readme[a..b] == made, "README.md's command table has drifted from the command table: paste `dory commands --markdown` between the markers\n--- README\n{}\n--- the table\n{made}", &readme[a..b]);
}

/// `--parts DIR` adds to the built-in set or replaces a file of it, and a picked part from there says `external`; a
/// bad file in it stops the command before anything else (docs/147 Q1). `--part` names the part when given.
#[test]
fn parts_dir_and_part() {
    let dir = fixtures().join("myparts");
    std::fs::create_dir_all(&dir).unwrap();
    let mpc = include_str!("../../parts/mpc5606b.toml").replace("title = \"MPC5606BK (e200z0h)\"", "title = \"MPC5606BK, the user's copy\"");
    std::fs::write(dir.join("mpc5606b.toml"), &mpc).unwrap();
    let o = dory(&["parts", "list", "--parts", "myparts", "--json"]);
    assert_eq!(o.code, 0, "{}", o.stdout);
    let j: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    let mpc_row = j["result"]["parts"].as_array().unwrap().iter().find(|p| p["name"] == "mpc5606b").unwrap().clone();
    assert_eq!(mpc_row["part_source"], "external");
    assert_eq!(mpc_row["title"], "MPC5606BK, the user's copy");
    let o = dory(&["scan", "--fake", "e200", "--parts", "myparts", "--json"]);
    let j: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    assert_eq!(j["part"]["part_source"], "external", "{}", o.stdout);
    // a file that claims the F429's IDCODE as well: the set's check refuses it before the command runs
    std::fs::write(dir.join("twin.toml"), include_str!("../../parts/stm32f42x.toml").replace("name = \"stm32f42x\"", "name = \"twin\"")).unwrap();
    let o = dory(&["scan", "--fake", "f4", "--parts", "myparts", "--json"]);
    assert_eq!(o.code, 2, "{}", o.stdout);
    let j: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    assert!(j["error"]["message"].as_str().unwrap().contains("both claim IDCODE 0x06419041"), "{}", o.stdout);
    std::fs::remove_file(dir.join("twin.toml")).unwrap();
    // --part over what the chain says
    let o = dory(&["scan", "--fake", "f4", "--part", "mpc5606b", "--json"]);
    let j: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    assert_eq!(j["part"]["name"], "mpc5606b");
    assert!(j["part"]["by"].as_str().unwrap().starts_with("--part mpc5606b; the chain read IDCODEs 0x4ba00477 0x06419041"), "{}", j["part"]);
}

fn unhex_t(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

/// `e200 gdbserver --allow-ncf42` on the fake z7, driven over TCP as gdb would: both cores as threads, both halted,
/// registers, memory, a breakpoint, flash through vFlash, a step, detach
#[test]
fn e200_gdbserver_on_the_fake_z7() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::Stdio;
    let mut child = Command::new(DORY)
        .args(["e200", "gdbserver", "--allow-ncf42", "--port", "0", "--fake", "e200z7", "--khz", "1000", "--json"])
        .current_dir(fixtures())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut err = BufReader::new(child.stderr.take().unwrap());
    let mut line = String::new();
    let port: u16 = loop {
        line.clear();
        assert!(err.read_line(&mut line).unwrap() > 0, "dory ended before it listened");
        if let Some(p) = line.split("127.0.0.1:").nth(1) {
            break p.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap();
        }
    };
    assert!(line.contains("2 cores"), "{line}");
    let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut ask = |body: &str| -> String {
        let sum = body.bytes().fold(0u8, |a, b| a.wrapping_add(b));
        write!(c, "${body}#{sum:02x}").unwrap();
        let mut b = [0u8; 1];
        c.read_exact(&mut b).unwrap();
        assert_eq!(b[0], b'+', "{body}: not acked");
        let mut r = Vec::new();
        loop {
            c.read_exact(&mut b).unwrap();
            if b[0] == b'$' {
                break;
            }
        }
        loop {
            c.read_exact(&mut b).unwrap();
            if b[0] == b'#' {
                break;
            }
            r.push(b[0]);
        }
        let mut cs = [0u8; 2];
        c.read_exact(&mut cs).unwrap();
        c.write_all(b"+").unwrap();
        String::from_utf8(r).unwrap()
    };
    assert!(ask("qSupported:multiprocess+").contains("qXfer:features:read+"));
    assert!(ask("qXfer:features:read:target.xml:0,fff").contains("org.gnu.gdb.power.core"));
    assert_eq!(ask("qfThreadInfo"), "m1,2");
    assert_eq!(ask("?"), "T05thread:1;");
    let g0 = ask("g");
    assert_eq!(g0.len(), 38 * 8, "{g0}");
    assert_eq!(ask("Hg2"), "OK");
    let g1 = ask("g");
    assert_eq!(g1.len(), 38 * 8);
    assert_ne!(&g0[32 * 8..33 * 8], &g1[32 * 8..33 * 8], "both cores at the same pc: thread 2 isn't Core1");
    assert_eq!(ask("P5=12345678"), "OK");
    assert_eq!(ask("p5"), "12345678");
    // whole words first (SRAM ECC: a part word is read, merged and written, and unwritten SRAM can't be read)
    assert_eq!(ask("M40000100,8:0102030405060708"), "OK");
    assert_eq!(ask("M40000105,2:a6a7"), "OK");
    assert_eq!(ask("m40000101,6"), "02030405a6a7");
    assert_eq!(ask("Z0,40000200,4"), "OK");
    // the code flash: in gdb's memory map, and `load`'s vFlash packets program it (flash_c55, the fake's C55)
    assert!(ask("qSupported:multiprocess+").contains("qXfer:memory-map:read+"));
    let mut map = String::new();
    loop {
        let r = ask(&format!("qXfer:memory-map:read::{:x},fff", map.len()));
        map += &r[1..];
        if r.starts_with('l') {
            break;
        }
    }
    assert!(map.contains("<memory type=\"flash\" start=\"0x800000\" length=\"0x40000\"><property name=\"blocksize\">0x40000</property>"), "{map}");
    assert!(map.contains("<memory type=\"ram\" start=\"0x1000000\" length=\"0xff000000\"/>"), "{map}");
    assert!(map.ends_with("</memory-map>
"), "{map}");
    assert_eq!(ask("vFlashErase:800000,40000"), "OK");
    assert_eq!(ask("vFlashWrite:801000:"), "OK");
    assert_eq!(ask("vFlashDone"), "OK");
    assert_eq!(ask("m801000,8"), "0102030405060708");
    assert_eq!(ask("m800ff8,8"), "ffffffffffffffff");
    assert!(String::from_utf8(unhex_t(&ask("qRcmd,666c617368"))).unwrap().contains("Program"));
    // outside the part file's flash areas: refused
    assert!(ask("vFlashErase:40000000,4000").starts_with('E'));
    assert!(ask("qRcmd,737461747573").len() > 10);
    // the newer monitor commands answer on the fake (text back), and a wrong one names them all
    let mon = |ask: &mut dyn FnMut(&str) -> String, c: &str| -> String {
        let r = ask(&format!("qRcmd,{}", c.bytes().map(|b| format!("{b:02x}")).collect::<String>()));
        assert!(!r.starts_with('E'), "monitor {c}: {r}");
        String::from_utf8(unhex_t(&r)).unwrap()
    };
    assert!(mon(&mut ask, "safety").contains("FCCU"), "monitor safety");
    assert!(mon(&mut ask, "edma").contains("eDMA_A"), "monitor edma");
    assert!(mon(&mut ask, "edma b").contains("eDMA_B"), "monitor edma b");
    assert!(mon(&mut ask, "etpu status").contains("DID"), "monitor etpu status");
    assert!(ask("qRcmd,6e6f7065").starts_with('E') || String::from_utf8(unhex_t(&ask("qRcmd,6e6f7065"))).unwrap().contains("etpu status"));
    // Core1 runs two `e_b .` words from 0x4001_0800 (fake_e200.rs): the pc set to the second, a step stays there
    assert_eq!(&g1[32 * 8..33 * 8], "40010800");
    assert_eq!(ask("P40=40010804"), "OK");
    assert_eq!(ask("p40"), "40010804");
    assert_eq!(ask("s"), "T05thread:2;");
    assert_eq!(ask("p40"), "40010804");
    assert!(mon(&mut ask, "reset halt").contains("reset into debug"), "monitor reset halt");
    assert_eq!(ask("D"), "OK");
    let mut out = String::new();
    child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    assert!(child.wait().unwrap().success(), "{out}");
    assert!(out.contains("\"cores\":2"), "{out}");
}

/// `e200 etpu profile` on the fake: eTPU_A's CSSR goes round ch1, ch1, ch2, idle; CnCR says ch1 runs function 1 and
/// ch2 function 0, named from a `*_auto.h`-style file; B and C idle
#[test]
fn e200_etpu_profile_on_the_fake() {
    let dir = std::env::temp_dir().join(format!("dory-etpu-names-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("etpu_set_auto.h");
    std::fs::write(&f, "#define FS_ETPU_CAM_FUNCTION_NUMBER  0 
#define FS_ETPU_CRANK_FUNCTION_NUMBER  1 
").unwrap();
    let o = dory(&["e200", "etpu", "profile", "--samples", "400", "--names", f.to_str().unwrap(), "--fake", "e200z7", "--khz", "1000", "--json"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    let v: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    let a = &v["result"]["engines"][0];
    assert_eq!(a["engine"], "eTPU_A");
    assert_eq!(a["reads"], 400);
    assert_eq!(a["busy"], 300);
    assert_eq!(a["channels"][0]["function"], "CRANK");
    assert_eq!(a["channels"][0]["count"], 200);
    assert_eq!(a["channels"][1]["function"], "CAM");
    assert_eq!(a["pending"]["ch2"], 400);
    assert_eq!(v["result"]["engines"][1]["busy"], 0);
    assert_eq!(v["result"]["engines"][2]["engine"], "eTPU_C");
    let t = dory(&["e200", "etpu", "profile", "--engine", "a", "--samples", "8", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("ch1   CFS 1  function 1"), "{}", t.stdout);
    assert!(!t.stdout.contains("eTPU_B"), "{}", t.stdout);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `e200 top` looped on the probe gives what the host loop gives: Core0's targets, Core1 held in reset (read
/// through the JTAGC hand-over inside the pass), and eTPU_A's CSSR going round ch1, ch1, ch2, idle
#[test]
fn e200z7_top_on_the_probe_matches_the_host_loop() {
    let run = |extra: &[&str]| {
        let mut a = vec!["e200", "top", "--samples", "8", "--gap-ms", "0", "--fake", "e200z7-c1reset", "--khz", "1000", "--json"];
        a.extend_from_slice(extra);
        let t = dory(&a);
        assert_eq!(t.code, 0, "{}{}", t.stdout, t.stderr);
        serde_json::from_str::<serde_json::Value>(&t.stdout).unwrap()
    };
    let (p, h) = (run(&[]), run(&["--host-loop"]));
    assert_eq!(p["result"]["loop"], "probe");
    assert_eq!(h["result"]["loop"], "host");
    for k in ["samples", "cores", "etpu_a"] {
        assert_eq!(p["result"][k], h["result"][k], "{k}");
    }
    assert_eq!(p["result"]["cores"][1]["reset_reads"], 8);
    assert_eq!(p["result"]["etpu_a"]["serviced"]["ch1"], 4);
}

/// Q13: the debug-freeze notice comes when the command raises JCOMP (--tap-enable) and leaves it up; not with
/// --tap-release, nor without --tap-enable
#[test]
fn e200z7_freeze_notice_when_jcomp_goes_up() {
    let run = |extra: &[&str]| {
        let mut a = vec!["e200", "status", "--fake", "e200z7", "--khz", "1000"];
        a.extend_from_slice(extra);
        let t = dory(&a);
        assert_eq!(t.code, 0, "{}{}", t.stdout, t.stderr);
        t.stdout + &t.stderr
    };
    let says = |o: &str| o.contains("JCOMP is up from here on");
    let o = run(&["--tap-enable", "GP8"]);
    assert!(says(&o) && o.matches("JCOMP is up").count() == 1, "{o}");
    assert!(!says(&run(&["--tap-enable", "GP8", "--tap-release"])));
    assert!(!says(&run(&[])));
}

/// `e200 clocks` on the MPC5777C fake: its measured clock follows the host's own timing, so not a golden; the
/// register reading is fixed (PLL0, 50 MHz from a 40 MHz crystal) and the measurement agrees with it roughly
#[test]
fn e200z7_clocks_on_the_fake() {
    let t = dory(&["e200", "clocks", "--seconds", "0.05", "--fake", "e200z7", "--khz", "1000"]);
    assert_eq!(t.code, 0, "{}{}", t.stdout, t.stderr);
    assert!(t.stdout.contains("the core runs on PLL0") && t.stdout.contains("from the registers, the crystal taken as 40.00 MHz: 50.00 MHz"), "{}", t.stdout);
    // the span is the host's own, so a busy machine (the suite in parallel) stretches it (0.17 s in ci-local, G9216):
    // the bound is relative, at least the 0.05 asked for, and what it measured agrees with the registers within 10%
    let l = t.stdout.lines().find(|l| l.starts_with("measured (STM over ")).unwrap_or_else(|| panic!("{}", t.stdout));
    let span: f64 = l["measured (STM over ".len()..].split(' ').next().unwrap().parse().unwrap();
    let hz: f64 = l.rsplit(": ").next().unwrap().trim_end_matches(" MHz").parse().unwrap();
    assert!((0.04..5.0).contains(&span) && (hz - 50.0).abs() < 5.0, "{l}");
}

/// `e200 safety --ncf-table` and `--clear-ncf` on the fake: NCF 42 and 43 set as after a DEVB reset; the ledger's
/// line printed under 42, a name it disagrees on said, an entry for an NCF that isn't set left out; then 42 cleared
#[test]
fn e200_safety_ncf_table_and_clear() {
    let dir = std::env::temp_dir().join(format!("dory-ncf-table-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("fccu_ncf.toml");
    std::fs::write(
        &f,
        "[[ncf]]
n = 42
name = \"LOCKSTEP_MODE\"
latches = \"set after every reset while Core1 is in reset\"
clears = \"unsafe\"
run = \"P41-P43\"

         [[ncf]]
n = 43
name = \"ERROR_IN_PIN\"
clears = \"unsafe\"
note = \"always set on this board\"

         [[ncf]]
n = 10
name = \"RCCU_0\"
latches = \"needs Core1 started\"
run = \"P274\"
",
    )
    .unwrap();
    let t = dory(&["e200", "safety", "--ncf-table", f.to_str().unwrap(), "--fake", "e200z7", "--khz", "1000"]);
    assert_eq!(t.code, 0, "{}{}", t.stdout, t.stderr);
    assert!(t.stdout.contains("seen: set after every reset while Core1 is in reset; clears: unsafe (P41-P43)"), "{}", t.stdout);
    assert!(t.stdout.contains("the ledger calls it ERROR_IN_PIN"), "{}", t.stdout);
    assert!(t.stdout.contains("note: always set on this board"), "{}", t.stdout);
    // an NCF that isn't set gets no ledger lines (RCCU_0 itself is named on the lockstep line since G9407)
    assert!(!t.stdout.contains("needs Core1 started"), "{}", t.stdout);
    // G9407: the lockstep line names the checker's mismatch NCFs, and SIU_RSR its configuration fields
    assert!(t.stdout.contains("checker mismatch NCF 10 RCCU_0 clear, 11 RCCU_1 clear"), "{}", t.stdout);
    assert!(t.stdout.contains("; XOSC 0 WKPCFG 0 XOSCHIGH 0 ABR 0 BOOTCFG 0"), "{}", t.stdout);
    let c = dory(&["e200", "safety", "--clear-ncf", "42,43", "--fake", "e200z7", "--khz", "1000"]);
    assert!(c.stdout.contains("NCF 42: cleared") && c.stdout.contains("NCF 43: cleared"), "{}", c.stdout);
    assert!(c.stdout.contains("no NCF set"), "{}", c.stdout);
    let bad = dory(&["e200", "safety", "--clear-ncf", "64", "--fake", "e200z7", "--khz", "1000"]);
    assert_ne!(bad.code, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `e200 safety --watch` on the fake: the report once, polls at the interval, nothing changes on a fake that holds
/// still, and the JSON says how many polls and none failed
#[test]
fn e200_safety_watch_on_the_fake() {
    let o = dory(&["e200", "safety", "--watch", "--seconds", "0.5", "--interval-ms", "100", "--fake", "e200z7", "--khz", "1000", "--json"]);
    assert_eq!(o.code, 0, "{}", o.stdout);
    let j: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    let r = &j["result"];
    assert!(r["polls"].as_u64().unwrap() >= 3, "{r}");
    assert_eq!(r["failed_polls"], 0, "{r}");
    assert_eq!(r["changes"].as_array().unwrap().len(), 0, "{r}");
    assert!(r["last"]["fccu"]["state"].is_string(), "{r}");
    // G9402: polls start every --interval-ms, and the end says what it got (a fake's read is quick, so ~100)
    let every = r["poll_every_ms"].as_f64().unwrap();
    assert!((95.0..200.0).contains(&every), "{r}");
    assert!(r["read_ms"].as_f64().unwrap() < every, "{r}");
    let t = dory(&["e200", "safety", "--watch", "--seconds", "0.3", "--interval-ms", "100", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("watching every 100 ms for 0.3 s; only changes from here"), "{}", t.stdout);
    assert!(t.stdout.contains("ms (asked 100), a read "), "{}", t.stdout);
}

#[test]
fn e200_periph_on_the_fake() {
    // G9210: a block by its SVD name, every register read and decoded; one register; a name that isn't there
    let t = dory(&["e200", "periph", "crc", "--model", "audit-hw", "--all-fields", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.code == 0 && t.stdout.contains("CRC.CFG1                     0xc3f800b4  0x0000ffff (reset 0x00000000)"), "{}{}", t.stdout, t.stderr);
    assert!(t.stdout.contains("CRC.ST                       0xc3f800ba  0x0006 (reset 0x0003)") && t.stdout.contains("POLYG                [3:2]    0x3") && t.stdout.contains("K                    [3:0]    0x6"), "{}", t.stdout);
    assert!(t.stdout.find("CRC.CFG1").unwrap() < t.stdout.find("CRC.ST ").unwrap() && t.stdout.contains("the core running"), "{}", t.stdout);
    let t = dory(&["e200", "periph", "CRC.ST", "--model", "audit-hw", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.code == 0 && !t.stdout.contains("CRC.CFG1") && t.stdout.contains("    K "), "{}{}", t.stdout, t.stderr);
    let bad = dory(&["e200", "periph", "nope", "--model", "audit-hw", "--fake", "e200z7", "--khz", "1000"]);
    assert!(bad.code == 2 && bad.stderr.contains("no block or register nope"), "{}{}", bad.stdout, bad.stderr);
    // --survey (G9214): every block a line, the ones not at reset named; NAMES and --skip are its usage checks
    let t = dory(&["e200", "periph", "--survey", "--model", "audit-hw", "--fake", "e200z7", "--khz", "1000"]);
    // the coordinator's limits: MDIS 1 skips the block after its MCR, PC checks at the start and the end
    assert!(t.code == 0 && t.stdout.contains("CRC            2 read,   0 at reset,   2 not: CFG1 ST") && t.stdout.contains("MODX         MODX.MCR MDIS 1: the module is disabled, the rest not read"), "{}{}", t.stdout, t.stderr);
    assert!(t.stdout.starts_with("PC check at the start: 50 reads") && t.stdout.contains("PC check at the end, after SIU: 20 reads") && t.stdout.contains("6 blocks, 2 halted; 5 registers read, 5 not at reset, 0 blocks stopped at a bus error"), "{}", t.stdout);
    // an `A && B` gate (M's IGF form, §39.1.4): MODZ's two bits both 1, halted; MODV's second bit 0, read
    assert!(t.stdout.contains("MODZ         halted by SIU.HLT1.MODY && SIU.HLT1.MODW (each 1): not read") && t.stdout.contains("MODV           1 read"), "{}", t.stdout);
    // G9218: MODY has no gate in the model, but SIU.HLT1.MODY is 1, so it's taken as halted by the field's name
    assert!(t.stdout.contains("MODY         halted by SIU.HLT1.MODY (1): not read (the gate from the field's name; the model has none)"), "{}", t.stdout);
    let t = dory(&["e200", "periph", "mody", "--model", "audit-hw", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.code == 0 && t.stdout.contains("MODY: not read, halted by SIU.HLT1.MODY (1)") && !t.stdout.contains("MODY.CR "), "{}{}", t.stdout, t.stderr);
    // --hold (G9401): one SIU_HLTn field set for the read; MODU completes MODV's two-field gate, so MODV is halted while
    // it's held and the block isn't read; then the field is cleared and HLT read back as found
    let t = dory(&["e200", "periph", "modv,modx", "--hold", "SIU.HLT1.MODU", "--model", "audit-hw", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.code == 0 && t.stdout.contains("SIU.HLT1.MODU set (0x8000e333 -> 0x8000e337), acked after 1 reads") && t.stdout.contains("MODV: not read, halted by SIU.HLT1.MODY && SIU.HLT1.MODU (each 1)"), "{}{}", t.stdout, t.stderr);
    assert!(t.stdout.contains("SIU.HLT1.MODU cleared: ack gone after 1 reads, HLT 0x8000e333 and HLTACK 0x8000e333 after (as found)") && t.stdout.contains("MODX.MCR "), "{}", t.stdout);
    let t = dory(&["e200", "periph", "modv", "--hold", "SIU.HLT1.MODY", "--model", "audit-hw", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.code == 0 && t.stdout.contains("SIU.HLT1.MODY was already 1 (0x8000e333): nothing written"), "{}{}", t.stdout, t.stderr);
    for (h, why) in [("SIU.HLT1.CORE1", "never a core's bit"), ("SIU.HLT1.NOPE", "no one-bit field NOPE"), ("SIU.MIDR.X", "one field of SIU.HLT1 or SIU.HLT2")] {
        let bad = dory(&["e200", "periph", "modv", "--hold", h, "--model", "audit-hw", "--fake", "e200z7", "--khz", "1000"]);
        assert!(bad.code == 2 && bad.stderr.contains(why), "{h}: {}{}", bad.stdout, bad.stderr);
    }
    // and the audit counts the safety net's uses (the coordinator: visible when M's gates make it unneeded)
    let t = dory(&["e200", "audit", "--model", "audit-hw", "--fake", "e200z7", "--khz", "1000", "--json"]);
    let j: Value = serde_json::from_str(t.stdout.trim()).unwrap();
    assert!(j["result"]["name_gates_used"] == serde_json::json!(["MODY"]), "{j}");
    let t = dory(&["e200", "periph", "--survey", "--max-blocks", "1", "--model", "audit-hw", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.code == 0 && t.stdout.contains("1 blocks, 0 halted") && t.stdout.contains("next chunk: --from MODV") && !t.stdout.contains("MDIS"), "{}{}", t.stdout, t.stderr);
    let t = dory(&["e200", "periph", "--survey", "--from", "modx", "--model", "audit-hw", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.code == 0 && t.stdout.contains("MDIS 1") && !t.stdout.contains("CRC ") && !t.stdout.contains("next chunk"), "{}{}", t.stdout, t.stderr);
    let t = dory(&["e200", "periph", "--survey", "--skip", "crc,modx,mody,modz,modv,siu", "--model", "audit-hw", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.code == 0 && t.stdout.contains("0 blocks, 0 halted; 0 registers read"), "{}{}", t.stdout, t.stderr);
    let bad = dory(&["e200", "periph", "crc", "--survey", "--model", "audit-hw", "--fake", "e200z7", "--khz", "1000"]);
    assert!(bad.code == 2 && bad.stderr.contains("--survey reads every block, so no NAMES"), "{}{}", bad.stdout, bad.stderr);
    let bad = dory(&["e200", "periph", "--survey", "--skip", "nope", "--model", "audit-hw", "--fake", "e200z7", "--khz", "1000"]);
    assert!(bad.code == 2 && bad.stderr.contains("--skip NOPE: no such block"), "{}{}", bad.stdout, bad.stderr);
    let bad = dory(&["e200", "periph", "crc", "--skip", "crc", "--model", "audit-hw", "--fake", "e200z7", "--khz", "1000"]);
    assert!(bad.code == 2 && bad.stderr.contains("--skip goes with --survey"), "{}{}", bad.stdout, bad.stderr);
}

#[test]
fn e200_safety_unhalt_stcu_on_the_fake() {
    // G9211: the STCU2 lifted out of SIU_HLT2 for one read, ERR_STAT's flags named, HLT2 put back as found
    let t = dory(&["e200", "safety", "--unhalt-stcu", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.code == 0 && t.stdout.contains("SIU_HLT2 0x8000e333: the STCU bit lifted for the read") && t.stdout.contains("HLT2 0x8000e333)"), "{}{}", t.stdout, t.stderr);
    assert!(t.stdout.contains("ERR_STAT 0x00000108 (WDTO (off-line watchdog time-out: LBIST/MBIST not done in time), RFSF (a recoverable fault))"), "{}", t.stdout);
    let t = dory(&["e200", "safety", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("STCU2    not read: SIU_HLT2 0x8000e333"), "{}", t.stdout);
    let bad = dory(&["e200", "safety", "--unhalt-stcu", "--clear-ncf", "9", "--fake", "e200z7", "--khz", "1000"]);
    assert!(bad.code == 2 && bad.stderr.contains("one or the other"), "{}{}", bad.stdout, bad.stderr);
}

#[test]
fn e200_stcu_on_the_fake() {
    // G9215: STCU2's words with SIU_HLT2's bit lifted for the read and put back; without --unhalt nothing is read
    let t = dory(&["e200", "stcu", "--unhalt", "--fake", "e200z7", "--khz", "1000", "--tap-enable", "GP8"]);
    assert!(t.code == 0 && t.stdout.contains("JCOMP: raised by this command") && t.stdout.contains("then put back (acked after 1 reads, HLT2 0x8000e333)"), "{}{}", t.stdout, t.stderr);
    assert!(t.stdout.contains("off-line self-test: WDTO (off-line watchdog time-out") && t.stdout.contains("on-line self-test: nothing recorded"), "{}", t.stdout);
    let t = dory(&["e200", "stcu", "--fake", "e200z7", "--khz", "1000", "--json"]);
    let j: Value = serde_json::from_str(t.stdout.trim()).unwrap();
    assert!(j["result"]["read"] == false && j["result"]["hlt2"] == "0x8000e333" && j["result"]["jcomp"] == "unknown", "{j}");
}

#[test]
fn e200_reset_catch_on_the_fake() {
    // reset --catch (G9209): the part's own reset (an SSRS) caught at the vector with nothing pulsed, SIU_RSR named
    let t = dory(&["e200", "reset", "--catch", "--seconds", "5", "--fake", "e200z7-intreset", "--khz", "1000"]);
    assert!(t.code == 0 && t.stdout.contains("caught a reset at the vector (nothing pulsed); SIU_RSR 0x00028080 (SSRS (software system))"), "{}{}", t.stdout, t.stderr);
    let t = dory(&["e200", "reset", "--catch", "--seconds", "0.3", "--fake", "e200z7", "--khz", "1000", "--json"]);
    assert!(t.code == 3 && t.stdout.contains("\"kind\":\"timeout\"") && t.stdout.contains("no reset seen within 300ms"), "{}{}", t.stdout, t.stderr);
    // --write: SIU_SRCR SSR from inside the probe's script, then the catch (the board run's form)
    let t = dory(&["e200", "reset", "--catch", "--write", "0xC3F90010=0x80000000", "--seconds", "5", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.code == 0 && t.stdout.contains("writing 0x80000000 to 0xc3f90010") && t.stdout.contains("SIU_RSR 0x00028080 (SSRS (software system))"), "{}{}", t.stdout, t.stderr);
    // a list (G9213): SWT_A's unlock, TO and CR with FRZ clear, P260's sequence; the time-out is an FCCU reset
    let t = dory(&["e200", "reset", "--catch", "--write", "0xFFF38010=0xC520,0xFFF38010=0xD928,0xFFF38008=0x4000,0xFFF38000=0xFF000109", "--seconds", "5", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.code == 0 && t.stdout.contains("0xff000109 to 0xfff38000 from the probe's script") && t.stdout.contains("SIU_RSR 0x00088080 (FCCURS (FCCU))"), "{}{}", t.stdout, t.stderr);
    let bad = dory(&["e200", "reset", "--catch", "--write", "0xFFF38010", "--fake", "e200z7", "--khz", "1000"]);
    assert!(bad.code == 2 && bad.stderr.contains("ADDR=VALUE[,ADDR=VALUE..]"), "{}{}", bad.stdout, bad.stderr);
    let bad = dory(&["e200", "reset", "--catch", "--halt", "--fake", "e200z7", "--khz", "1000"]);
    assert!(bad.code == 2 && bad.stderr.contains("no --halt or --entry"), "{}{}", bad.stdout, bad.stderr);
    let bad = dory(&["e200", "reset", "--seconds", "1", "--fake", "e200z7", "--khz", "1000"]);
    assert!(bad.code == 2 && bad.stderr.contains("--seconds and --write go with --catch"), "{}{}", bad.stdout, bad.stderr);
}

/// `etpu params --watch` and `--globals` (G8871): the watch reads TOOTH_COUNT's word once a sample (the fake counts a
/// read of it), a line per change, the values in JSON; the global comes from SDM + offset; a name that isn't one is
/// refused before anything is read
#[test]
fn e200_etpu_params_watch_and_globals_on_the_fake() {
    let o = dory(&["e200", "etpu", "params", "1", "--names", "crank_auto.h", "--watch", "tooth_count,tooth_time", "--count", "4", "--every", "0", "--fake", "e200z7", "--khz", "1000", "--json"]);
    assert_eq!(o.code, 0, "{}", o.stdout);
    let j: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    let r = &j["result"];
    assert_eq!(r["sample_count"], 4, "{r}");
    let v: Vec<Value> = r["samples"].as_array().unwrap().iter().map(|s| s["values"].clone()).collect();
    // the table's read is 1, then each sample's one read of the word: 2, 3, 4, 5
    assert_eq!(v, vec![serde_json::json!([2, 0xABCDEF]), serde_json::json!([3, 0xABCDEF]), serde_json::json!([4, 0xABCDEF]), serde_json::json!([5, 0xABCDEF])], "{r}");
    // G9463 + WS46 (G9406): every watch says it can move the eTPU's timing, paced or not (10 ms moved it as often as 0)
    assert!(j["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap_or("").contains("G9406")), "{j}");
    let slow = dory(&["e200", "etpu", "params", "1", "--names", "crank_auto.h", "--watch", "tooth_count", "--count", "2", "--every", "100", "--fake", "e200z7", "--khz", "1000", "--json"]);
    let js: Value = serde_json::from_str(slow.stdout.trim()).unwrap();
    assert!(js["warnings"].to_string().contains("G9406"), "{js}");
    // WS47 (G9410): a one-shot read moved it too, so it warns without --watch as well
    let none = dory(&["e200", "etpu", "params", "1", "--names", "crank_auto.h", "--fake", "e200z7", "--khz", "1000", "--json"]);
    let jn: Value = serde_json::from_str(none.stdout.trim()).unwrap();
    assert!(jn["warnings"].to_string().contains("G9410"), "{jn}");
    // nexus sub (G9167): a byte written raw lands in its lane on the fake's guess, and the word around it says so
    let t = dory(&["e200", "nexus", "sub", "0xC3F909D9", "--write", "0x5A", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("0x00000000 --> 0x005a0000") && t.stdout.contains("are 0x5a"), "{}{}", t.stdout, t.stderr);
    let bad = dory(&["e200", "nexus", "sub", "0x00800001", "--size", "16", "--fake", "e200z7", "--khz", "1000"]);
    assert!(bad.stderr.contains("not aligned"), "{}", bad.stderr);
    // etpu set (G9165): 24 bits through PSE, 32 as a word, read back; bytes and unknown names refused before any write
    let t = dory(&["e200", "etpu", "set", "1", "tooth_time=0x123456,link_1=0xdeadbeef", "--names", "crank_auto.h", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("--> 0x123456, reads 0x123456") && t.stdout.contains("--> 0xdeadbeef, reads 0xdeadbeef"), "{}", t.stdout);
    // a plain reset leaves the z7's OnCE silent in the same attach (DB36 D2, G9171); --halt selects it again
    let t = dory(&["e200", "reset", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("reset, running (OSR 0x000 [])"), "{}{}", t.stdout, t.stderr);
    let t = dory(&["e200", "status", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.code == 0 && !t.stdout.contains("OSR 0x000"), "{}{}", t.stdout, t.stderr);
    // ES38 and ES39 on the fake's eTPU_C ch2 INJ frame (G9201): a byte, then a PSE write, each restored; and both in
    // one command (G9203's shape)
    let inj = "inj=4:injection_counter@4,p_injection@5";
    let t = dory(&["e200", "etpu", "set", "2", "injection_counter=0x5a", "--engine", "c", "--param", inj, "--restore", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("0x2 --> 0x5a, reads 0x5a") && t.stdout.contains("restored 0x2, reads 0x2") && !t.stdout.contains("moved"), "{}{}", t.stdout, t.stderr);
    let t = dory(&["e200", "etpu", "set", "2", "p_injection=0x0a55a5", "--engine", "c", "--param", inj, "--restore", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("0x4d0 --> 0xa55a5, reads 0xa55a5") && t.stdout.contains("restored 0x4d0, reads 0x4d0") && !t.stdout.contains("moved"), "{}{}", t.stdout, t.stderr);
    let t = dory(&["e200", "etpu", "set", "2", "injection_counter=0x5a,p_injection=0x0a55a5", "--engine", "c", "--param", inj, "--restore", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("with every write in, 0xffe084a4 read 0x5a0a55a5") && t.stdout.contains("restored 0x4d0, reads 0x4d0") && t.stdout.contains("restored 0x2, reads 0x2"), "{}{}", t.stdout, t.stderr);
    let t = dory(&["e200", "etpu", "set", "2", "flags@0/16=1", "--engine", "c", "--param", "inj=4:flags@0/16", "--dry-run", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.code != 0, "a name with @ in SETS: {}{}", t.stdout, t.stderr);
    let t = dory(&["e200", "etpu", "set", "2", "hi=0x1234", "--engine", "c", "--param", "inj=4:hi@0/16", "--restore", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("HI                               +0x00 16  0x200 --> 0x1234, reads 0x1234") && t.stdout.contains("restored 0x200, reads 0x200"), "{}{}", t.stdout, t.stderr);
    let t = dory(&["e200", "nexus", "read", "0xffe084a0", "16", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("0x020004c8") && t.stdout.contains("0x020004d0"), "{}{}", t.stdout, t.stderr);
    // --param (G9176): the same names without the header file
    let t = dory(&["e200", "etpu", "set", "1", "teeth=0x24", "--param", "crank=1:tooth_time@1,teeth@4", "--dry-run", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("TEETH") && t.code == 0, "{}{}", t.stdout, t.stderr);
    let t = dory(&["e200", "etpu", "params", "1", "--param", "crank=1:tooth_time@1,teeth@4", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("CRANK") && t.stdout.contains("TOOTH_TIME"), "{}{}", t.stdout, t.stderr);
    let t = dory(&["e200", "etpu", "set", "1", "teeth=1", "--param", "crank=1:teeth", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.code != 0 && t.stderr.contains("no '@'"), "{}{}", t.stdout, t.stderr);
    // --restore (G9175): written, read back, the old value back, read again
    let t = dory(&["e200", "etpu", "set", "1", "physical_crank_teeth=0x24,link_1=0xdeadbeef", "--names", "crank_auto.h", "--restore", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("0x3c --> 0x24, reads 0x24") && t.stdout.contains("restored 0x3c, reads 0x3c") && t.stdout.contains("restored 0x1020304, reads 0x1020304"), "{}{}", t.stdout, t.stderr);
    // --dry-run (G9170): the plan, nothing written (the frame reads as before)
    let t = dory(&["e200", "etpu", "set", "1", "tooth_time=0x123456,physical_crank_teeth=0x24", "--names", "crank_auto.h", "--dry-run", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("through PSE") && t.stdout.contains("an 8-bit Nexus write at 0xc3fc8204, RWD 0x00000024, the word's bytes 0xff000000") && t.stdout.contains("nothing written") && !t.stdout.contains("reads"), "{}{}", t.stdout, t.stderr);
    // a byte as a sub-word write (G9169), the 24-bit word around it untouched
    let t = dory(&["e200", "etpu", "set", "1", "physical_crank_teeth=0x24", "--names", "crank_auto.h", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("0x3c --> 0x24, reads 0x24") && !t.stdout.contains("rest of the word moved"), "{}{}", t.stdout, t.stderr);
    let bad = dory(&["e200", "etpu", "set", "1", "tooth_time=1,nope=3", "--names", "crank_auto.h", "--fake", "e200z7", "--khz", "1000"]);
    assert!(bad.stderr.contains("NOPE") && !bad.stdout.contains("reads"), "{}{}", bad.stdout, bad.stderr);
    let t = dory(&["e200", "etpu", "params", "1", "--names", "crank_auto.h", "--globals", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("globals at 0xc3fc8000 + offset (8 bytes):"), "{}", t.stdout);
    assert!(t.stdout.contains("ENG_POS_SYNC_STATUS_GLOBAL               +0x05 24  0x000000 (0)"), "{}", t.stdout);
    // --param /LEN (G9207): the frame past the last name as raw words, in offset order
    let t = dory(&["e200", "etpu", "params", "2", "--engine", "c", "--param", "inj=4/16:injection_counter@4,p_injection@5", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("(16 bytes)") && t.stdout.contains("+0x00 32  0x020004c8 (no name)") && t.stdout.contains("+0x0c 32  0x00000000 (no name)"), "{}{}", t.stdout, t.stderr);
    assert!(t.stdout.find("+0x00 32").unwrap() < t.stdout.find("INJECTION_COUNTER").unwrap(), "{}", t.stdout);
    // --global (G9206): a 16-bit global named without a header, set and restored
    let t = dory(&["e200", "etpu", "set", "2", "flags=0x1234", "--engine", "c", "--global", "flags@0x10/16", "--restore", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("FLAGS                            +0x10 16  0x0 --> 0x1234, reads 0x1234") && t.stdout.contains("0xffe08010 read 0x12340000"), "{}{}", t.stdout, t.stderr);
    let bad = dory(&["e200", "etpu", "set", "2", "flags=1", "--engine", "c", "--global", "flags@0x11/32", "--fake", "e200z7", "--khz", "1000"]);
    assert!(bad.code == 2 && bad.stderr.contains("not a place the eTPU puts one"), "{}{}", bad.stdout, bad.stderr);
    // PIR per core (G9205): Core0 0 as PIR39 read, Core1 1 as P42/P196 did
    let t = dory(&["e200", "spr", "pir", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("pir (SPR 286) 0x00000000"), "{}{}", t.stdout, t.stderr);
    let t = dory(&["e200", "spr", "pir", "--cpu", "1", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("pir (SPR 286) 0x00000001"), "{}{}", t.stdout, t.stderr);
    // a global (G9202): SDM + offset, not the frame; 24-bit so through PSE at 0xc3fcc004, and restored
    let t = dory(&["e200", "etpu", "set", "1", "eng_pos_sync_status_global=0x123", "--names", "crank_auto.h", "--dry-run", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("ENG_POS_SYNC_STATUS_GLOBAL") && t.stdout.contains("through PSE (top byte not written) at 0xc3fcc004, RWD 0x00000123"), "{}{}", t.stdout, t.stderr);
    let t = dory(&["e200", "etpu", "set", "1", "eng_pos_sync_status_global=0x123", "--names", "crank_auto.h", "--restore", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("0x0 --> 0x123, reads 0x123") && t.stdout.contains("restored 0x0, reads 0x0") && t.stdout.contains("0xc3fc8004 read 0x00000123"), "{}{}", t.stdout, t.stderr);
    let bad = dory(&["e200", "etpu", "params", "1", "--names", "crank_auto.h", "--watch", "nope", "--fake", "e200z7", "--khz", "1000"]);
    assert_eq!(bad.code, 2, "{}", bad.stdout);
    assert!(bad.stderr.contains("--watch NOPE: not one of CRANK's parameters or a global in --names"), "{}", bad.stderr);
    let bad = dory(&["e200", "etpu", "params", "1", "--watch", "tooth_count", "--fake", "e200z7", "--khz", "1000"]);
    assert_eq!(bad.code, 2, "{}", bad.stdout);
}

/// G9523: `e200 id` on the e200z7 reads MIDR1/2 and PFCR0 over Nexus with the core left running (a halt latched the
/// debug freeze, TR1); the z0 still halts for them
#[test]
fn e200z7_id_reads_without_a_halt() {
    let o = dory(&["e200", "id", "--fake", "e200z7", "--khz", "1000", "--json"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    let j: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    assert_eq!(j["result"]["was_running"], false, "{j}");
    // G9529: the MPC5777C's one SIU_MIDR and PFLASH_PFCR1, not the MPC560xB's MIDR2 and PFCR0
    assert_eq!(j["result"]["midr"]["part"], "MPC5777", "{j}");
    assert_eq!(j["result"]["midr"]["package"], "516-pin", "{j}");
    assert_eq!(j["result"]["midr"]["mask"], "3N45H", "{j}");
    assert!(j["result"]["pfcr0"].is_null() && j["result"]["pfcr1"] == "0x00000000", "{j}");
    let z0 = dory(&["e200", "id", "--fake", "e200", "--khz", "1000", "--json"]);
    let j0: Value = serde_json::from_str(z0.stdout.trim()).unwrap();
    assert_eq!(j0["result"]["was_running"], true, "{j0}");
}

/// G9525 (EC50): on stock SIU_HLT1 halts both eTPUs, so `etpu params` says that rather than a bare bus error
#[test]
fn e200z7_etpu_params_names_the_hlt1_halt() {
    for (eng, bit) in [("a", "ETPUA"), ("c", "ETPUC")] {
        let o = dory(&["e200", "etpu", "params", "1", "--engine", eng, "--fake", "e200z7-etpuoff", "--khz", "1000"]);
        assert_eq!(o.code, 1, "{}{}", o.stdout, o.stderr);
        assert!(o.stderr.contains(&format!("eTPU halted by SIU_HLT1 (0x5f38ff80, {bit} set")), "{}", o.stderr);
    }
}

/// G9526 (EC50b): a read of an ECC-bad SDM word bus-errors and raises NCF 20: `etpu params` names MESR DNCERR when
/// its read fails that way, and the plain reads warn before they touch SDM
#[test]
fn e200z7_sdm_ecc_read_is_named_and_warned() {
    let o = dory(&["e200", "etpu", "params", "2", "--fake", "e200z7-sdmecc", "--khz", "1000"]);
    assert_eq!(o.code, 1, "{}{}", o.stdout, o.stderr);
    assert!(o.stderr.contains("MESR is 0x00008000, DNCERR") && o.stderr.contains("NCF 20"), "{}", o.stderr);
    let ok = dory(&["e200", "etpu", "params", "1", "--fake", "e200z7-sdmecc", "--khz", "1000"]);
    assert_eq!(ok.code, 0, "{}{}", ok.stdout, ok.stderr);
    for args in [&["e200", "nexus", "read", "0xc3fc8280", "4"][..], &["e200", "peek", "0xffe08000"], &["e200", "read", "0xc3fcc000", "8"]] {
        let r = dory(&[args, &["--fake", "e200z7-sdmecc", "--khz", "1000", "--json"]].concat());
        let j: Value = serde_json::from_str(r.stdout.trim()).unwrap();
        assert!(j["warnings"].to_string().contains("G9526"), "{args:?}: {j}");
    }
    let far = dory(&["e200", "nexus", "read", "0x40000000", "4", "--fake", "e200z7-sdmecc", "--khz", "1000", "--json"]);
    assert!(!far.stdout.contains("G9526"), "{}", far.stdout);
}

/// G9531: `faults` on the MPC5777C reads SIU_RSR, not the MPC560xB's RGM (none at 0xC3FE_4000 here, a false "no
/// flags"), and names the PC's region by the part file; the z0 keeps RGM
#[test]
fn e200z7_faults_reads_siu_rsr_not_rgm() {
    let o = dory(&["e200", "faults", "--fake", "e200z7-intreset", "--khz", "1000", "--json"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    let j: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    let f = &j["result"]["faults"];
    assert!(f["rgm_fes"].is_null() && f["rgm_des"].is_null() && f["siu_rsr"].is_string(), "{f}");
    let z0 = dory(&["e200", "faults", "--fake", "e200", "--khz", "1000", "--json"]);
    let j0: Value = serde_json::from_str(z0.stdout.trim()).unwrap();
    let f0 = &j0["result"]["faults"];
    assert!(f0["siu_rsr"].is_null() && f0["rgm_des"] == "0x00008000", "{f0}");
    let t = dory(&["e200", "faults", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("SIU_RSR 0x") && !t.stdout.contains("RGM_FES") && !t.stdout.contains("J17"), "{}", t.stdout);
}

/// G9532: `--no-bus` lets the JTAG/OnCE-only commands run and refuses the rest in one line (exit non-zero, before
/// the probe opens); on the z0 `profile` halts to sample, so the OnCE gate refuses it there too
#[test]
fn e200_no_bus_runs_once_commands_and_refuses_the_rest() {
    for c in [&["e200", "status"][..], &["e200", "pcfifo"], &["e200", "breaks"], &["e200", "nexus", "reg", "0"]] {
        let o = dory(&[c, &["--fake", "e200z7", "--khz", "1000", "--no-bus"]].concat());
        assert_eq!(o.code, 0, "{c:?}: {}{}", o.stdout, o.stderr);
    }
    for c in [&["e200", "id"][..], &["e200", "safety"], &["e200", "regs"], &["e200", "nexus", "read", "0x40000000", "4"], &["e200", "etpu", "params", "1"], &["e200", "reset"]] {
        let o = dory(&[c, &["--fake", "e200z7", "--khz", "1000", "--no-bus", "--json"]].concat());
        assert_ne!(o.code, 0, "{c:?}: {}", o.stdout);
        let j: Value = serde_json::from_str(o.stdout.trim()).unwrap();
        assert_eq!(j["error"]["kind"], "refused_by_policy", "{c:?}: {j}");
        assert!(j["error"]["message"].as_str().unwrap().contains("G9521"), "{j}");
    }
    let z0 = dory(&["e200", "profile", "--samples", "3", "--fake", "e200", "--khz", "1000", "--no-bus"]);
    assert_ne!(z0.code, 0);
    assert!(z0.stderr.contains("a halt for each sample (no PC FIFO on this core): refused under --no-bus"), "{}", z0.stderr);
}

/// G9566: a multi-word read on the MPC5777C goes around the SVD's reserved offsets (H's P461: FlexCAN_A +0x0C machine-checks
/// the halted core), with a note; `--raw` reads them; a `--view` stuffed load over one is refused (the fake panics on a core
/// load there, so no panic means none was made)
#[test]
fn e200z7_reads_go_around_reserved_offsets() {
    let o = dory(&["e200", "peek", "0xfffc0000", "8", "--fake", "e200z7", "--khz", "1000", "--json"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    let j: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    let d = &j["result"];
    assert_eq!(d["reserved"], serde_json::json!(["0xfffc000c"]), "{}", o.stdout);
    // and the RAM-backed masks after it (G9845)
    assert_eq!(d["flexcan_ram"], serde_json::json!(["0xfffc0010", "0xfffc0014", "0xfffc0018"]), "{}", o.stdout);
    assert!(d["words"][3].is_null() && d["words"][0] == "0x5980000f" && d["words"][4].is_null() && d["words"][7] == "0x00000000", "{}", o.stdout);
    let o = dory(&["e200", "read", "0xfffc0008", "12", "--fake", "e200z7", "--khz", "1000"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    let all = format!("{}{}", o.stdout, o.stderr);
    assert!(all.contains("read around 1 reserved word") && all.contains("0xfffc000c (FLEXCAN_A)"), "{all}");
    // --raw does read it: the strict fake stops on the access (G9568), which shows it was made
    let o = dory(&["e200", "peek", "0xfffc0000", "8", "--raw", "--fake", "e200z7", "--khz", "1000"]);
    assert_ne!(o.code, 0);
    assert!(o.stderr.contains("G9568: a read at 0xfffc000c"), "{}", o.stderr);
    let o = dory(&["e200", "peek", "0xfffc0000", "8", "--view", "bypass", "--fake", "e200z7", "--khz", "1000", "--json"]);
    assert_ne!(o.code, 0);
    assert!(o.stdout.contains("G9566") && !o.stderr.contains("panicked"), "{}{}", o.stdout, o.stderr);
    let o = dory(&["e200", "peek", "0xfffc0000", "3", "--view", "bypass", "--fake", "e200z7", "--khz", "1000"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
}

/// G9662: --map names the microPC (the fake's engine halts at 0x14) and its .lst line, from the map's lst folder;
/// --at resolves a name for break
#[test]
fn etpu_map_names_the_micropc() {
    let o = dory(&["e200", "etpu", "step", "1", "--engine", "c", "--map", "etpu.map", "--fake", "e200z7", "--khz", "1000"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    assert!(o.stdout.contains("from microPC 0x0014  SPARK.INIT+0x4: alu p = p+0x8"), "{}", o.stdout);
    let o = dory(&["e200", "etpu", "break", "--at", "SPARK.INIT+0x8", "--engine", "c", "--map", "etpu.map", "--fake", "e200z7", "--khz", "1000"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    assert!(o.stdout.contains("BWA 0xfffc0018"), "{}", o.stdout);
    let o = dory(&["e200", "etpu", "break", "--at", "SPARK.INIT", "--engine", "c", "--fake", "e200z7", "--khz", "1000"]);
    assert_eq!(o.code, 2);
    assert!(o.stderr.contains("needs --map FILE"), "{}", o.stderr);
}

/// G9664: halting, stepping or breaking with a map whose image runs CRANK or CAM warns once that the engine loses
/// sync (NB59); a map without them, or no map, says nothing
#[test]
fn an_angle_mode_halt_warns_once() {
    let w = "loses sync and doesn't get it back on go by itself";
    let o = dory(&["e200", "etpu", "halt", "--engine", "c", "--map", "etpu-crank.map", "--fake", "e200z7", "--khz", "1000"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    assert!(o.stderr.contains("this map's image runs CRANK (angle mode)") && o.stderr.contains(w) && o.stderr.contains("NB59"), "{}", o.stderr);
    for a in [&["e200", "etpu", "step", "1", "--engine", "c", "--map", "etpu.map"][..], &["e200", "etpu", "step", "1", "--engine", "c"][..]] {
        let o = dory(&[a, &["--fake", "e200z7", "--khz", "1000"]].concat());
        assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
        assert!(!o.stderr.contains(w), "{a:?}: {}", o.stderr);
    }
    std::fs::write(fixtures().join("batch-g9664.txt"), "e200 etpu halt --engine c --map etpu-crank.map
e200 etpu step 1 --engine c --map etpu-crank.map
e200 etpu go --engine c
").unwrap();
    let o = dory(&["batch", "batch-g9664.txt", "--fake", "e200z7", "--each", "--khz 1000"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    assert_eq!(o.stderr.matches(w).count(), 1, "{}", o.stderr);
}

/// G9671: in the fake, Core0's Nexus comes back after an eTPU command in the same session (the OCMD load starts a
/// Nexus access at its select), as on silicon: NB61's batch, and `etpu status` then `params`, with and without the pin
#[test]
fn core0_nexus_after_an_etpu_command() {
    std::fs::write(fixtures().join("batch-g9671.txt"), "e200 etpu status --engine c --tcr --count 2 --every 0
e200 etpu halt --engine c
e200 etpu status --engine c --tcr --count 2 --every 0
e200 etpu go --engine c
e200 etpu params 0 --engine c
e200 etpu status --engine c --tcr --count 2 --every 0
").unwrap();
    for each in ["--khz 1000", "--tap-enable GP8 --khz 1000"] {
        let o = dory(&["batch", "batch-g9671.txt", "--fake", "e200z7", "--each", each]);
        assert_eq!(o.code, 0, "{each}: {}{}", o.stdout, o.stderr);
        assert_eq!(o.stdout.matches("moved between").count(), 3, "{each}: {}", o.stdout);
    }
}

/// G9665: `etpu params --map` names the frame by the map's function number, and the globals, with no header
#[test]
fn etpu_params_names_from_the_map() {
    let o = dory(&["e200", "etpu", "params", "0", "--engine", "c", "--map", "etpu-crank.map", "--globals", "--fake", "e200z7", "--khz", "1000", "--json"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    let j: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    let r = &j["result"];
    assert_eq!(r["function"], "CRANK", "{r}");
    let names: Vec<&str> = r["params"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["BLANK_TIME", "TCR2_ADJUSTMENT", "ERROR"], "{r}");
    assert_eq!(r["params"][1]["signed"], true, "{r}");
    assert_eq!(r["params"][0].get("signed"), None, "unsigned isn't said: {r}");
    let g: Vec<&str> = r["globals"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(g, ["ENG_POS_STATE", "ENG_CYCLE_TCR2_TICKS"], "{r}");
}

/// G9663: `boot --dis N` with no objdump gives the raw words and the `e200 dis` line to run where there is one
#[test]
fn boot_dis_without_an_objdump_says_how() {
    let o = dory(&["e200", "boot", "--dis", "3", "--objdump", "no-such-objdump", "--fake", "e200z7", "--khz", "1000"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    assert!(o.stdout.contains("starts at 0x00020008 as VLE: 78000000 ffffffff ffffffff (raw: "), "{}", o.stdout);
    assert!(o.stdout.contains("dory e200 dis 0x00020008 --count 3 --objdump PATH, with this command's --probe, --tap-enable and --khz"), "{}", o.stdout);
}

/// G9669: `etpu status --tcr` reads TB1R/TB2R (the strict fake stops on a reserved word, so a run is a read of a
/// declared one), counts moves over --count, and is refused under --no-bus and when SIU_HLT1 halts the engine
#[test]
fn etpu_status_reads_the_time_bases() {
    for k in ["a", "b", "c"] {
        let o = dory(&["e200", "etpu", "status", "--engine", k, "--tcr", "--count", "3", "--every", "0", "--fake", "e200z7", "--khz", "1000", "--json"]);
        assert_eq!(o.code, 0, "{k}: {}{}", o.stdout, o.stderr);
        let j: Value = serde_json::from_str(o.stdout.trim()).unwrap();
        assert_eq!(j["result"]["tcr"].as_array().unwrap().len(), 3, "{j}");
        assert_eq!(j["result"]["tcr1_moved"], 0, "{j}");
    }
    let o = dory(&["e200", "etpu", "status", "--engine", "c", "--tcr", "--no-bus", "--fake", "e200z7", "--khz", "1000"]);
    assert_ne!(o.code, 0);
    assert!(o.stderr.contains("reads TB1R/TB2R over the bus: refused under --no-bus"), "{}", o.stderr);
    let o = dory(&["e200", "etpu", "status", "--engine", "c", "--tcr", "--fake", "e200z7-etpuoff", "--khz", "1000"]);
    assert_ne!(o.code, 0);
    assert!(o.stderr.contains("eTPU_C halted by SIU_HLT1") && o.stderr.contains("ETPUC set"), "{}", o.stderr);
}

/// G9575: with DORY_RISE_LOG, each process that raises the pin from low appends one line, with NCF 9 as the
/// command read it right after the rise (status's G9571 check or safety's own read, before any clear); none without
#[test]
fn the_rise_log_has_a_line_a_rise() {
    let dir = std::env::temp_dir().join(format!("dory-rise-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let log = dir.join("rise.log");
    let _ = std::fs::remove_file(&log);
    let run = |a: &[&str], env: bool| {
        let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_dory"));
        c.args(a);
        if env {
            c.env("DORY_RISE_LOG", &log);
        }
        assert!(c.output().unwrap().status.success(), "{a:?}");
    };
    run(&["e200", "safety", "--clear-ncf", "9", "--tap-release", "--fake", "e200z7-ncf9", "--tap-enable", "GP8", "--khz", "1000"], true);
    run(&["e200", "status", "--fake", "e200z7", "--tap-enable", "GP8", "--khz", "1000"], true);
    run(&["e200", "status", "--fake", "e200z7", "--tap-enable", "GP8", "--khz", "1000"], false);
    let t = std::fs::read_to_string(&log).unwrap();
    let l: Vec<&str> = t.lines().collect();
    assert_eq!(l.len(), 2, "{t}");
    assert!(l[0].ends_with(" rise cmd=e200_safety probe=FAKE0001 pin=GP8 ncf9=set released=yes"), "{t}");
    assert!(l[1].ends_with(" rise cmd=e200_status probe=FAKE0001 pin=GP8 ncf9=clear released=no"), "{t}");
    // a batch: one line, named for the command that raised the pin, not the batch's last
    let _ = std::fs::remove_file(&log);
    std::fs::write(dir.join("b.txt"), "e200 status
e200 id
").unwrap();
    run(&["batch", dir.join("b.txt").to_str().unwrap(), "--fake", "e200z7", "--each", "--tap-enable GP8 --khz 1000"], true);
    let t = std::fs::read_to_string(&log).unwrap();
    assert_eq!(t.lines().count(), 1, "{t}");
    assert!(t.contains(" rise cmd=e200_status "), "{t}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// G9572: `dory batch` raises JCOMP once for every line (the freeze note once, the NCF 9 warning once), stops at the
/// first failed line with its exit code unless --keep-going, and says which line
#[test]
fn batch_raises_jcomp_once_and_stops_at_a_failure() {
    let o = dory(&["batch", "batch.txt", "--fake", "e200z7-ncf9", "--each", "--tap-enable GP8 --khz 1000", "--echo"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    let all = format!("{}{}", o.stdout, o.stderr);
    assert_eq!(all.matches("JCOMP is up from here on").count(), 1, "{all}");
    assert_eq!(all.matches("NCF 9 (SPURIOUS_DEBUG_SSCM_ACTIVATION) is enabled").count(), 1, "{all}");
    assert_eq!(all.matches("$ e200 ").count(), 3, "{all}");
    let o = dory(&["batch", "batch-fail.txt", "--fake", "e200z7", "--each", "--khz 1000"]);
    assert_eq!(o.code, 1, "{}{}", o.stdout, o.stderr);
    assert!(o.stderr.contains("batch-fail.txt:2: e200 peek failed; the rest not run"), "{}", o.stderr);
    assert_eq!(o.stdout.matches("IDCODE").count(), 1, "line 3 not run: {}", o.stdout);
    let o = dory(&["batch", "batch-fail.txt", "--keep-going", "--fake", "e200z7", "--each", "--khz 1000"]);
    assert_eq!(o.code, 1);
    assert_eq!(o.stdout.matches("IDCODE").count(), 2, "line 3 ran: {}", o.stdout);
}

/// G9571: on a part whose FCCU reacts to NCF 9, the command that raises JCOMP warns (it may have just set it), and
/// `safety` says so; not on stock's configuration, not without a rise, and nothing read under --no-bus
#[test]
fn e200z7_warns_when_ncf9_has_a_reaction() {
    let warned = |args: &[&str]| {
        let o = dory(args);
        assert_eq!(o.code, 0, "{args:?}: {}{}", o.stdout, o.stderr);
        format!("{}{}", o.stdout, o.stderr).contains("NCF 9 (SPURIOUS_DEBUG_SSCM_ACTIVATION) is enabled (FAULT at once, a reset in FAULT (NCFS_CFG0 field 2))")
    };
    assert!(warned(&["e200", "status", "--fake", "e200z7-ncf9", "--tap-enable", "GP8", "--khz", "1000"]));
    assert!(!warned(&["e200", "status", "--fake", "e200z7-ncf9", "--khz", "1000"]), "no rise, no read");
    assert!(!warned(&["e200", "status", "--fake", "e200z7", "--tap-enable", "GP8", "--khz", "1000"]), "NCF 9 not enabled");
    assert!(!warned(&["e200", "status", "--no-bus", "--fake", "e200z7-ncf9", "--tap-enable", "GP8", "--khz", "1000"]), "--no-bus reads nothing");
    assert!(warned(&["e200", "safety", "--fake", "e200z7-ncf9", "--khz", "1000"]));
    assert!(warned(&["e200", "safety", "--armed", "--fake", "e200z7-ncf9", "--khz", "1000"]));
}

/// G9830, G9831: FlexCAN's RXFIR (+0x4C; a host read machine-checks while its RAM word is unwritten, P514) and its RAM
/// window (+0xA80-0xADF; a plain read machine-checks, P512) aren't read on the MPC5777C: `peek` and `read` go around
/// both (the window as reserved, it has no register in the SVD), the raw read paths are refused, `periph` leaves
/// RXFIR out of a block and the survey but reads it, with a warning, when named, and --raw reads it (the fake's bus
/// error). The strict fake stops on any other read of either, so no panic means none was made
#[test]
fn e200z7_flexcan_rxfir_and_its_window_are_not_read() {
    let o = dory(&["e200", "peek", "0xfffc0a7c", "3", "--fake", "e200z7", "--khz", "1000", "--json"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    let j: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    // the window sits in the SVD's hole after the RXIMRs (+0x980-0xADF), all of it gone around
    assert_eq!(j["result"]["reserved"], serde_json::json!(["0xfffc0a7c", "0xfffc0a80", "0xfffc0a84"]), "{}", o.stdout);
    let o = dory(&["e200", "read", "0xc3e64aa8", "8", "--fake", "e200z7", "--khz", "1000"]);
    assert!(o.code == 0 && format!("{}{}", o.stdout, o.stderr).contains("0xc3e64aa8 (FLEXCAN_D)"), "{}{}", o.stdout, o.stderr);
    let o = dory(&["e200", "peek", "0xfffc0044", "3", "--fake", "e200z7", "--khz", "1000", "--json"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    let j: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(j["result"]["flexcan_ram"], serde_json::json!(["0xfffc0048", "0xfffc004c"]), "{}", o.stdout);
    assert!(j["result"]["words"][2].is_null() && j["result"]["words"][1].is_null() && j["result"]["words"][0] == "0x00000000", "{}", o.stdout);
    let o = dory(&["e200", "peek", "0xfffc0048", "2", "--fake", "e200z7", "--khz", "1000"]);
    let all = format!("{}{}", o.stdout, o.stderr);
    assert!(o.code == 0 && all.contains("0xfffc004c: (FlexCAN RXFIR, not read: G9831)") && all.contains("0xfffc0048: (FlexCAN RAM, not read: G9845)") && all.contains("read around 0xfffc0048 (FLEXCAN_A RAM) 0xfffc004c (FLEXCAN_A RXFIR)"), "{all}");
    // G9845: an MB range gone around whole
    let o = dory(&["e200", "read", "0xfffc0080", "16", "--fake", "e200z7", "--khz", "1000"]);
    assert!(o.code == 0 && format!("{}{}", o.stdout, o.stderr).contains("0xfffc008c (FLEXCAN_A RAM)"), "{}{}", o.stdout, o.stderr);
    for (args, g) in [
        (&["e200", "nexus", "read", "0xfffc0aa8", "4"][..], "G9830"),
        (&["e200", "peek", "0xfffc4a80", "--view", "nexus"], "G9830"),
        (&["e200", "sample", "0xfffc0a80", "--count", "1"], "G9830"),
        (&["e200", "nexus", "read", "0xfffc4048", "8"], "G9831"),
        (&["e200", "peek", "0xc3e6004c", "--view", "nexus"], "G9831"),
        (&["e200", "peek", "0xfffc004c", "--view", "bypass"], "G9831"),
        (&["e200", "poke", "0xfffc004c", "0"], "G9831"),
        (&["e200", "nexus", "read", "0xc3e64880", "4"], "G9845"),
        (&["e200", "sample", "0xc3e60080", "--count", "1"], "G9845"),
        (&["e200", "poke", "0xfffc0010", "0"], "G9845"),
    ] {
        let o = dory(&[args, &["--fake", "e200z7", "--khz", "1000", "--json"]].concat());
        assert!(o.code != 0 && o.stdout.contains(g) && !o.stderr.contains("panicked"), "{args:?}: {}{}", o.stdout, o.stderr);
    }
    // --raw reads RXFIR: the fake bus-errors it as the board does with the word unwritten, and doesn't stop
    let o = dory(&["e200", "peek", "0xfffc404c", "--raw", "--fake", "e200z7", "--khz", "1000"]);
    assert!(o.code != 0 && !o.stderr.contains("panicked") && !o.stderr.contains("G9831"), "{}{}", o.stdout, o.stderr);
    let t = dory(&["e200", "periph", "flexcan_a", "--model", "can-hw", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.code == 0 && t.stdout.contains("FLEXCAN_A.RXFIR              0xfffc004c  not read: FLEXCAN_A RXFIR: a host read") && t.stdout.contains("`periph FLEXCAN_A.RXFIR` reads it by name") && t.stdout.contains("FLEXCAN_A.RXFGMASK           0xfffc0048  not read: FLEXCAN_A RXFGMASK (RAM-backed): kept in FlexCAN's ECC RAM") && t.stdout.contains("FLEXCAN_A.MCR                0xfffc0000  0x5980000f"), "{}{}", t.stdout, t.stderr);
    let t = dory(&["e200", "periph", "--survey", "--model", "can-hw", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.code == 0 && t.stdout.contains("RXFIR not read (its host read can machine-check, G9831)") && !t.stderr.contains("panicked"), "{}{}", t.stdout, t.stderr);
    // by name: read, with a warning (the fake's word is unwritten, so the read errors, and nothing stops)
    let t = dory(&["e200", "periph", "flexcan_a.rxfir", "--model", "can-hw", "--fake", "e200z7", "--khz", "1000"]);
    let all = format!("{}{}", t.stdout, t.stderr);
    assert!(all.contains("FLEXCAN_A.RXFIR read because you named it") && !all.contains("panicked") && !t.stdout.contains("not read: FLEXCAN_A RXFIR"), "{all}");
    let t = dory(&["e200", "periph", "flexcan_a.rxfgmask", "--model", "can-hw", "--fake", "e200z7", "--khz", "1000"]);
    let all = format!("{}{}", t.stdout, t.stderr);
    assert!(all.contains("FLEXCAN_A.RXFGMASK read because you named it: FLEXCAN_A RXFGMASK (RAM-backed)") && !all.contains("panicked"), "{all}");
}

/// G9841: `periph --survey --at-reset --expect`: each block after its own reset into debug, compared with the file;
/// refused when the reset didn't stop at the vector after a pin reset alone (the BAM or the image ran first)
#[test]
fn e200z7_periph_at_reset_compares_after_a_reset_at_the_vector() {
    let at = |fake: &str, f: &str| dory(&["e200", "periph", "--survey", "--at-reset", "--expect", f, "--model", "can-hw", "--fake", fake, "--khz", "1000", "--json"]);
    let o = at("e200z7-vector", "expect-ok.json");
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    let j: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    let r = &j["result"];
    let b = &r["blocks"][0];
    assert!(b["block"] == "FLEXCAN_A" && b["as_expected"] == 1 && b["pc"] == "0xfffffffc" && b["siu_rsr"] == "0x40000000" && r["blocks"].as_array().unwrap().len() == 1, "{}", o.stdout);
    assert!(r["not_in_svd"] == serde_json::json!(["NOPE.X"]) && r["dory_skips"]["FLEXCAN_A.RXFIR"].as_str().unwrap().contains("G9845") && r["dory_skips"]["TDM.TDRSR"] == "never read (G4)" && r["stopped"].is_null(), "{}", o.stdout);
    let o = at("e200z7-vector", "expect-off.json");
    let j: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    let mm = &j["result"]["blocks"][0]["mismatch"][0];
    assert!(o.code == 0 && mm["name"] == "FLEXCAN_A.MCR" && mm["read"] == "0x5980000f" && mm["differs"] == "0x1" && mm["from"] == "SVD", "{}", o.stdout);
    // the plain fake's reset into debug lands in the image (the BAM ran): refused, nothing read, and the image run again
    let o = at("e200z7", "expect-ok.json");
    let j: serde_json::Value = serde_json::from_str(&o.stdout).unwrap_or_else(|e| panic!("{e}: {}{}", o.stdout, o.stderr));
    let b = &j["result"]["blocks"][0];
    assert!(o.code != 0 && b["refused"] == true && b.get("read").is_none() && b["missed_resets"].as_array().map(|v| v.len()) == Some(2) && o.stdout.contains("didn't stop at the vector") && !o.stderr.contains("panicked"), "{}{}", o.stdout, o.stderr);
    // G9848: LO read on its own 16 bits, HI (the read effect) never
    let o = dory(&["e200", "periph", "--survey", "--at-reset", "--expect", "expect-half.json", "--model", "half-hw", "--fake", "e200z7-vector", "--khz", "1000", "--json"]);
    let j: serde_json::Value = serde_json::from_str(&o.stdout).unwrap_or_else(|e| panic!("{e}: {}{}", o.stdout, o.stderr));
    let b = &j["result"]["blocks"][0];
    assert!(o.code == 0 && b["block"] == "HALF" && b["read"] == 1 && b["as_expected"] == 1 && b["expected_not_read"] == 0, "{}{}", o.stdout, o.stderr);
    for args in [&["e200", "periph", "--survey", "--at-reset"][..], &["e200", "periph", "--survey", "--expect", "expect-ok.json"], &["e200", "periph", "flexcan_a", "--at-reset", "--expect", "expect-ok.json"]] {
        let o = dory(&[args, &["--model", "can-hw", "--fake", "e200z7-vector", "--khz", "1000"]].concat());
        assert!(o.code != 0 && format!("{}{}", o.stdout, o.stderr).contains("--at-reset and --expect FILE go together"), "{args:?}: {}{}", o.stdout, o.stderr);
    }
}

/// The fake's core runs the BAM map's instructions at 0xfffffffc without the PC overflowing (an add that panicked
/// in a debug build when `reset --halt` landed at the vector)
#[test]
fn e200z7_reset_halt_at_the_vector_sets_the_bam_map() {
    let o = dory(&["e200", "reset", "--halt", "--fake", "e200z7-vector", "--khz", "1000"]);
    assert!(o.code == 0 && o.stdout.contains("pc 0xfffffffc") && o.stdout.contains("MMU: the BAM's map") && !o.stderr.contains("panicked"), "{}{}", o.stdout, o.stderr);
}

/// N list 15: `e200 dreg` writes and reads back IAC5-8 and DBCR1/4/5/6 through the OnCE, keeps DBCR0's EDM, and refuses
/// DBERC0 and EDBCR0 writes
#[test]
fn e200z7_dreg_reads_and_writes_the_debug_registers() {
    for (name, v) in [("iac5", "0x40001000"), ("iac8", "0x40001ffe"), ("dbcr1", "0x00800000"), ("dbcr5", "0x12345678"), ("dbcr6", "0x80000000")] {
        let o = dory(&["e200", "dreg", name, v, "--fake", "e200z7", "--khz", "1000", "--json"]);
        let j: serde_json::Value = serde_json::from_str(&o.stdout).unwrap_or_else(|e| panic!("{e}: {}{}", o.stdout, o.stderr));
        let want = format!("{:#010x}", u32::from_str_radix(&v[2..], 16).unwrap());
        assert!(o.code == 0 && j["result"]["value"] == want.as_str(), "{name}: {}{}", o.stdout, o.stderr);
    }
    let o = dory(&["e200", "dreg", "dbcr0", "0x00800000", "--fake", "e200z7", "--khz", "1000", "--json"]);
    let j: serde_json::Value = serde_json::from_str(&o.stdout).unwrap_or_else(|e| panic!("{e}: {}{}", o.stdout, o.stderr));
    assert!(o.code == 0 && j["result"]["value"] == "0x80800000", "{}{}", o.stdout, o.stderr);
    // an IAC5 enable outlives the next command's attach (dbcr0::USER keeps IAC5-8), and `clear` drops it
    let o = dory(&["batch", "batch-dreg.txt", "--fake", "e200z7", "--each", "--khz 1000"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    assert!(o.stdout.contains("written 0x00004000, reads 0x80004000") && o.stdout.contains("dbcr0 (OnCE 0x31) 0x80004000") && o.stdout.contains("dbcr0 (OnCE 0x31) 0x80000000"), "{}{}", o.stdout, o.stderr);
    for name in ["dberc0", "edbcr0"] {
        let o = dory(&["e200", "dreg", name, "0", "--fake", "e200z7", "--khz", "1000"]);
        assert!(o.code != 0 && format!("{}{}", o.stdout, o.stderr).contains("read-only here"), "{name}: {}{}", o.stdout, o.stderr);
    }
    let o = dory(&["e200", "dreg", "dbcr9", "--fake", "e200z7", "--khz", "1000"]);
    assert!(o.code != 0 && format!("{}{}", o.stdout, o.stderr).contains("not a debug register here"), "{}{}", o.stdout, o.stderr);
}

/// G9837: a poke to FCCU NCFK or NCF_Sn gets a note pointing at `safety --clear-ncf`; another FCCU word doesn't
#[test]
fn e200z7_poke_to_fccu_ncf_words_points_at_clear_ncf() {
    for a in ["0xc3f80080", "0xc3f80090"] {
        let o = dory(&["e200", "poke", a, "0", "--fake", "e200z7", "--khz", "1000"]);
        let all = format!("{}{}", o.stdout, o.stderr);
        assert!(all.contains("a poke doesn't clear an NCF") && all.contains("safety --clear-ncf") && !all.contains("panicked"), "{a}: {all}");
    }
    let o = dory(&["e200", "poke", "0xc3f800b4", "0xffff", "--fake", "e200z7", "--khz", "1000"]);
    assert!(!format!("{}{}", o.stdout, o.stderr).contains("clear-ncf"), "{}{}", o.stdout, o.stderr);
}

/// G9568: `poke` and `load` refuse a range with a reserved word in it unless --raw (a core store there can machine-check
/// the part, P461); the strict fake panics on any whole-reserved-word access, so no panic means none was made
#[test]
fn e200z7_writes_refuse_reserved_offsets() {
    for args in [&["e200", "poke", "0xfffc0008", "0", "0"][..], &["e200", "load", "e200-12.bin", "--at", "0xfffc0004"]] {
        let o = dory(&[args, &["--fake", "e200z7", "--khz", "1000", "--json"]].concat());
        assert_ne!(o.code, 0, "{args:?}");
        assert!(o.stdout.contains("G9568") && o.stdout.contains("0xfffc000c (FLEXCAN_A)") && !o.stderr.contains("panicked"), "{args:?}: {}{}", o.stdout, o.stderr);
    }
}

/// G9564: the CSE is never read on the MPC5777C: `intc`/`periph --survey` with a model that has it leave it out by
/// name, `periph CSE...` and a plain `peek` there are refused, and nothing panics (no access reached the fake)
#[test]
fn e200z7_cse_is_never_read() {
    for (args, want) in [
        (&["e200", "intc", "--model", "halt-hw"][..], "left out, never read on this part (G4, G9564, G9840): CSE"),
        (&["e200", "periph", "--survey", "--model", "halt-hw"], "CSE: left out, the crypto engine, G4"),
    ] {
        let o = dory(&[args, &["--fake", "e200z7", "--khz", "1000"]].concat());
        assert_eq!(o.code, 0, "{args:?}: {}{}", o.stdout, o.stderr);
        assert!(o.stdout.contains(want), "{args:?}: {}", o.stdout);
    }
    for args in [&["e200", "periph", "CSE.SR", "--model", "halt-hw"][..], &["e200", "peek", "0xfff14004"]] {
        let o = dory(&[args, &["--fake", "e200z7", "--khz", "1000", "--json"]].concat());
        assert_ne!(o.code, 0, "{args:?}");
        assert!(!o.stderr.contains("panicked"), "{}", o.stderr);
        assert!(o.stdout.contains("G9564"), "{args:?}: {}", o.stdout);
    }
}

/// G9840: the TDM (whole) and SSCM_LCSTAT are G4 never-reads: `periph --survey` and `periph SSCM` leave them out by
/// name, `periph` naming either is refused, and a `peek`, `nexus read` or `poke` there is refused in the Once layer.
/// The strict fake stops on any access to them, so no panic means none was made
#[test]
fn e200z7_tdm_and_sscm_lcstat_are_never_read() {
    let o = dory(&["e200", "periph", "--survey", "--model", "can-hw", "--fake", "e200z7", "--khz", "1000"]);
    assert!(o.code == 0 && o.stdout.contains("TDM: left out, the tamper detection module, G4") && o.stdout.contains("SSCM.LCSTAT: left out, the life cycle, G4") && !o.stderr.contains("panicked"), "{}{}", o.stdout, o.stderr);
    let o = dory(&["e200", "periph", "sscm", "--model", "can-hw", "--fake", "e200z7", "--khz", "1000"]);
    assert!(o.code == 0 && o.stdout.contains("SSCM.STATUS") && !o.stdout.contains("SSCM.LCSTAT") && !o.stderr.contains("panicked"), "{}{}", o.stdout, o.stderr);
    for args in [
        &["e200", "periph", "SSCM.LCSTAT", "--model", "can-hw"][..],
        &["e200", "periph", "TDM", "--model", "can-hw"],
        &["e200", "peek", "0xffff8030", "2"],
        &["e200", "peek", "0xfff18004"],
        &["e200", "nexus", "read", "0xfff1bffc", "8"],
        &["e200", "poke", "0xfff18004", "0"],
    ] {
        let o = dory(&[args, &["--fake", "e200z7", "--khz", "1000", "--json"]].concat());
        assert!(o.code != 0 && o.stdout.contains("G9840") && !o.stderr.contains("panicked"), "{args:?}: {}{}", o.stdout, o.stderr);
    }
}

/// G9563: `safety --armed` is one read with no writes, so the flags that write or poll are refused with it
#[test]
fn e200z7_safety_armed_takes_no_writing_flag() {
    for f in [&["--clear-ncf", "42"][..], &["--unhalt-stcu"], &["--watch"]] {
        let o = dory(&[&["e200", "safety", "--armed", "--fake", "e200z7-ncf42", "--khz", "1000"][..], f].concat());
        assert_eq!(o.code, 2, "{f:?}: {}{}", o.stdout, o.stderr);
        assert!(o.stderr.contains("--armed is one read with no writes"), "{}", o.stderr);
    }
}

/// G9560: every command the table marks as running under `--no-bus` (`dory commands --json`'s no_bus) runs with it
/// on the z7 fakes, and under DORY_FAKE_STRICT a bus access, halt or reset the gate stops panics: so none is reached.
/// A new command marked so needs its arguments here
#[test]
fn every_no_bus_command_stays_off_the_bus() {
    let args: &[(&str, &[&str])] = &[("e200 nexus reg", &["0"])];
    let o = dory(&["commands", "--json"]);
    let j: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    let runs: Vec<String> = j["result"]["commands"].as_array().unwrap().iter().filter(|c| c["no_bus"] == true).map(|c| c["command"].as_str().unwrap().to_string()).collect();
    assert!(runs.len() >= 8 && runs.contains(&"e200 cores".to_string()), "{runs:?}");
    for c in &runs {
        let mut a: Vec<&str> = c.split(' ').collect();
        if let Some((_, x)) = args.iter().find(|(n, _)| n == c) {
            a.extend_from_slice(x);
        }
        for fake in ["e200z7", "e200z7-etpuoff", "e200z7-ncf42"] {
            let o = dory(&[&a[..], &["--fake", fake, "--khz", "1000", "--no-bus"]].concat());
            assert!(!o.stderr.contains("panicked"), "{c} on {fake}: {}", o.stderr);
            assert_eq!(o.code, 0, "{c} on {fake}: {}{}", o.stdout, o.stderr);
        }
    }
    // control: a command marked so that halts would be caught; `profile --halt` on the z7 is refused up front instead
    let h = dory(&["e200", "profile", "--halt", "--samples", "2", "--fake", "e200z7", "--khz", "1000", "--no-bus"]);
    assert!(h.stderr.contains("refused under --no-bus") && !h.stderr.contains("panicked"), "{}", h.stderr);
}

/// G9535: `e200 cores` on a lockstep Core1 with NCF 42 armed: both cores read running, nothing halted; under
/// --no-bus it runs without the CPR words; `--cpu` is refused
#[test]
fn e200z7_cores_reads_both_without_a_halt() {
    let o = dory(&["e200", "cores", "--fake", "e200z7-ncf42", "--khz", "1000", "--json"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    let j: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    let c = j["result"]["cores"].as_array().unwrap();
    assert_eq!(c.len(), 2);
    for k in c {
        assert_eq!(k["halts"], 0, "{k}");
        assert_eq!(k["state"], "running", "{k}");
        assert_eq!(k["fifo"].as_array().unwrap().len(), 8, "{k}");
    }
    assert!(j["result"]["cpr"].is_array(), "{j}");
    let nb = dory(&["e200", "cores", "--fake", "e200z7-ncf42", "--khz", "1000", "--no-bus"]);
    assert_eq!(nb.code, 0, "{}{}", nb.stdout, nb.stderr);
    assert!(nb.stdout.contains("INTC CPR not read"), "{}", nb.stdout);
    assert_eq!(dory(&["e200", "cores", "--cpu", "1", "--fake", "e200z7", "--khz", "1000"]).code, 2);
}

/// G9537: `intc` skips a block whose SIU_HLT1 bit is set, each by its own bit (DSPI_A by DSPIA) and REACM2, which has
/// none, with eTPU_C's (RM §38.1); both in the one "halted" line, neither read (no bus errors)
#[test]
fn e200z7_intc_skips_blocks_halted_by_their_hlt1_bit() {
    let o = dory(&["e200", "intc", "--model", "halt-hw", "--fake", "e200z7-etpuoff", "--khz", "1000"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    let l = o.stdout.lines().find(|l| l.contains("halted by their SIU_HLTn bit")).unwrap_or_else(|| panic!("{}", o.stdout));
    assert!(l.contains("REACM2") && l.contains("DSPI_A"), "{l}");
    assert!(!l.contains("bus errors"), "{l}");
}

/// G9534: the commands with fixed addresses inside run on the strict z7 fake, which panics (exit 101) on an access
/// outside the MPC5777C's map (the SVD's slots, RM Table 4-1's memories): no MPC560xB address on the z7 path
#[test]
fn e200z7_fixed_address_commands_stay_on_the_5777c_map() {
    let cmds: &[&[&str]] = &[
        &["e200", "doctor"], &["e200", "id"], &["e200", "faults"], &["e200", "safety"], &["e200", "stcu"], &["e200", "clocks"],
        &["e200", "intc"], &["e200", "edma"], &["e200", "pmc"], &["e200", "pins", "100"], &["e200", "pins", "follow", "100", "--toggles", "2"],
        &["e200", "safety", "inject", "20"], &["e200", "etpu", "params", "1"], &["e200", "etpu", "params", "1", "--engine", "c"],
        &["e200", "etpu", "break", "0x80c"], &["e200", "count", "--insns"], &["e200", "reset"],
    ];
    for c in cmds {
        let o = dory(&[c, &["--fake", "e200z7", "--khz", "1000"][..]].concat());
        assert!(o.code != 101 && !o.stderr.contains("G9534"), "{c:?}: {}", o.stderr);
    }
}

/// `safety --watch --until-ncf N` (G8870): an NCF that never latches runs the watch out and says so, JSON null; one set
/// from the start is noted (it waits for a clear and a set); without --watch it's refused. The ECC words are in the report
#[test]
fn e200_safety_until_ncf_on_the_fake() {
    let o = dory(&["e200", "safety", "--watch", "--seconds", "0.3", "--interval-ms", "100", "--until-ncf", "5", "--fake", "e200z7", "--khz", "1000", "--json"]);
    assert_eq!(o.code, 0, "{}", o.stdout);
    let j: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    assert!(j["result"]["ncf_latched_s"].is_null(), "{j}");
    let t = dory(&["e200", "safety", "--watch", "--seconds", "0.3", "--interval-ms", "100", "--until-ncf", "42", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("(NCF 42 is set already: --until-ncf waits for it to be cleared and set again)"), "{}", t.stdout);
    assert!(t.stdout.contains("NCF 42 didn't latch"), "{}", t.stdout);
    assert!(t.stdout.contains("FLEXCAN_A MECR 0x800c0080  ERRSR 0x00000000"), "{}", t.stdout);
    assert!(t.stdout.contains("ETPU_C   MECR 0x00000000  MESR 0x00000000"), "{}", t.stdout);
    let bad = dory(&["e200", "safety", "--until-ncf", "5", "--fake", "e200z7", "--khz", "1000"]);
    assert_eq!(bad.code, 2, "{}", bad.stdout);
    let bad = dory(&["e200", "safety", "--watch", "--until-ncf", "64", "--fake", "e200z7", "--khz", "1000"]);
    assert_eq!(bad.code, 2, "{}", bad.stdout);
}

/// `safety --timeline` on the fake (G8873): a count of samples, STM counts beside each, the OPs only with --ops,
/// and the options that only make sense with it refused without it
#[test]
fn e200_safety_timeline_on_the_fake() {
    let o = dory(&["e200", "safety", "--timeline", "--count", "20", "--fake", "e200z7", "--khz", "1000", "--json"]);
    assert_eq!(o.code, 0, "{}", o.stdout);
    let j: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    let r = &j["result"];
    assert_eq!(r["sample_count"], 20, "{j}");
    assert_eq!(r["first"]["ncf_s"][1], "0x00000c00", "{j}");
    assert!(r["first"]["stat"].is_null(), "{j}");
    let t = dory(&["e200", "safety", "--timeline", "--count", "5", "--ops", "--cmu", "--until-ncf", "42", "--fake", "e200z7", "--khz", "1000"]);
    assert_eq!(t.code, 0, "{}", t.stdout);
    assert!(t.stdout.contains("STAT and XTMR (OP10, OP3, OP17 to FCCU_CTRL)"), "{}", t.stdout);
    assert!(t.stdout.contains("(NCF 42 is set already"), "{}", t.stdout);
    assert!(t.stdout.contains("NCF 42 didn't latch"), "{}", t.stdout);
    assert!(t.stdout.contains("5 samples in "), "{}", t.stdout);
    for bad in [&["--ops"][..], &["--count", "3"], &["--timeline", "--watch"]] {
        let mut a = vec!["e200", "safety"];
        a.extend_from_slice(bad);
        a.extend_from_slice(&["--fake", "e200z7", "--khz", "1000"]);
        assert_eq!(dory(&a).code, 2, "{bad:?}");
    }
}

/// `e200 results PROBE` on the fake (G8874): the slots named from the probe's lines, a block with no magic said so,
/// unnamed zero slots counted rather than listed, and a source with no slot lines refused
#[test]
fn e200_results_on_the_fake() {
    let d = std::env::temp_dir().join(format!("dory-results-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("p999.s");
    std::fs::write(&p, "#@slots 12
#@ 0 | ran to the end | v == 0x999 |
#@ 3 | the count | v > 0 |
#@ * | all | True |
").unwrap();
    let ps = p.to_str().unwrap();
    // the fake's SRAM reads ECC errors until written (as the part's), so its flash stands in for the block
    let o = dory(&["e200", "results", ps, "--at", "0x00800000", "--count", "3", "--every", "0", "--fake", "e200z7", "--khz", "1000", "--json"]);
    assert_eq!(o.code, 0, "{}", o.stdout);
    let j: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    let r = &j["result"];
    assert_eq!(r["magic"], false, "{j}");
    assert_eq!(r["slots"].as_array().unwrap().len(), 12, "{j}");
    assert_eq!(r["slots"][3]["name"], "the count", "{j}");
    assert_eq!(r["reads"], 3, "{j}");
    let t = dory(&["e200", "results", ps, "--at", "0x00800000", "--fake", "e200z7", "--khz", "1000"]);
    assert!(t.stdout.contains("no magic (0xffffffff)"), "{}", t.stdout);
    assert!(t.stdout.contains("0xffffffff  4294967295  ran to the end"), "{}", t.stdout);
    let e = dory(&["e200", "results", ps, "--fake", "e200z7", "--khz", "1000"]);
    assert!(e.stderr.contains("not written since power-up"), "{}", e.stderr);
    let q = d.join("plain.s");
    std::fs::write(&q, "  e_li r3, 0
").unwrap();
    assert_eq!(dory(&["e200", "results", q.to_str().unwrap(), "--fake", "e200z7", "--khz", "1000"]).code, 2);
    let _ = std::fs::remove_dir_all(&d);
}

/// `e200 gdbserver --cpu 1` with Core1 held in reset: it listens anyway, gdb's qSupported gets the reason as an error
/// reply (gdb prints it) and '?' says nothing runs (gdb gives up), then it fails with the same reason (G8066)
#[test]
fn e200_gdbserver_cpu1_in_reset_tells_gdb_why() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::Stdio;
    let mut child = Command::new(DORY)
        .args(["e200", "gdbserver", "--cpu", "1", "--port", "0", "--wait-s", "20", "--fake", "e200z7-c1reset", "--khz", "1000", "--json"])
        .current_dir(fixtures())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut err = BufReader::new(child.stderr.take().unwrap());
    let mut line = String::new();
    let port: u16 = loop {
        line.clear();
        assert!(err.read_line(&mut line).unwrap() > 0, "dory ended before it listened");
        if let Some(p) = line.split("127.0.0.1:").nth(1) {
            break p.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap();
        }
    };
    assert!(line.contains("refusing: Core1 is held in reset"), "{line}");
    let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut ask = |body: &str| -> String {
        let sum = body.bytes().fold(0u8, |a, b| a.wrapping_add(b));
        write!(c, "${body}#{sum:02x}").unwrap();
        let mut b = [0u8; 1];
        c.read_exact(&mut b).unwrap();
        assert_eq!(b[0], b'+', "{body}: not acked");
        let mut r = Vec::new();
        loop {
            c.read_exact(&mut b).unwrap();
            if b[0] == b'$' {
                break;
            }
        }
        loop {
            c.read_exact(&mut b).unwrap();
            if b[0] == b'#' {
                break;
            }
            r.push(b[0]);
        }
        let mut cs = [0u8; 2];
        c.read_exact(&mut cs).unwrap();
        c.write_all(b"+").unwrap();
        String::from_utf8(r).unwrap()
    };
    let r = ask("qSupported:multiprocess+");
    assert!(r.starts_with("E.Core1 is held in reset"), "{r}");
    assert_eq!(ask("?"), "W00");
    assert_eq!(ask("D"), "OK");
    let mut out = String::new();
    child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    assert!(!child.wait().unwrap().success(), "{out}");
    assert!(out.contains("Core1 is held in reset") && out.contains("\"peer\""), "{out}");
}

/// `e200 gdbserver` with Core1 running: Core0 is thread 1 with everything, Core1 thread 2 read-only (as --cpu 1).
/// Core0 halts, steps, takes writes and a breakpoint; on thread 2 the pc comes from the PC FIFO, memory over Nexus,
/// and a step or write is refused; a continue runs Core0 alone; Core1 is never halted (no DEBUG in its OSR)
#[test]
fn e200_gdbserver_core0_full_core1_read_only() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::Stdio;
    let mut child = Command::new(DORY)
        .args(["e200", "gdbserver", "--port", "0", "--fake", "e200z7", "--khz", "1000", "--json"])
        .current_dir(fixtures())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut err = BufReader::new(child.stderr.take().unwrap());
    let mut line = String::new();
    let port: u16 = loop {
        line.clear();
        assert!(err.read_line(&mut line).unwrap() > 0, "dory ended before it listened");
        if let Some(p) = line.split("127.0.0.1:").nth(1) {
            break p.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap();
        }
    };
    assert!(line.contains("Core0 as thread 1, Core1 read-only as thread 2"), "{line}");
    let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut ask = |body: &str| -> String {
        let sum = body.bytes().fold(0u8, |a, b| a.wrapping_add(b));
        write!(c, "${body}#{sum:02x}").unwrap();
        let mut b = [0u8; 1];
        c.read_exact(&mut b).unwrap();
        assert_eq!(b[0], b'+', "{body}: not acked");
        let mut r = Vec::new();
        loop {
            c.read_exact(&mut b).unwrap();
            if b[0] == b'$' {
                break;
            }
        }
        loop {
            c.read_exact(&mut b).unwrap();
            if b[0] == b'#' {
                break;
            }
            r.push(b[0]);
        }
        let mut cs = [0u8; 2];
        c.read_exact(&mut cs).unwrap();
        c.write_all(b"+").unwrap();
        String::from_utf8(r).unwrap()
    };
    assert_eq!(ask("qfThreadInfo"), "m1,2");
    assert_eq!(String::from_utf8(unhex_t(&ask("qThreadExtraInfo,1"))).unwrap(), "Core0");
    assert_eq!(String::from_utf8(unhex_t(&ask("qThreadExtraInfo,2"))).unwrap(), "Core1, read-only");
    assert_eq!(ask("?"), "T05thread:1;");
    // thread 1: Core0, halted, everything there and writable
    let g0 = ask("g");
    assert_eq!(g0.len(), 38 * 8, "{g0}");
    assert!(!g0.contains('x'), "{g0}");
    assert_eq!(ask("P5=12345678"), "OK");
    assert_eq!(ask("p5"), "12345678");
    assert_eq!(ask("M40000100,8:0102030405060708"), "OK");
    assert_eq!(ask("m40000100,8"), "0102030405060708");
    // thread 2: Core1, the pc only, memory over its Nexus, nothing changed or stopped
    assert_eq!(ask("Hg2"), "OK");
    let g1 = ask("g");
    assert_eq!(&g1[..8], "xxxxxxxx", "r0 should be unavailable: {g1}");
    assert!(!g1[32 * 8..33 * 8].contains('x'), "the pc should be there: {g1}");
    let m = ask("m40010800,8");
    assert_eq!(m.len(), 16, "{m}");
    for p in ["P5=12345678", "M40000100,4:01020304"] {
        let r = ask(p);
        assert!(r.starts_with("E.") && r.contains("read-only"), "{p}: {r}");
    }
    assert_eq!(ask("Hc2"), "OK");
    let r = ask("s");
    assert!(r.starts_with("E.") && r.contains("read-only"), "s on thread 2: {r}");
    // a breakpoint goes on Core0 alone
    assert_eq!(ask("Hg1"), "OK");
    assert_eq!(ask("Hc1"), "OK");
    assert_eq!(ask("Z0,40000200,4"), "OK");
    assert_eq!(ask("z0,40000200,4"), "OK");
    assert_eq!(ask("s"), "T05thread:1;");
    let st = String::from_utf8(unhex_t(&ask("qRcmd,737461747573"))).unwrap();
    assert!(st.contains("core 0: OSR") && st.contains("core 1: OSR") && st.contains("read-only"), "{st}");
    let c1 = st.lines().find(|l| l.starts_with("core 1")).unwrap();
    assert!(!c1.contains("DEBUG"), "{st}");
    assert!(st.contains("breakpoints (IAC, on Core0)"), "{st}");
    // watchpoints on Core0's DACs: a loop at 0x4000_0300 that loads, then stores, the word at 0x4000_0400
    assert_eq!(ask("M40000300,10:50e6000054a6000079fffff800000000"), "OK");
    assert_eq!(ask("M40000400,8:0000000000000000"), "OK");
    assert_eq!(ask("P5=12345678"), "OK");
    assert_eq!(ask("P6=40000400"), "OK");
    assert_eq!(ask("P40=40000300"), "OK");
    assert_eq!(ask("Z2,40000400,4"), "OK");
    let st = String::from_utf8(unhex_t(&ask("qRcmd,737461747573"))).unwrap();
    assert!(st.contains("watchpoints (DAC, on Core0): 0x40000400 write"), "{st}");
    assert_eq!(ask("c"), "T05watch:40000400;thread:1;");
    assert_eq!(ask("m40000400,4"), "12345678");
    assert_eq!(ask("z2,40000400,4"), "OK");
    assert_eq!(ask("Z3,40000400,4"), "OK");
    assert_eq!(ask("c"), "T05rwatch:40000400;thread:1;");
    assert_eq!(ask("z3,40000400,4"), "OK");
    assert_eq!(ask("Z4,40000400,4"), "OK");
    assert_eq!(ask("c"), "T05awatch:40000400;thread:1;");
    assert_eq!(ask("z4,40000400,4"), "OK");
    // wider than a word: both DACs as a range, reported at its low end; nothing else beside it
    assert_eq!(ask("Z2,400003fc,8"), "OK");
    let st = String::from_utf8(unhex_t(&ask("qRcmd,737461747573"))).unwrap();
    assert!(st.contains("0x400003fc-0x40000404 write (range, both DACs)"), "{st}");
    assert!(ask("Z2,40000500,4").starts_with("E."), "a range has both DACs");
    assert!(ask("Z3,40000500,10").starts_with("E."), "one range only");
    assert_eq!(ask("c"), "T05watch:400003fc;thread:1;");
    assert_eq!(ask("z2,400003fc,8"), "OK");
    // a word that crosses a word boundary is a range too
    assert_eq!(ask("Z3,400003fe,4"), "OK");
    assert_eq!(ask("c"), "T05rwatch:400003fe;thread:1;");
    assert_eq!(ask("z3,400003fe,4"), "OK");
    assert_eq!(ask("Z4,40000400,4"), "OK");
    // two DACs: a third watchpoint is refused
    assert_eq!(ask("Z2,40000500,4"), "OK");
    assert!(ask("Z2,40000600,4").starts_with("E."));
    assert_eq!(ask("z2,40000500,4"), "OK");
    assert_eq!(ask("D"), "OK");
    let mut out = String::new();
    child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    assert!(child.wait().unwrap().success(), "{out}");
    assert!(out.contains("\"core1\":\"read-only\""), "{out}");
}

/// `e200 gdbserver --cpu 1`: Core1 read-only. gdb gets memory and the pc (the rest 'x', unavailable); a continue, a
/// step, a breakpoint, a write and a register write are refused, and the core is never halted (OSR without DEBUG at
/// the end)
#[test]
fn e200_gdbserver_core1_read_only() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::Stdio;
    let mut child = Command::new(DORY)
        .args(["e200", "gdbserver", "--cpu", "1", "--port", "0", "--fake", "e200z7", "--khz", "1000", "--json"])
        .current_dir(fixtures())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut err = BufReader::new(child.stderr.take().unwrap());
    let mut line = String::new();
    let port: u16 = loop {
        line.clear();
        assert!(err.read_line(&mut line).unwrap() > 0, "dory ended before it listened");
        if let Some(p) = line.split("127.0.0.1:").nth(1) {
            break p.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap();
        }
    };
    assert!(line.contains("Core1 read-only"), "{line}");
    let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut ask = |body: &str| -> String {
        let sum = body.bytes().fold(0u8, |a, b| a.wrapping_add(b));
        write!(c, "${body}#{sum:02x}").unwrap();
        let mut b = [0u8; 1];
        c.read_exact(&mut b).unwrap();
        assert_eq!(b[0], b'+', "{body}: not acked");
        let mut r = Vec::new();
        loop {
            c.read_exact(&mut b).unwrap();
            if b[0] == b'$' {
                break;
            }
        }
        loop {
            c.read_exact(&mut b).unwrap();
            if b[0] == b'#' {
                break;
            }
            r.push(b[0]);
        }
        let mut cs = [0u8; 2];
        c.read_exact(&mut cs).unwrap();
        c.write_all(b"+").unwrap();
        String::from_utf8(r).unwrap()
    };
    assert_eq!(ask("qfThreadInfo"), "m1");
    assert_eq!(String::from_utf8(unhex_t(&ask("qThreadExtraInfo,1"))).unwrap(), "Core1, read-only");
    assert_eq!(ask("?"), "T05thread:1;");
    let g = ask("g");
    assert_eq!(g.len(), 38 * 8, "{g}");
    assert_eq!(&g[..8], "xxxxxxxx", "r0 should be unavailable: {g}");
    assert!(!g[32 * 8..33 * 8].contains('x'), "the pc should be there: {g}");
    assert_eq!(ask("p3"), "xxxxxxxx");
    // Core1's loop in the fake (fake_e200.rs): two `e_b .` words from 0x4001_0800, read over Nexus
    let m = ask("m40010800,8");
    assert_eq!(m.len(), 16, "{m}");
    assert!(!m.starts_with('E'), "{m}");
    for p in ["c", "s", "Z0,40010800,4", "M40000100,4:01020304", "P5=12345678"] {
        let r = ask(p);
        assert!(r.starts_with("E.") && r.contains("read-only"), "{p}: {r}");
    }
    let st = String::from_utf8(unhex_t(&ask("qRcmd,737461747573"))).unwrap();
    assert!(st.contains("core 1: OSR") && !st.contains("DEBUG"), "{st}");
    assert_eq!(ask("D"), "OK");
    let mut out = String::new();
    child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    assert!(child.wait().unwrap().success(), "{out}");
    assert!(out.contains("\"read_only\":true"), "{out}");
}

/// The DEVB's stock image leaves Core1 held in reset (OSR 0x241): it can't be halted, so the gdbserver serves Core0
/// alone, and `load` still reaches the flash
#[test]
fn e200_gdbserver_with_core1_in_reset() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::Stdio;
    let mut child = Command::new(DORY)
        .args(["e200", "gdbserver", "--port", "0", "--fake", "e200z7-c1reset", "--khz", "1000", "--json"])
        .current_dir(fixtures())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut err = BufReader::new(child.stderr.take().unwrap());
    let mut line = String::new();
    let port: u16 = loop {
        line.clear();
        assert!(err.read_line(&mut line).unwrap() > 0, "dory ended before it listened");
        if let Some(p) = line.split("127.0.0.1:").nth(1) {
            break p.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap();
        }
    };
    assert!(line.contains("1 core "), "{line}");
    let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut ask = |body: &str| -> String {
        let sum = body.bytes().fold(0u8, |a, b| a.wrapping_add(b));
        write!(c, "${body}#{sum:02x}").unwrap();
        let mut b = [0u8; 1];
        c.read_exact(&mut b).unwrap();
        assert_eq!(b[0], b'+', "{body}: not acked");
        let mut r = Vec::new();
        loop {
            c.read_exact(&mut b).unwrap();
            if b[0] == b'$' {
                break;
            }
        }
        loop {
            c.read_exact(&mut b).unwrap();
            if b[0] == b'#' {
                break;
            }
            r.push(b[0]);
        }
        let mut cs = [0u8; 2];
        c.read_exact(&mut cs).unwrap();
        c.write_all(b"+").unwrap();
        String::from_utf8(r).unwrap()
    };
    assert!(ask("qSupported:multiprocess+").contains("qXfer:memory-map:read+"));
    assert_eq!(ask("qfThreadInfo"), "m1");
    assert_eq!(ask("?"), "T05thread:1;");
    assert_eq!(ask("g").len(), 38 * 8);
    assert_eq!(ask("vFlashErase:800000,40000"), "OK");
    assert_eq!(ask("vFlashWrite:801000:"), "OK");
    assert_eq!(ask("vFlashDone"), "OK");
    assert_eq!(ask("m801000,8"), "0102030405060708");
    assert_eq!(ask("D"), "OK");
    let mut out = String::new();
    child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    assert!(child.wait().unwrap().success(), "{out}");
    assert!(out.contains("\"cores\":1") && out.contains("\"core1\":\"held in reset\""), "{out}");
    assert!(out.contains("\"flashed\":["), "{out}");
}

/// gdb on a core too slow for stuffed instructions (the e200z7-sick fake): a register read fails, `monitor reset
/// halt` gets it back (the pin reset, at the start clock), and then the registers read
#[test]
fn e200_gdbserver_monitor_reset_halt_on_a_sick_core() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::Stdio;
    let mut child = Command::new(DORY)
        .args(["e200", "gdbserver", "--port", "0", "--fake", "e200z7-sick", "--json"])
        .current_dir(fixtures())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut err = BufReader::new(child.stderr.take().unwrap());
    let mut line = String::new();
    let port: u16 = loop {
        line.clear();
        assert!(err.read_line(&mut line).unwrap() > 0, "dory ended before it listened");
        if let Some(p) = line.split("127.0.0.1:").nth(1) {
            break p.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap();
        }
    };
    let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut ask = |body: &str| -> String {
        let sum = body.bytes().fold(0u8, |a, b| a.wrapping_add(b));
        write!(c, "${body}#{sum:02x}").unwrap();
        let mut b = [0u8; 1];
        c.read_exact(&mut b).unwrap();
        assert_eq!(b[0], b'+', "{body}: not acked");
        let mut r = Vec::new();
        loop {
            c.read_exact(&mut b).unwrap();
            if b[0] == b'$' {
                break;
            }
        }
        loop {
            c.read_exact(&mut b).unwrap();
            if b[0] == b'#' {
                break;
            }
            r.push(b[0]);
        }
        let mut cs = [0u8; 2];
        c.read_exact(&mut cs).unwrap();
        c.write_all(b"+").unwrap();
        String::from_utf8(r).unwrap()
    };
    assert!(ask("qSupported:multiprocess+").contains("qXfer:memory-map:read+"));
    assert!(ask("g").starts_with('E'), "the sick fake's registers read before the reset");
    let hexed = |t: &str| t.bytes().map(|b| format!("{b:02x}")).collect::<String>();
    let r = ask(&format!("qRcmd,{}", hexed("reset halt")));
    assert!(!r.starts_with('E'), "monitor reset halt: {r}");
    assert!(String::from_utf8(unhex_t(&r)).unwrap().contains("reset into debug"));
    let g = ask("g");
    assert_eq!(g.len(), 38 * 8, "{g}");
    assert_eq!(ask("D"), "OK");
    let mut out = String::new();
    child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    assert!(child.wait().unwrap().success(), "{out}");
}

/// `e200 dis` on the fake's Core1 loop (two `e_b .` at 0x4001_0800): VLE by objdump. Skipped where there's no
/// powerpc objdump (the golden table can't hold it: the text is binutils')
#[test]
fn e200_dis_vle_by_objdump() {
    if dory_probe::vle_dis::find(None).is_none() {
        eprintln!("no powerpc objdump: skipped");
        return;
    }
    let out = Command::new(DORY).args(["e200", "dis", "0x40010800", "--count", "2", "--fake", "e200z7", "--khz", "1000", "--json"]).current_dir(fixtures()).output().unwrap();
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{s}");
    let v: serde_json::Value = serde_json::from_str(&s).unwrap();
    let i = v["result"]["insns"].as_array().unwrap();
    assert_eq!(i.len(), 2, "{s}");
    assert_eq!(i[0]["addr"], "0x40010800");
    assert_eq!(i[0]["at"], true);
    assert!(i[0]["text"].as_str().unwrap().starts_with("e_b"), "{s}");
}

/// MP25 (G8765): an image whose MPU table refuses the clock registers (dulse's devb_crc, W9341). `status` and `reset`
/// don't check the clock, so no warning; a command that does goes on at 1000 kHz and names the refused read, not a
/// slow core. Control: the same command on the plain z7 checks cleanly, with no warning
#[test]
fn an_mpu_that_refuses_the_clock_check() {
    let run = |fake: &str, a: &[&str]| {
        let out = Command::new(DORY).args(a).args(["--fake", fake, "--json"]).current_dir(fixtures()).output().unwrap();
        let s = String::from_utf8_lossy(&out.stdout).to_string();
        (out.status.success(), serde_json::from_str::<serde_json::Value>(&s).unwrap_or(serde_json::Value::Null), s)
    };
    let warned = |v: &serde_json::Value| v["warnings"].as_array().map(|w| w.iter().filter_map(|x| x.as_str()).filter(|x| x.starts_with("TCK check failed")).map(String::from).collect::<Vec<_>>()).unwrap_or_default();
    for a in [&["e200", "status"][..], &["e200", "reset"][..]] {
        let (ok, v, s) = run("e200z7-mpu", a);
        assert!(ok, "{s}");
        assert!(warned(&v).is_empty(), "{a:?}: {s}");
    }
    let (ok, v, s) = run("e200z7-mpu", &["e200", "nexus", "read", "0xC3F800B4", "4"]);
    assert!(ok, "{s}");
    let w = warned(&v);
    assert!(w.len() == 1 && w[0].contains("bus error") && w[0].contains("MPU table") && !w[0].contains("slow clock"), "{s}");
    assert_eq!(v["result"]["tck"]["khz"], 1000, "{s}");
    let (ok, v, s) = run("e200z7", &["e200", "nexus", "read", "0xC3F800B4", "4"]);
    assert!(ok && warned(&v).is_empty(), "{s}");
}

/// The audit under an MPU table that refuses the debugger its blocks (AU25: 68-195 of 896 words) says the MPU is the
/// likely reason and how a Dulse image grants the read (G8771); the control, the plain z7, reads its words and doesn't
#[test]
fn the_audit_names_an_mpu_that_hides_the_registers() {
    let run = |fake: &str| {
        let out = Command::new(DORY).args(["e200", "audit", "--model", "audit-hw", "--khz", "1000", "--fake", fake, "--json"]).current_dir(fixtures()).output().unwrap();
        let s = String::from_utf8_lossy(&out.stdout).to_string();
        (out.status.success(), serde_json::from_str::<serde_json::Value>(&s).unwrap_or(serde_json::Value::Null), s)
    };
    let (ok, v, s) = run("e200z7-mpu-all");
    assert!(ok, "{s}");
    assert_eq!(v["result"]["likely_mpu"], true, "{s}");
    assert_eq!(v["result"]["audit"]["words_read"], 0, "{s}");
    let out = Command::new(DORY).args(["e200", "audit", "--model", "audit-hw", "--khz", "1000", "--fake", "e200z7-mpu-all"]).current_dir(fixtures()).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("mpu = \"audit\""), "{}", String::from_utf8_lossy(&out.stdout));
    let (ok, v, s) = run("e200z7");
    assert!(ok, "{s}");
    assert_eq!(v["result"]["likely_mpu"], false, "{s}");
    assert!(v["result"]["audit"]["words_read"].as_u64().unwrap() > 0, "{s}");
}

/// A core on a clock too slow for stuffed instructions (H's P159 left SIU_SYSDIV /16, overnight 2026-12-06): with no
/// --khz, `status` and `reset --halt` don't run the TCK check and get through, and a command that does check goes on
/// at the start clock with a warning rather than failing on the check
#[test]
fn a_sick_core_still_resets() {
    let run = |a: &[&str]| {
        let out = Command::new(DORY).args(a).args(["--fake", "e200z7-sick", "--json"]).current_dir(fixtures()).output().unwrap();
        let s = String::from_utf8_lossy(&out.stdout).to_string();
        (out.status.success(), serde_json::from_str::<serde_json::Value>(&s).unwrap_or(serde_json::Value::Null), s)
    };
    let (ok, v, s) = run(&["e200", "status"]);
    assert!(ok, "{s}");
    assert_eq!(v["result"]["halted"], true, "{s}");
    assert_eq!(v["tck_khz"], 1000, "{s}");
    let (ok, v, s) = run(&["e200", "reset", "--halt"]);
    assert!(ok, "{s}");
    assert_eq!(v["result"]["bam_mmu"], true, "{s}");
    let (_, v, s) = run(&["e200", "regs"]);
    let w = v["warnings"].as_array().unwrap();
    assert!(w.iter().any(|x| x.as_str().unwrap_or("").starts_with("TCK check failed")), "{s}");
    assert_eq!(v["result"]["tck"]["source"], "start clock: the check failed", "{s}");
}
