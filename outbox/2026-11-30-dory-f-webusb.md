# Session F outbox: the WebUSB spike (branch dory-f-webusb, dory-probe)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

2026-11-30, night. docs/148 step W0. Merged to master, nothing pushed. The last step, `DAP_Info` answering in
Chrome from the real Dory, is NOT done: it needs your click in Chrome's USB chooser, and I don't click those. Everything
up to that click is built and tested on a fake. (Update 2026-12-01: you did the click, both transports answered, see
the next section.)

## Morning run, 2026-12-01

You ran it at 06:36 on the F429 Dory, result in `out/webusb-20261201-063656.json` (out/ isn't tracked). Chrome 158,
cross-origin isolated, JSPI there. The device came up as "Dory on Pico 2 (CMSIS-DAP) D63AAE3CF3F431C4", bcdDevice
13.0.3, and both transports claimed interfaces 0 and 8.

| | JSPI | Two workers |
|---|---|---|
| time | 70 ms | 371 ms (300 of it the fixed close wait) |
| capabilities | swd, jtag, atomic, test_domain_timer | same |
| engine version | 2 | 2 |
| DAP_Info vendor/product/serial/firmware | all empty | all empty |

The empty strings are the firmware, not the page: debugprobe answers DAP_Info strings with nothing and leaves them to
the USB descriptor, and native `dory scan` already fills product, serial and firmware from the descriptor
(`usb::fill_from_usb`, firmware 'd.03' from bcdDevice). The fake had been answering every string, so the test never
saw this. Fixed after the run:

- The fill moved into `ProbeInfo::fill_from_descriptor` (host/src/lib.rs); native `usb::fill_from_usb` calls it, and
  the wasm `usb` module has a `fill_from_usb` of its own over a `Found` with the native one's fields.
- The page hands the wasm a JSON description of its `USBDevice` (productName, serialNumber, bcdDevice from the three
  version fields) instead of the bare serial, and the result says which strings came from the descriptor
  (`from_usb_descriptor`). Vendor stays empty, as natively. The report also carries the device as WebUSB saw it
  (`usb`).
- The fake has bcdDevice 13.0.3 and a new `emptyinfo` mode that answers like the real Dory; `--test` is 6 runs now,
  `emptyinfo` checking product, serial and 'd.03 (USB bcdDevice)' on both transports, `good` checking nothing got
  filled. Fill call commented out by hand --> `emptyinfo` fails on both transports, as it should.

So a rerun of the morning command should print the product, serial and 'd.03' where it printed '' before. I haven't
rerun it on the hardware (no lock taken, the probe not opened). `cargo test` in host 231 pass, `ci-local.sh host
wasm` ok, `serve.py --test` 6 of 6.

## Morning run (one command, one click)

```
cd C:\dev\dulselang\dulse-dory\web
python serve.py
```

That builds the wasm, takes `C:/h/locks/nucleo-f429.lock` (it refuses and stops if the lock is held), and opens
`http://localhost:8796/?serial=D63AAE3CF3F431C4&report=1` in your Chrome. Click Grant, pick the Dory (the chooser's
filter has the F429 Dory's serial in it, so the MPC Dory can't show up), click Connect. The page then runs both
transports, one after the other, and the terminal prints one line per transport, something like:

```
JSPI        (NN ms): DAP_Info: vendor 'Dulse', product '...', serial 'D63AAE3CF3F431C4', firmware '...', capabilities {...}; engine version 2
two workers (NN ms): DAP_Info: ...
```

The whole result goes to `out/webusb-DATE.json` too. After the first grant Chrome remembers it for localhost:8796,
so reloading the page reruns without the chooser. Ctrl+C in the terminal stops it and gives the lock back. Nothing
is written to the target: it's a DAP_Delay (to drop stale answers), five DAP_Info reads, and the Dory interface's
INFO.

Note that the native `dory` can't run at the same time (WinUSB is one opener at a time), and the page can't open
the probe while a `dory` command has it.

## Answers

JSPI on by default: Chrome 137 (May 2025). The V8 blog says "it is available in Chrome 137, and in Firefox 139"
(https://v8.dev/blog/jspi), the blink-dev intent to ship lists 137 for desktop with no Finch gating
(https://groups.google.com/a/chromium.org/g/blink-dev/c/w_jCD4gf7Bc, and the thread copy at
https://go.mail-archive.com/blink-dev@chromium.org/msg13339.html), and "New in Chrome 137"
(https://developer.chrome.com/blog/new-in-chrome-137) lists it. caniuse agrees (https://caniuse.com/mdn-webassembly_jspi).
None of them says "on by default" in so many words, but shipped-to-all-users with no flag is what that means. Mozilla
plans it for Firefox 153, so the V8 post's "Firefox 139" looks wrong or out of date (doesn't matter for WebUSB,
which Firefox doesn't have).

Installed Chrome here: 158.0.8127.37 (registry `HKCU\Software\Google\Chrome\BLBeacon`). The headless test sees
`WebAssembly.Suspending` and `WebAssembly.promising` in it. The app's built-in browser is Chromium 156, also with
JSPI.

Descriptors (fold2, 4baca5d): no firmware change is needed for W0. Windows already binds WinUSB to the CMSIS-DAP v2
interface (MI_00) and to Dory's interface (MI_08) on both probes, from the MS OS 2.0 descriptor's function subsets
(compatible ID WINUSB plus a DeviceInterfaceGUIDs property each). I checked that with Get-PnpDevice, no USB traffic.
Chrome's Windows backend (`services/device/usb/usb_service_win.cc`) treats a usbccgp device as composite, and gives
a child function a path it can open only when its driver is WinUSB with a DeviceInterfaceGUID(s), which is what
Dory has. So `claimInterface(0)` and `claimInterface(8)` should work and the usbser CDC interfaces would fail, which
the page never asks for. Vendor class isn't on WebUSB's protected-class list as far as I know (the list is audio,
HID, mass storage, smart card, video, wireless; the Chromium file for it 404'd at the path tried, so that one is
from the spec as I remember it, not a fresh read), and 2e8a isn't in the WICG blocklist.txt.
One Windows 'gotcha': Chrome can't set a configuration on Windows (`SetConfiguration` in
`usb_device_handle_win.cc`: "not supported on Windows"), so the page only calls `selectConfiguration` when
there's no configuration at all. The WebUSB BOS capability (the landing URL) is still only needed for W2's
"plug it in and Chrome offers the page"; that stays session E's firmware work.

## What was built

- `host/src/web.rs`: the `usb` module for wasm builds. Same `UsbProbe` (a CMSIS-DAP `Transport`) and `DoryIface`
  (the u16-length frames) as the native one, but the transfers go through three imports the page provides
  (`transfer_out`, `transfer_in` with a timeout, `last_error`). It doesn't know which transport is behind them.
  No wasm-bindgen: plain `extern "C"`.
- The host lib didn't build for wasm any more (docs/148 §148.1 says it does): `doctor`, `flash_f4`, `live`,
  `tck_cache` and `e200_debug` all use `crate::usb::DoryIface`, which wasm had none of. With the wasm `usb` module
  it builds, and I took out the nine `cfg(not(target_family = "wasm"))` lines that had been gating `EngineRunner`
  and friends around the gap.
- `web/`: crate `dory-web` (cdylib, 98 KB release). One export, `dory_run`, does the sync, `probe_info` (the same
  function `dory scan` uses), and `tck_cache::engine_version` on Dory's interface, and leaves JSON.
- `web/page/`: the page and both transports. The SAME .wasm serves both, only the JS glue differs:
  - JSPI (`jspi.js`): the imports are `WebAssembly.Suspending`, the export is wrapped in `WebAssembly.promising`,
    everything on the page.
  - Two workers (`workers.js`, `usb-worker.js`, `wasm-worker.js`): the wasm worker writes the request into a
    SharedArrayBuffer and sits in `Atomics.wait`; the USB worker finds the granted device with `getDevices()`,
    does the transfer and wakes it. The USB worker waits with `Atomics.waitAsync` so its own promises still run.
  - `bridge.js`: the WebUSB side for both. Interfaces picked by class/subclass/protocol like `usb.rs`. WebUSB
    can't cancel a transfer, so an IN that times out stays pending and the next IN takes its data (same idea as
    the native fix for G6920).
  - `fake-usb.js`: a fake `navigator.usb` with fold2's interface layout (DAP at 0, three CDCs, the reset
    interface at 7 with no endpoints, Dory's at 8). Modes `good`, `stale` (two old answers waiting), `bad` (wrong
    command byte), `nodory`.
- `web/serve.py`: the server with COOP/COEP, the morning run above, and `--test`.
- `scripts/ci-local.sh wasm` and the CI host job: clippy with `-D warnings` on the host lib and `web/` for
  wasm32, and the wasm build, so it can't rot again without CI going red.

## Numbers

`python web/serve.py --test`: headless Chrome 158 with a throwaway profile, five runs (the four fake modes, plus
`good` served without the isolation headers). Each run checks both transports.

| Run | JSPI | Two workers |
|---|---|---|
| good | DAP_Info + engine version 2, ~12 ms | same, ~340 ms |
| stale | same (two stale answers dropped) | same |
| bad | "malformed response to command 0x00" | same |
| nodory | DAP_Info, engine version error | same |
| no COOP/COEP | works | "not cross-origin isolated" |

15 full `--test` runs, 75 page loads, all pass, but one early `--test` (right after putting back the two checks
I'd broken on purpose, below) gave 4 of 5 and I didn't catch which run failed (I'd cut the output to the last line,
oops). I then tagged each page load with a run ID so a late report from the previous Chrome can't be read as the
next run's; no stray report showed up in the 11 full runs after that (and 3 clean ones came between the bad run and the tags), so I still don't know what it was. The ~340 ms for workers is mostly a fixed 300 ms I give the USB worker to close the device; it isn't
a transfer time. On the fake the times mean nothing about USB anyway.

Checks broken by hand once each: the sync loop in `web.rs` disabled --> `stale` fails on both transports; the
`Atomics.wait` in the wasm worker removed --> every workers run fails; the wasm `usb` module cfg'd out -->
`ci-local.sh wasm` fails; the lock held --> `serve.py` stops with the holder's line and leaves the lock.

`cargo test` in host: 190 pass. `scripts/ci-local.sh host wasm`: both ok. The dry run of `serve.py` (lock taken,
page loaded in the built-in browser, cross-origin isolated, JSPI there, "not granted yet") ended with the lock
given back. No USB was opened by anything tonight.

## Not done

- ~~`DAP_Info` in Chrome from the real Dory~~: done 2026-12-01, above. The descriptor fill isn't rerun on hardware.
- Linux (docs/148's W0 check says Windows and Linux): no Linux desktop Chrome here.
- The browser test isn't in CI. `serve.py --test` kills its Chrome with `taskkill`, so it's Windows only; GitHub's
  ubuntu runners have Chrome, so it's a small change for W1.
- docs/148 §148.3 and "Still not checked" still say the JSPI version wasn't found. That's dulse-design, a shared
  checkout; the answer above is for whoever edits it next.

## Questions

Q1 (blocks W1). Which transport does W1 build on?
Proposed: JSPI (it answered on the hardware 2026-12-01, 70 ms), and the two-worker files go (no second path kept).
Detail: JSPI needs nothing from the server, so the page can sit on GitHub Pages as is; the workers need COOP/COEP,
which GitHub Pages doesn't send (a service-worker shim fixes that, more code to own). Both are the same wasm, so
nothing in Rust changes either way. If JSPI fails on the hardware and workers work, the answer flips.
Example: `web/page/` keeps `bridge.js`, `jspi.js`, `main.js`; `workers.js`, `usb-worker.js`, `wasm-worker.js`
and the `/noiso/` test go.

Q2. Put the browser test in CI?
Proposed: yes, in W1: `serve.py --test` on the ubuntu runner's Chrome, killing its own Chrome portably.
Detail: the wasm step catches build rot but not a broken glue file; only the browser test does.
Example: `scripts/ci-local.sh webtest`, needing Chrome on the PATH, a missing Chrome a failed step.
