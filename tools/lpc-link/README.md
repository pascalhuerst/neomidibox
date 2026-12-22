# Flashing and debugging with the LPC-Link

How to program and debug the LPC1769 through the LPC-Link debug probe that is
part of the LPCXpresso board, using only files kept in this directory.

Tested on 2026-12-22 with Fedora 44, dfu-util 0.11, gdb 18.1 and the tools
from MCUXpresso IDE 25.6.136 (LinkServer 25.6.131).

## Daily use

```sh
cargo xtask probe info                # boot the probe, identify the chip
cargo xtask probe flash               # build, program, verify, start
cargo xtask probe gdb                 # gdb, firmware halted where it is
cargo xtask probe gdb --reset         # gdb, halted at the first instruction after reset
cargo xtask probe dump backup.bin     # save all 512 KiB of flash
cargo xtask probe restore backup.bin  # write such a dump back
```

`probe flash` writes the application to `0x4000` and leaves the MIOS32
bootloader alone. The bootloader still runs first: the application starts
about two seconds after reset, and not at all while jumper J27 (bootloader
hold) is fitted.

`probe flash --standalone` writes an image without bootloader to address 0.
This overwrites the MIOS32 bootloader; `probe restore` with a dump taken
beforehand brings it back.

Debugging:

- `probe gdb` halts the firmware wherever it is; look around, set
  breakpoints, `continue`.
- `probe gdb --reset` resets the chip and halts it at the very first
  instruction of the boot ROM (`0x1fff0080`). Use it to debug start-up code:
  `break main`, `continue`. (With J27 fitted the bootloader never starts the
  application, so the breakpoint is not reached.)
- **`continue` before leaving gdb.** A chip that is halted when gdb exits
  stays halted. `cargo xtask probe flash` gets it going again.
- `monitor help` lists the debug server's own commands. Set `GDB=<program>`
  to use another gdb.

## How much of this is ours

| Piece                                   | Origin | Replaceable?                         |
|-----------------------------------------|--------|--------------------------------------|
| Build, flash image, boot ROM checksum   | ours (`xtask`) | -                            |
| Orchestration and read-back verification| ours (`xtask`) | -                            |
| Firmware download into the probe        | `dfu-util` (open source) | -                  |
| Debugger                                | `gdb` (open source) | -                       |
| Probe firmware `LPCXpressoWIN.enc`      | NXP, closed | no: the probe's processor only accepts NXP's encrypted image |
| Debug server `redlinkserv`, `crt_emu_cm_redlink`, flash driver, chip description | NXP, closed | only by re-implementing the probe's undocumented USB protocol |

So the setup is independent of NXP as a *service*: no IDE, no installation,
no account, no network; 2.3 MB of files that can be archived. It is not
independent of NXP's *code*. The LPC-Link was built that way, and the NXP
licence forbids reverse engineering the tools.

