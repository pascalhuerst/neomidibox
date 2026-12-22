//! Flashing and debugging through the LPC-Link of the LPCXpresso board.
//!
//! The LPC-Link (v1) is a closed design: after power-up it only accepts
//! NXP's encrypted firmware, and once that runs it speaks a proprietary USB
//! protocol. This module therefore drives NXP's command line tools; see
//! `tools/lpc-link/README.md` for where they come from. The one job we do
//! ourselves is the one that matters most: checking what ended up in flash.

use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use crate::image::{FLASH_END, Image, Layout};
use crate::{FIRMWARE_BIN, Result, TARGET, workspace_root};

/// Chip name as NXP's part description files know it.
const CHIP: &str = "LPC1769";
/// LPC-Link after power-up: LPC3154 boot ROM in DFU mode.
const UNBOOTED: (u16, u16) = (0x0471, 0xDF55);
/// LPC-Link running the probe firmware.
const BOOTED: (u16, u16) = (0x1FC9, 0x0009);
const PROBE_FIRMWARE: &str = "LPCXpressoWIN.enc";
const DEBUG_TOOL: &str = "crt_emu_cm_redlink";
const TOOLS_ENV: &str = "NEOMIDIBOX_LPC_LINK_TOOLS";

const BOOT_TIMEOUT: Duration = Duration::from_secs(8);

pub const USAGE: &str = "\
  probe info                 boot the LPC-Link and identify the chip
  probe flash [--standalone] build, program and verify via the LPC-Link.
                             Default: application behind the MIOS32
                             bootloader. --standalone: image at address 0,
                             REPLACES the bootloader.
  probe gdb [--reset] [--standalone]
                             debug with gdb. Halts the firmware where it is,
                             or with --reset at the first instruction after
                             a reset. `continue` before quitting gdb, or the
                             chip stays halted.
  probe dump <file>          save the whole flash to a file
  probe restore <file>       write a 512 KiB dump back, bootloader included
";

/// Entry point for `cargo xtask probe ...`.
pub fn run(mut args: impl Iterator<Item = String>) -> Result<()> {
    let command = args.next();
    let args: Vec<String> = args.collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();

    /// Splits off the given flags; anything else is an error.
    fn flags<const N: usize>(args: &[&str], known: [&str; N]) -> Result<[bool; N]> {
        if let Some(unknown) = args.iter().find(|arg| !known.contains(arg)) {
            return Err(format!("unknown argument `{unknown}`").into());
        }
        Ok(known.map(|flag| args.contains(&flag)))
    }
    let layout = |standalone| {
        if standalone {
            Layout::Standalone
        } else {
            Layout::Mios32
        }
    };

    match (command.as_deref(), args.as_slice()) {
        (Some("info"), []) => {
            let output = Tools::locate()?.run(&["--connect"])?;
            for line in output.lines().filter(|line| {
                [
                    "Probe Firmware",
                    "processor type",
                    "NXP: ",
                    "debug interface",
                ]
                .iter()
                .any(|key| line.contains(key))
            }) {
                println!("{}", line.trim_start_matches("Nc: "));
            }
            Ok(())
        }
        (Some("flash"), args) => {
            let [standalone] = flags(args, ["--standalone"])?;
            flash(layout(standalone))
        }
        (Some("gdb"), args) => {
            let [reset, standalone] = flags(args, ["--reset", "--standalone"])?;
            gdb(layout(standalone), reset)
        }
        (Some("dump"), [file]) => {
            let data = Tools::locate()?.read_flash(0, FLASH_END)?;
            fs::write(file, data)?;
            println!("flash saved to {file}");
            Ok(())
        }
        (Some("restore"), [file]) => restore(Path::new(file)),
        _ => Err(format!("usage:\n{USAGE}").into()),
    }
}

