//! `dory pins find` (the search is pins_find.rs)

use crate::cli::{Ctx, Fail};
use dory_probe::pins_find::{self, Live};

pub fn find(ctx: &mut Ctx) -> Result<(), Fail> {
    let pins = pins_find::parse_pins(ctx.req("--pins")).map_err(Fail::usage)?;
    let khz = ctx.num_or("--khz", 1000).clamp(100, 10_000);
    let jtag = !ctx.flag("--swd-only");
    let mut d = ctx.bench.link()?;
    let mut dap = ctx.bench.dap()?;
    // no-ACKs are what most tries get: the wire-error step-down stays off
    dap.wire_retry = false;
    let _ = dap.disconnect();
    ctx.put("pins", &pins);
    ctx.put("khz", khz);

    // what holds each pin first (pulled up, released, read; then down): an unpowered target holds nothing
    let states = dory_probe::doctor::pin_states(&mut *d, &pins)?;
    ctx.say("pins, each pulled up then down by Dory and released:");
    for (p, st) in &states {
        ctx.say(format!("  GP{p:<2} {}", st.words()));
    }
    ctx.put("survey", states.iter().map(|(p, s)| serde_json::json!({"gp": p, "state": format!("{s:?}")})).collect::<Vec<_>>());
    if states.iter().all(|(_, s)| *s == dory_probe::doctor::PinState::Floating) {
        ctx.warn("nothing holds any listed pin: is the target powered, and GND joined to the Pico's?");
    }

    let n = pins.len() as u32;
    ctx.say(format!(
        "SWD at {khz} kHz on {} pairs{}",
        n * (n - 1),
        if jtag && n >= 4 { format!(", then JTAG on {} TCK/TMS/TDO triples", n * (n - 1) * (n - 2)) } else { String::new() }
    ));
    let t0 = dory_probe::clock::Instant::now();
    let json = ctx.json;
    let f = pins_find::find(&mut Live { d: &mut *d, dap: &mut dap }, &pins, khz * 1000, jtag, &mut |l| {
        if !json {
            crate::cli::emit(false, &format!("  {l}"));
        }
    });
    // the probe's own pins, whatever happened (doctor once forgot)
    let f = f?;
    let secs = t0.elapsed().as_secs_f64();

    if f.swd.is_empty() {
        ctx.say("SWD: nothing answered on any pair");
    }
    for h in &f.swd {
        let line = format!("SWD: SWCLK on GP{}, SWDIO on GP{} (DPIDR {:#010x}){}", h.swclk, h.swdio, h.dpidr, if h.confirmed { "" } else { ", not confirmed" });
        ctx.say(&line);
        ctx.findings.push(line);
    }
    if jtag && n < 4 {
        ctx.say("JTAG: skipped, it needs four pins");
    } else if jtag && f.jtag.is_empty() {
        ctx.say("JTAG: no IDCODE on any triple");
    }
    for h in &f.jtag {
        let line = match h.tdi {
            Some(t) => format!("JTAG: TCK on GP{}, TMS on GP{}, TDI on GP{t}, TDO on GP{} (IDCODE {:#010x}, {} TAP(s))", h.tck, h.tms, h.tdo, h.idcode, h.taps.len()),
            None => format!("JTAG: TCK on GP{}, TMS on GP{}, TDO on GP{} (IDCODE {:#010x}); TDI is on none of the listed pins", h.tck, h.tms, h.tdo, h.idcode),
        };
        ctx.say(&line);
        ctx.findings.push(line);
    }
    ctx.note(format!("{} SWD and {} JTAG tries in {secs:.1} s; the listed pins are inputs with no pulls again, Dory's map 2,3,6,7 back", f.swd_tries, f.jtag_tries));
    if let Some(h) = f.swd.iter().find(|h| h.confirmed) {
        if (h.swclk, h.swdio) != (2, 3) {
            ctx.say(format!("the other commands use GP2 and GP3: move the wire on GP{} to GP2 and the one on GP{} to GP3", h.swclk, h.swdio));
        }
    }
    ctx.put("swd", &f.swd);
    ctx.put("jtag", &f.jtag);
    ctx.put("tries", serde_json::json!({"swd": f.swd_tries, "jtag": f.jtag_tries}));
    if ctx.flag("--reset-search") {
        reset_search(ctx, &mut *d, &mut dap, &pins, &f, khz)?;
    }
    Ok(())
}

/// `--reset-search`: after the SWD found, each other listed pin pulled low in turn (pins_find::find_reset)
fn reset_search(ctx: &mut Ctx, d: &mut dyn dory_probe::link::Link, dap: &mut crate::base_cli::DapB, pins: &[u8], f: &pins_find::Found, khz: u32) -> Result<(), Fail> {
    let Some(swd) = f.swd.iter().find(|h| h.confirmed) else {
        ctx.say("reset search: skipped, it watches the core over SWD and no SWD was found");
        ctx.put("reset", serde_json::Value::Null);
        return Ok(());
    };
    let mut skip = vec![swd.swclk, swd.swdio];
    for h in &f.jtag {
        skip.extend([h.tck, h.tms, h.tdo]);
        skip.extend(h.tdi);
    }
    let json = ctx.json;
    let r = pins_find::find_reset(&mut Live { d, dap }, pins, swd, &skip, khz * 1000, &mut |l| {
        if !json {
            crate::cli::emit(false, &format!("  {l}"));
        }
    })?;
    if r.resets_by_itself {
        ctx.warn("reset search: the core reset with nothing pulled (a watchdog?), so no pin can be told from it; stopped");
    } else if r.tried.is_empty() {
        ctx.say("reset search: no listed pin left to try (all are SWD's or JTAG's)");
    }
    for p in &r.reset {
        let line = format!("reset: GP{p} (pulled low {} ms, the core reset, twice)", pins_find::PULSE_MS);
        ctx.say(&line);
        ctx.findings.push(line);
    }
    for p in &r.once {
        ctx.say(format!("reset search: GP{p} reset the core once but not the second time (not counted)"));
    }
    if let Some(p) = r.lost_after {
        ctx.warn(format!("reset search: the target stopped answering after GP{p} was pulled and didn't come back in {} ms; stopped there", pins_find::BACK_MS));
    }
    if !r.resets_by_itself && r.lost_after.is_none() && !r.tried.is_empty() && r.reset.is_empty() {
        ctx.say(format!("reset search: none of GP{} reset the core", r.tried.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", GP")));
    }
    ctx.put("reset", &r);
    Ok(())
}

