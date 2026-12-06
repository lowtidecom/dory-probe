//! VLE disassembly by binutils: gdb 17 won't take powerpc:vle, and objdump only decodes VLE in a section with
//! the VLE flag (raw `-b binary -M vle` gives Book E), so the bytes read off the target go into a tiny ELF whose
//! .text has SHF_PPC_VLE, and `powerpc-*-objdump -d` reads that.

use std::process::Command;

/// SHF_PPC_VLE: the section holds VLE code (binutils include/elf/ppc.h)
const SHF_PPC_VLE: u32 = 0x1000_0000;

/// One disassembled instruction
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Insn {
    pub addr: u32,
    pub bytes: Vec<u8>,
    pub text: String,
}

/// A big-endian ELF32 (EM_PPC) holding `bytes` at `addr` as .text: VLE flagged unless `booke`
pub fn elf(addr: u32, bytes: &[u8], booke: bool) -> Vec<u8> {
    let shstr = b"\0.text\0.shstrtab\0";
    let text_off = 52u32;
    let str_off = text_off + bytes.len() as u32;
    let sh_off = (str_off + shstr.len() as u32 + 3) & !3;
    let mut e = Vec::new();
    let w16 = |e: &mut Vec<u8>, v: u16| e.extend_from_slice(&v.to_be_bytes());
    let w32 = |e: &mut Vec<u8>, v: u32| e.extend_from_slice(&v.to_be_bytes());
    e.extend_from_slice(&[0x7F, b'E', b'L', b'F', 1, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    w16(&mut e, 2); // ET_EXEC
    w16(&mut e, 20); // EM_PPC
    w32(&mut e, 1);
    w32(&mut e, addr);
    w32(&mut e, 0); // no program headers: objdump -d goes by section
    w32(&mut e, sh_off);
    w32(&mut e, 0);
    w16(&mut e, 52);
    w16(&mut e, 0);
    w16(&mut e, 0);
    w16(&mut e, 40);
    w16(&mut e, 3);
    w16(&mut e, 2);
    e.extend_from_slice(bytes);
    e.extend_from_slice(shstr);
    e.resize(sh_off as usize, 0);
    // null, .text, .shstrtab
    e.extend_from_slice(&[0; 40]);
    for (name, ty, flags, a, off, size, align) in [
        (1u32, 1u32, 0x6 | if booke { 0 } else { SHF_PPC_VLE }, addr, text_off, bytes.len() as u32, 2u32),
        (7, 3, 0, 0, str_off, shstr.len() as u32, 1),
    ] {
        for v in [name, ty, flags, a, off, size, 0, 0, align, 0] {
            w32(&mut e, v);
        }
    }
    e
}

/// objdump's `-d` lines (`  800008:\t7c 00 01 46 \twrteei  0`) as instructions
pub fn parse(out: &str) -> Vec<Insn> {
    let mut v = vec![];
    for l in out.lines() {
        let Some((a, rest)) = l.trim_start().split_once(":\t") else { continue };
        let Ok(addr) = u32::from_str_radix(a, 16) else { continue };
        let (hexs, text) = rest.split_once('\t').unwrap_or((rest, ""));
        let bytes: Vec<u8> = hexs.split_whitespace().filter_map(|b| u8::from_str_radix(b, 16).ok()).collect();
        if bytes.is_empty() {
            continue;
        }
        v.push(Insn { addr, bytes, text: text.split_whitespace().collect::<Vec<_>>().join(" ") });
    }
    v
}

/// The objdump to use: `given` (--objdump), then DORY_OBJDUMP, then a powerpc objdump on PATH, then (Windows)
/// WSL's. The words before the file name.
pub fn find(given: Option<&str>) -> Option<Vec<String>> {
    if let Some(g) = given.map(str::to_string).or_else(|| std::env::var("DORY_OBJDUMP").ok()) {
        return Some(vec![g]);
    }
    let names = ["powerpc-linux-gnu-objdump", "powerpc-eabivle-objdump", "powerpc-elf-objdump", "powerpc-eabi-objdump"];
    for n in names {
        if Command::new(n).arg("--version").output().is_ok_and(|o| o.status.success()) {
            return Some(vec![n.to_string()]);
        }
    }
    if cfg!(windows) {
        for n in names {
            if Command::new("wsl").args(["-e", n, "--version"]).output().is_ok_and(|o| o.status.success()) {
                return Some(vec!["wsl".into(), "-e".into(), n.to_string()]);
            }
        }
    }
    None
}

/// A Windows path as WSL sees it (C:\x\y --> /mnt/c/x/y)
fn wsl_path(p: &std::path::Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    match s.split_once(":/") {
        Some((d, rest)) if d.len() == 1 => format!("/mnt/{}/{rest}", d.to_ascii_lowercase()),
        _ => s,
    }
}

/// Disassemble `bytes` at `addr` with `cmd` (from `find`)
pub fn run(cmd: &[String], addr: u32, bytes: &[u8], booke: bool) -> Result<Vec<Insn>, String> {
    let f = crate::vfs::temp_dir().join(format!("dory-dis-{}-{addr:08x}.elf", crate::vfs::process_id()));
    std::fs::write(&f, elf(addr, bytes, booke)).map_err(|e| format!("{}: {e}", f.display()))?;
    let path = if cmd.first().is_some_and(|c| c == "wsl") { wsl_path(&f) } else { f.to_string_lossy().into_owned() };
    let out = Command::new(&cmd[0]).args(&cmd[1..]).args(["-d", "-z", &path]).output();
    let _ = std::fs::remove_file(&f);
    let out = out.map_err(|e| format!("{}: {e}", cmd.join(" ")))?;
    if !out.status.success() {
        return Err(format!("{} -d: {}", cmd.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(parse(&String::from_utf8_lossy(&out.stdout)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elf_has_a_vle_text_section() {
        let e = elf(0x80_0008, &[0x7C, 0, 1, 0x46, 0x73, 0xE0, 0, 0], false);
        assert_eq!(&e[..6], &[0x7F, b'E', b'L', b'F', 1, 2]);
        assert_eq!(u16::from_be_bytes([e[18], e[19]]), 20);
        let sh = u32::from_be_bytes([e[32], e[33], e[34], e[35]]) as usize;
        let text = &e[sh + 40..sh + 80];
        let flags = u32::from_be_bytes([text[8], text[9], text[10], text[11]]);
        assert_eq!(flags, 0x1000_0006);
        assert_eq!(u32::from_be_bytes([text[12], text[13], text[14], text[15]]), 0x80_0008);
        assert_eq!(&e[52..60], &[0x7C, 0, 1, 0x46, 0x73, 0xE0, 0, 0]);
        let b = elf(0, &[0; 4], true);
        let sh = u32::from_be_bytes([b[32], b[33], b[34], b[35]]) as usize;
        assert_eq!(u32::from_be_bytes([b[sh + 48], b[sh + 49], b[sh + 50], b[sh + 51]]), 6);
    }

    #[test]
    fn objdump_lines() {
        let out = "\nx.elf:     file format elf32-powerpc\n\nDisassembly of section .text:\n\n00800008 <.text>:\n  800008:\t7c 00 01 46 \twrteei  0\n  80000c:\t73 e0 00 00 \te_li    r31,0\n  800010:\t44 00       \tse_sc\n";
        let v = parse(out);
        assert_eq!(v.len(), 3);
        assert_eq!(v[0], Insn { addr: 0x80_0008, bytes: vec![0x7C, 0, 1, 0x46], text: "wrteei 0".into() });
        assert_eq!(v[1].text, "e_li r31,0");
        assert_eq!(v[2].bytes, vec![0x44, 0]);
    }

    #[test]
    fn wsl_paths() {
        assert_eq!(wsl_path(std::path::Path::new("C:\\Users\\x\\a.elf")), "/mnt/c/Users/x/a.elf");
    }
}
