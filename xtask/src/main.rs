//! Host side tooling: `cargo xtask <command>`.
//!
//! * `build` - builds the firmware and writes flash images to `target/`
//! * `flash` - builds, then uploads through the MIOS32 bootloader (MIDI SysEx)
//! * `ports` - lists the raw MIDI ports `flash` can use
//! * `probe` - flashing and debugging through the LPC-Link debug probe

mod image;
mod midi;
mod mios32;
mod probe;

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs};

use image::Layout;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const TARGET: &str = "thumbv7m-none-eabi";
const FIRMWARE_PACKAGE: &str = "neomidibox-firmware";
const FIRMWARE_BIN: &str = "neomidibox";

const USAGE: &str = "\
usage: cargo xtask <command>

commands:
  build [--standalone]       build the firmware and write flash images to target/.
                             Default: for upload via the MIOS32 bootloader.
                             --standalone: for a chip without bootloader, to
                             be programmed with a debug probe.
  flash [--port <device>]    build and upload via the MIOS32 bootloader
        [--device-id <n>]    MIOS32 device id (default 0)
  ports                      list raw MIDI ports
";

fn usage() -> String {
    format!("{USAGE}{}", probe::USAGE)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        Some("build") => {
            let layout = match args.next().as_deref() {
                None => Layout::Mios32,
                Some("--standalone") => Layout::Standalone,
                Some(other) => {
                    return Err(format!("unknown argument `{other}`\n\n{}", usage()).into());
                }
            };
            build(layout).map(drop)
        }
        Some("flash") => {
            let mut port = None;
            let mut device_id = 0u8;
            while let Some(arg) = args.next() {
                let mut value = || args.next().ok_or(format!("{arg} needs a value"));
                match arg.as_str() {
                    "--port" => port = Some(PathBuf::from(value()?)),
                    "--device-id" => {
                        device_id = value()?
                            .parse()
                            .ok()
                            .filter(|id| *id < 0x80)
                            .ok_or("device id must be 0..=127")?;
                    }
                    other => {
                        return Err(format!("unknown argument `{other}`\n\n{}", usage()).into());
                    }
                }
            }
            flash(port, device_id)
        }
        Some("ports") => {
            let ports = midi::list_ports()?;
            if ports.is_empty() {
                println!("no raw MIDI ports found");
            }
            for port in ports {
                println!("{}  {}", port.path.display(), port.card_name);
            }
            Ok(())
        }
        Some("probe") => probe::run(args),
        _ => Err(usage().into()),
    }
}

fn workspace_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives one level below the workspace root")
}

/// Builds the release firmware and converts it into flash images.
fn build(layout: Layout) -> Result<image::Image> {
    let root = workspace_root();
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut command = Command::new(cargo);
    command.current_dir(root).args([
        "build",
        "--release",
        "--package",
        FIRMWARE_PACKAGE,
        "--target",
        TARGET,
    ]);
    if layout == Layout::Standalone {
        command.args(["--features", "standalone"]);
    }
    if !command.status()?.success() {
        return Err("firmware build failed".into());
    }

    let target_dir = root.join("target");
    let elf = fs::read(target_dir.join(TARGET).join("release").join(FIRMWARE_BIN))?;
    let image = image::Image::from_elf(&elf, layout)?;

    let stem = match layout {
        Layout::Mios32 => FIRMWARE_BIN.to_owned(),
        Layout::Standalone => format!("{FIRMWARE_BIN}-standalone"),
    };
    let mut outputs = vec![
        (
            target_dir.join(format!("{stem}.hex")),
            image.to_intel_hex().into_bytes(),
        ),
        (target_dir.join(format!("{stem}.bin")), image.data.clone()),
    ];
    if layout == Layout::Standalone {
        // cargo's ELF lacks the boot ROM checksum; provide one that has it.
        outputs.push((
            target_dir.join(format!("{stem}.elf")),
            image::with_vector_checksum(&elf)?,
        ));
    }

    println!(
        "firmware ({layout:?} layout): {} bytes at {:#010x}, {:.1}% of the available flash",
        image.data.len(),
        image.base,
        100.0 * image.data.len() as f64 / f64::from(image::FLASH_END - layout.base()),
    );
    for (path, contents) in outputs {
        fs::write(&path, contents)?;
        println!("  {}", path.display());
    }
    Ok(image)
}

fn flash(port: Option<PathBuf>, device_id: u8) -> Result<()> {
    let image = build(Layout::Mios32)?;
    let path = match port {
        Some(path) => path,
        None => midi::find_bootloader_port()?,
    };
    println!("uploading via {}", path.display());
    let mut port = midi::Port::open(&path)?;
    mios32::upload(&mut port, device_id, &image)?;
    println!(
        "done - the bootloader starts the application about 2 s after the upload \
         (remove the J27 hold jumper if it is fitted)"
    );
    Ok(())
}
