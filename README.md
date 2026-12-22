# neomidibox

Bare-metal Rust firmware framework for the
[MBHP_CORE_LPC17](https://www.ucapps.de/mbhp_core_lpc17.html) MIDIbox core
(LPCXpresso LPC1769, Cortex-M3, 512K flash, 2 x 32K RAM), meant as a base for
MIDI sequencing experiments.

Current state: board bring-up. The firmware initialises six SSD1306 OLED
panels on J15 as one 768 x 64 canvas and shows a test picture.

## Layout

| Path                         | What                                                                 | Runs on |
|------------------------------|----------------------------------------------------------------------|---------|
| `crates/neomidibox-display`  | OLED strip driver: frame buffer, SSD1306/SH1106 protocol, `embedded-graphics` target. No hardware access, unit tested. | host + target |
| `crates/neomidibox-bsp`      | Board support: hand-over from the bootloader, clocks, GPIO, J15 display bus, status LED, 1 kHz time base, fault signalling, `memory.x`. | target |
| `firmware`                   | The application (`neomidibox` binary).                               | target |
| `xtask`                      | Build and flash tooling.                                             | host |
| `tools/`                     | Debug probe setup (udev rules, LPC-Link tool extraction and documentation). | host |

Hardware independent logic goes into portable crates so it can be tested with
plain `cargo test`; only `neomidibox-bsp` touches registers.

## Commands

```sh
cargo test            # host tests (display driver, flash tooling)
cargo clippy --all-targets
cargo fw              # cross-compile the firmware
cargo fw-clippy       # lint the target-only crates
cargo xtask build     # firmware + flash images in target/ (--standalone: no bootloader)
cargo xtask flash     # build and upload through the MIOS32 bootloader
cargo xtask ports     # list raw MIDI ports
cargo xtask probe ... # flash and debug via the LPC-Link, see tools/lpc-link/README.md
```

The toolchain and the `thumbv7m-none-eabi` target are pinned in
`rust-toolchain.toml`; rustup installs them on first use.

## Flashing

There are two memory layouts, selected at build time.

### Via the MIOS32 bootloader (default)

The stock MIOS32 bootloader occupies the first 16K of flash and is never
touched: the application is linked to `0x4000`, and `xtask` refuses to upload
an image that starts anywhere else. Needs nothing but the USB cable.

The firmware does not implement USB MIDI yet, so the bootloader has to be
entered by hand unless a MIOS32 application is still running on the core
(that one reboots into the bootloader on request):

1. Fit jumper **J27** (bootloader hold) and power-cycle the core. The status
   LED pulsates and a `MIOS32` USB MIDI device appears.
2. `cargo xtask flash` (or `--port /dev/snd/midiC<n>D0` if auto-detection
   does not find it).
3. Remove J27. The application starts about two seconds later.

Alternatively upload `target/neomidibox.hex` with MIOS Studio.

### Standalone, with a debug probe

`cargo xtask build --standalone` links the firmware to address 0 for a chip
without bootloader and writes `target/neomidibox-standalone.{elf,hex,bin}`.
These files contain the vector table checksum the LPC boot ROM insists on
(cargo's own ELF does not), and the build fails if the image would
accidentally enable code read protection.

**This replaces the MIOS32 bootloader.** Getting it back requires flashing
the bootloader image from the MIOS32 distribution with a probe.

With the LPC-Link of the LPCXpresso board (see below) this is
`cargo xtask probe flash --standalone`. The images also suit any other
programmer: probe-rs or OpenOCD with a CMSIS-DAP, J-Link or ST-Link probe, or
the boot ROM's UART ISP mode with `lpc21isp`.

### LPC-Link debug probe

```sh
cargo xtask probe flash    # build, program, verify, start (keeps the bootloader)
cargo xtask probe gdb      # debug the running firmware
```

Setup, the full command list and what the tool chain consists of are
described in [tools/lpc-link/README.md](tools/lpc-link/README.md).

## Displays

Wiring follows the MIOS32 convention for serial SSD1306 panels on J15
(`mbhp_lcd_ssd1306_multiple_mios32.pdf` on ucapps.de):

| J15 pin  | MCU                  | OLED                         |
|----------|----------------------|------------------------------|
| E        | P1.29 (J15A), P3.25 (J15B) | D0 / SCLK              |
| RW       | P1.27                | D1 / SDA                     |
| RS       | P1.28                | DC                           |
| D1 .. D6 | 74HC595 outputs      | CS of panel 1 .. 6 (left to right) |

The panels need their own RC reset circuit, and J15_S must select 3.3 V.
Which data pin serves which panel is set with `chip_selects` in
`firmware/src/main.rs`; the panels are SH1106 based (`Controller::Sh1106`).

Power the core through its own USB socket. Supplied only by the LPC-Link,
the six panels flicker and vary in brightness: the probe cannot deliver
enough current for them.
The bus is bit-banged (see `crates/neomidibox-bsp/src/j15.rs` for the timing
constraints); a changed panel takes about 5 ms to refresh.

If the picture is not right, adjust `Config` in `firmware/src/main.rs`:

| Symptom                                         | Setting                              |
|-------------------------------------------------|--------------------------------------|
| Shifted 2 px sideways, garbage column at an edge | `controller: Controller::Sh1106` (common on 1.3" modules) |
| Upside down                                     | `rotation: Rotation::Deg180`         |
| Panels in the wrong order                       | `chip_selects: [..]`, left to right  |

## Status LED

| Pattern                    | Meaning                         |
|----------------------------|---------------------------------|
| Toggles every 0.5 s        | Main loop is running            |
| Groups of 2 flashes        | Rust panic                      |
| Groups of 3 flashes        | HardFault                       |
| Groups of 4 flashes        | Unexpected system exception     |
| Fast even blinking         | Bootloader found no application |