fn flash(layout: Layout) -> Result<()> {
    let tools = Tools::locate()?;
    let image = crate::build(layout)?;
    if layout == Layout::Standalone {
        println!("note: the standalone image replaces the MIOS32 bootloader");
    }
    tools.program(image.base, &image.data)?;
    println!(
        "flashed and verified {} bytes at {:#010x}; firmware started",
        image.data.len(),
        image.base
    );
    Ok(())
}

fn restore(file: &Path) -> Result<()> {
    let data = fs::read(file)?;
    if data.len() != FLASH_END as usize {
        return Err(format!(
            "{} is {} bytes; a full flash dump is {FLASH_END} bytes",
            file.display(),
            data.len()
        )
        .into());
    }
    // Checks the boot ROM checksum and the code read protection word.
    Image::from_flash_dump(&data)?;
    Tools::locate()?.program(0, &data)?;
    println!(
        "restored and verified the whole flash from {}",
        file.display()
    );
    Ok(())
}

/// Replaces this process with gdb, connected to the chip.
///
/// The debug server halts the chip on connection: where it happens to be,
/// or, with `from_reset`, at the first boot ROM instruction after a reset
/// ("vector catch"), from where breakpoints in the firmware can be reached.
fn gdb(layout: Layout, from_reset: bool) -> Result<()> {
    let tools = Tools::locate()?;
    tools.boot_probe()?;
    crate::build(layout)?;
    let elf = workspace_root()
        .join("target")
        .join(TARGET)
        .join("release")
        .join(FIRMWARE_BIN);
    let remote = format!(
        "target extended-remote | {} -p {CHIP} --vendor NXP{}",
        tools.dir.join(DEBUG_TOOL).display(),
        if from_reset { " --vc" } else { "" }
    );
    let gdb = env::var_os("GDB").unwrap_or_else(|| "gdb".into());
    let error = Command::new(&gdb)
        .current_dir(workspace_root())
        .arg("-q")
        .arg(elf)
        .args(["-ex", "set confirm off", "-ex", &remote])
        .exec();
    Err(format!("cannot run {}: {error}", gdb.to_string_lossy()).into())
}

/// The directory with NXP's probe firmware and tools.
struct Tools {
    dir: PathBuf,
}

impl Tools {
    fn locate() -> Result<Self> {
        let dir = env::var_os(TOOLS_ENV)
            .map(PathBuf::from)
            .unwrap_or_else(|| workspace_root().join("tools/lpc-link/nxp"));
        for file in [DEBUG_TOOL, PROBE_FIRMWARE] {
            if !dir.join(file).is_file() {
                return Err(format!(
                    "{} not found.\nThe LPC-Link needs NXP's probe firmware and tools; \
                     see tools/lpc-link/README.md for how to extract them.",
                    dir.join(file).display()
                )
                .into());
            }
        }
        Ok(Self { dir })
    }