A fully open tool chain needs a different probe. Any CMSIS-DAP adapter (for
example a Raspberry Pi Pico with the open "debugprobe" firmware) on the
board's SWD pins works with probe-rs or OpenOCD; `cargo xtask build
--standalone` already produces images suitable for them.

## One-time setup

1. Packages: `dfu-util` and `gdb` (Fedora's gdb supports ARM out of the box).
2. USB access for the logged-in user:
   ```sh
   sudo cp tools/udev/60-lpc-link.rules /etc/udev/rules.d/
   sudo udevadm control --reload && sudo udevadm trigger
   ```
3. NXP's files. Download the MCUXpresso IDE Linux installer from
   <https://www.nxp.com/mcuxpresso/ide/download> (NXP account required) and run
   ```sh
   tools/lpc-link/extract-nxp-tools.sh ~/Downloads/mcuxpressoide-<version>.x86_64.deb.bin
   ```
   This unpacks the needed files into `tools/lpc-link/nxp/` without executing
   or installing anything, and compares them with the checksums of the tested
   version in `nxp-files.sha256`.

`tools/lpc-link/nxp/` is not in git: NXP's licence (`nxp/LICENSE`) does not
allow passing the files on. **Back the directory up yourself**, together with
`backups/`; with those two the installer is never needed again.
Set `NEOMIDIBOX_LPC_LINK_TOOLS` to use a copy somewhere else.

## What is in `nxp/`

| File                             | Purpose                                              |
|----------------------------------|------------------------------------------------------|
| `LPCXpressoWIN.enc`              | Probe firmware, loaded into the probe's RAM          |
| `redlinkserv`                    | Server that talks USB to the probe                   |
| `crt_emu_cm_redlink`             | Flash programmer and gdb server (client of the above)|
| `libredlinkclient.so`, `libLPC_Link.so` | Loaded by the two programs                    |
| `Flash/LPC175x_6x_512.cfx`       | Flash driver that is run on the target               |
| `NXP_dir_part_LPC17.xml`, `nxp_lpc17xx.xml` | Chip description                          |
| `Scripts/`                       | Must exist or `redlinkserv` crashes on start         |

## By hand

What `xtask` does, for the day it is not around. Run inside `nxp/`.

```sh
# 1. Boot the probe (after every power-up of the probe).
#    USB id changes from 0471:df55 to 1fc9:0009 "LPC-Link Probe v1.3".
dfu-util -d 0471:df55 -R -c 1 -i 0 -t 2048 -D LPCXpressoWIN.enc

# 2. Check the connection.
./crt_emu_cm_redlink -p LPC1769 --vendor NXP --connect

# 3. Program a raw binary and start it (application behind the bootloader).
./crt_emu_cm_redlink -p LPC1769 --vendor NXP \
    --flash-load-exec /path/to/neomidibox.bin --base 0x4000

# 4. Read flash back.
./crt_emu_cm_redlink -p LPC1769 --vendor NXP \
    --flash-dump /path/to/dump.bin --base 0 --size 0x80000

# 5. Debug. The chip is halted on connection; add --vc to reset it first.
#    (With --attach the chip keeps running and registers read as zero.)
gdb /path/to/neomidibox \
    -ex "target extended-remote | $PWD/crt_emu_cm_redlink -p LPC1769 --vendor NXP"
```

## Things that cost time

- **The probe has no memory.** It needs its firmware again after every
  power-up; until then it shows up as `0471:df55`.
- **NXP's own boot script (`boot_link1`) is not used.** It misjudges current
  dfu-util versions; the plain dfu-util call above works.
- **Exit codes are not trustworthy.** `crt_emu_cm_redlink` occasionally dies
  with `corrupted size vs. prev_size` *after* finishing its work. `xtask`
  therefore judges success by reading the flash back and comparing.
- **File type goes by extension.** cargo's ELF, which has no extension, is
  taken as a raw binary and rejected without `--base`. Program the `.bin`
  from `cargo xtask build` instead; it also carries the boot ROM checksum for
  standalone images.
- **Resetting is awkward.** `--reset hard` had no visible effect on this
  board, and gdb's `monitor reset` left the chip halted with stale register
  values in gdb. To restart the chip use `--flash-load-exec` (skips unchanged
  sectors, then resets), which is what `cargo xtask probe flash` ends with.
- **Only one client at a time.** `crt_emu_cm_redlink` starts `redlinkserv`
  on local TCP ports (3490, 3025, 4025) and stops it again.
- **Flash speed**: about 0.7 s for the firmware, 21 s to read all of flash.

## Recovery

`backups/flash-before-first-probe-write.bin` is the complete flash as found
before the probe first wrote to the chip: MIOS32 bootloader plus application.
`cargo xtask probe restore <file>` writes such a dump back after checking that
it is bootable and would not enable code read protection.

As long as the chip is not read-protected, the probe can always reprogram it,
whatever the firmware does. The boot ROM's serial ISP mode (P2.10 low at
reset, UART0) is a second way in that needs no probe at all.
