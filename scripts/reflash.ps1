<#
Reflash a Dory (or a blank Pico already in BOOTSEL mode) without pressing the button.

    scripts\reflash.ps1 -Probe SERIAL [-Uf2 FILE]   # a running Dory: dory bootsel, copy, check it comes back
    scripts\reflash.ps1 [-Uf2 FILE]                 # the one Pico already in BOOTSEL mode (first flash)

-Uf2 defaults to out\dory_on_pico2.uf2 or out\dory_on_pico.uf2, picked by the boot ROM's chip.
Refuses when more than one Pico is in BOOTSEL mode, or the UF2 is for the other chip. Runs on
Windows (WSL does not see the USB devices). Reflash one probe at a time and check each before the
next: a bad image needs the button, or SWD from another probe, to recover.
#>
param(
    [string]$Probe,
    [string]$Uf2,
    [int]$TimeoutSec = 20
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$dory = Join-Path $root 'host\target\release\dory.exe'
if (-not (Test-Path $dory)) { throw "build the host first: cd host; cargo build --release" }

function Get-BootDrives {
    Get-CimInstance Win32_LogicalDisk | Where-Object { $_.DeviceID -and (Test-Path -LiteralPath ($_.DeviceID + '\INFO_UF2.TXT') -ErrorAction SilentlyContinue) }
}

function Wait-For([scriptblock]$cond, [string]$what) {
    $t = [Diagnostics.Stopwatch]::StartNew()
    while ($t.Elapsed.TotalSeconds -lt $TimeoutSec) {
        $r = & $cond
        if ($r) { return $r }
        Start-Sleep -Milliseconds 250
    }
    throw "timed out after $TimeoutSec s waiting for $what"
}

# Family IDs in the UF2 blocks (offset 28 of each 512-byte block, when flag 0x2000 is set)
function Get-Uf2Families([string]$path) {
    $b = [IO.File]::ReadAllBytes($path)
    $f = @{}
    for ($o = 0; $o + 512 -le $b.Length; $o += 512) {
        if ([BitConverter]::ToUInt32($b, $o) -ne 0x0A324655) { throw "$path is not a UF2 file (block at $o)" }
        if ([BitConverter]::ToUInt32($b, $o + 8) -band 0x2000) { $f['{0:x8}' -f [BitConverter]::ToUInt32($b, $o + 28)] = 1 }
    }
    $f.Keys
}

# a relative -Uf2 is taken from where the command was typed (.NET would read it from somewhere else), and checked
# before the bootsel, so a wrong path can't leave the Dory sitting in BOOTSEL mode (it did, 2026-12-04)
if ($Uf2) { $Uf2 = (Resolve-Path -LiteralPath $Uf2 -ErrorAction Stop).Path }
$before = $null
if ($Probe) {
    if (@(Get-BootDrives).Count -gt 0) { throw "a Pico is already in BOOTSEL mode: unplug it or flash it first (run without -Probe)" }
    $r = & $dory bootsel --probe $Probe --json | ConvertFrom-Json
    # dory's --json is {ok, error, result}: the boot ROM is under result
    if (-not $r.ok) { throw "dory bootsel: $($r.error.message)" }
    Write-Host "$Probe in BOOTSEL mode (boot ROM serial $($r.result.boot_rom.serial))"
    $before = $Probe
}
$drive = Wait-For { $d = @(Get-BootDrives); if ($d.Count -gt 1) { throw "$($d.Count) Picos in BOOTSEL mode: flash one at a time" }; $d } 'the UF2 drive'
$drive = $drive[0].DeviceID
$info = Get-Content (Join-Path ($drive + '\') 'INFO_UF2.TXT') -Raw
if ($info -match 'Board-ID:\s*RP2350') { $chip = 'rp2350'; $want = 'e48bff59'; $default = 'dory_on_pico2.uf2' }
elseif ($info -match 'Board-ID:\s*RPI-RP2') { $chip = 'rp2040'; $want = 'e48bff56'; $default = 'dory_on_pico.uf2' }
else { throw "unknown boot ROM on ${drive}: $info" }
if (-not $Uf2) { $Uf2 = Join-Path $root "out\$default" }
$fams = Get-Uf2Families $Uf2
if ($fams -notcontains $want) { throw "$Uf2 has families $($fams -join ',') and no $want block: not an image for the $chip" }
Write-Host "copying $Uf2 to $drive ($chip)"
Copy-Item -LiteralPath $Uf2 -Destination ($drive + '\')
Wait-For { -not (@(Get-BootDrives) | Where-Object DeviceID -eq $drive) } 'the drive to go (the Pico restarting)' | Out-Null

# The probe that comes back: the same serial when reflashing, else a Dory that was not there before
$found = Wait-For {
    $l = & $dory list --json | ConvertFrom-Json
    @($l.result.probes | Where-Object { $_.product -like 'Dory*' -and (-not $before -or $_.serial -eq $before) })
} 'a Dory on USB'
foreach ($f in $found) { Write-Host ("back: {0} {1}" -f $f.serial, $f.product) }
# What it runs now, and whether this dory speaks its op table (firmware from before the ops byte: op table 0)
foreach ($f in $found) {
    $i = & $dory info --probe $f.serial --json | ConvertFrom-Json
    if (-not $i.ok) { Write-Host "dory info: $($i.error.message)"; continue }
    $fw = $i.result.firmware
    Write-Host ("firmware: {0}, op table {1} (this dory's: {2})" -f $fw.build, $fw.ops, $fw.host_ops)
    if (-not $fw.matches) { Write-Host 'NOT the op table this dory speaks: every other command will refuse this Dory' }
}