    /// Downloads the probe firmware into the LPC-Link unless it runs already.
    /// The probe forgets it whenever it loses power.
    fn boot_probe(&self) -> Result<()> {
        if usb_device_present(BOOTED) {
            return Ok(());
        }
        if !usb_device_present(UNBOOTED) {
            return Err("no LPC-Link found on USB".into());
        }
        println!("booting the LPC-Link ...");
        let output = Command::new("dfu-util")
            .args([
                "-d",
                "0471:df55",
                "-R",
                "-c",
                "1",
                "-i",
                "0",
                "-t",
                "2048",
                "-D",
            ])
            .arg(self.dir.join(PROBE_FIRMWARE))
            .output()
            .map_err(|error| format!("cannot run dfu-util: {error}"))?;

        // dfu-util's exit status is unreliable here (the device vanishes as
        // soon as the firmware starts); what counts is the probe showing up.
        let deadline = Instant::now() + BOOT_TIMEOUT;
        while !usb_device_present(BOOTED) {
            if Instant::now() > deadline {
                return Err(format!(
                    "the LPC-Link did not come up after the firmware download.\n\
                     Is the udev rule installed (tools/udev/60-lpc-link.rules)?\n\n{}{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                )
                .into());
            }
            thread::sleep(Duration::from_millis(100));
        }
        // Give udev a moment to apply the access rules to the new device.
        thread::sleep(Duration::from_millis(500));
        Ok(())
    }

    /// Runs the debug tool and returns everything it printed.
    ///
    /// The exit status is deliberately not interpreted: the tool has been
    /// seen to crash on exit after completing its work. Callers check the
    /// output and, for anything that matters, the result itself.
    fn run(&self, args: &[&str]) -> Result<String> {
        self.boot_probe()?;
        let output = Command::new(self.dir.join(DEBUG_TOOL))
            .current_dir(&self.dir)
            .args(["-p", CHIP, "--vendor", "NXP"])
            .args(args)
            .output()
            .map_err(|error| format!("cannot run {DEBUG_TOOL}: {error}"))?;
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        if !text.contains(&format!("NXP: {CHIP}")) {
            return Err(format!(
                "no debug connection to the {CHIP}. Is the probe connected to a powered target?\n\n{}",
                without_progress(&text)
            )
            .into());
        }
        Ok(text)
    }

    /// Reads `start..end` of the flash.
    fn read_flash(&self, start: u32, end: u32) -> Result<Vec<u8>> {
        let file = workspace_root().join("target").join("probe-readback.bin");
        let _ = fs::remove_file(&file);
        let output = self.run(&[
            "--flash-dump",
            path_str(&file)?,
            "--base",
            &format!("{start:#x}"),
            "--size",
            &format!("{:#x}", end - start),
        ])?;
        let data = fs::read(&file)
            .map_err(|_| format!("reading flash failed:\n\n{}", without_progress(&output)))?;
        let _ = fs::remove_file(&file);
        if data.len() != (end - start) as usize {
            return Err(format!(
                "flash dump is {} bytes instead of {}",
                data.len(),
                end - start
            )
            .into());
        }
        Ok(data)
    }

    /// Writes `data` to flash at `base`, reads it back to verify, and starts
    /// the firmware.
    fn program(&self, base: u32, data: &[u8]) -> Result<()> {
        let file = workspace_root().join("target").join("probe-image.bin");
        fs::write(&file, data)?;
        let base_arg = format!("{base:#x}");
        let load = |operation: &str| -> Result<()> {
            let output = self.run(&[operation, path_str(&file)?, "--base", &base_arg])?;
            if !output.contains("Nt: Loaded ") {
                return Err(format!("programming failed:\n\n{}", without_progress(&output)).into());
            }
            Ok(())
        };

        println!("programming {} bytes at {base:#010x} ...", data.len());
        load("--flash-load")?;

        println!("verifying ...");
        let end = base + data.len() as u32;
        let readback = self.read_flash(base, end)?;
        if let Some(offset) = readback.iter().zip(data).position(|(a, b)| a != b) {
            return Err(format!(
                "verification failed: flash differs from the image at {:#010x}",
                base + offset as u32
            )
            .into());
        }

        // Starts the firmware with a system reset. Nothing is written again:
        // the tool skips sectors whose contents already match.
        load("--flash-load-exec")?;
        let _ = fs::remove_file(&file);
        Ok(())
    }
}

fn path_str(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| format!("{} is not valid UTF-8", path.display()).into())
}

/// The tool's output minus its progress bar lines.
fn without_progress(output: &str) -> String {
    output
        .lines()
        .filter(|line| !line.starts_with("Pb:"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Looks for a USB device by vendor and product id (via sysfs).
fn usb_device_present((vendor, product): (u16, u16)) -> bool {
    let Ok(devices) = fs::read_dir("/sys/bus/usb/devices") else {
        return false;
    };
    let id = |path: PathBuf| {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| u16::from_str_radix(text.trim(), 16).ok())
    };
    devices.flatten().any(|device| {
        id(device.path().join("idVendor")) == Some(vendor)
            && id(device.path().join("idProduct")) == Some(product)
    })
}
