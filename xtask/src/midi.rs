//! Minimal raw MIDI access through the ALSA rawmidi character devices
//! (`/dev/snd/midiC<card>D<device>`); no library needed.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use crate::Result;

const SYSEX_START: u8 = 0xF0;
const SYSEX_END: u8 = 0xF7;

/// USB vendor:product id of MIOS32 cores, bootloader and applications alike.
const MIOS32_USB_ID: &str = "16c0:03fe";

/// A raw MIDI device node and the name of its sound card.
pub struct PortInfo {
    pub path: PathBuf,
    pub card_name: String,
    /// `vendor:product` for USB devices, empty otherwise.
    pub usb_id: String,
}

/// Lists all raw MIDI ports of the system.
pub fn list_ports() -> Result<Vec<PortInfo>> {
    let mut ports = Vec::new();
    let Ok(entries) = fs::read_dir("/dev/snd") else {
        return Ok(ports);
    };
    for entry in entries {
        let path = entry?.path();
        let Some(card) = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix("midiC"))
            .and_then(|rest| rest.split_once('D'))
            .map(|(card, _device)| card.to_owned())
        else {
            continue;
        };
        let read = |file: &str| {
            fs::read_to_string(format!("/proc/asound/card{card}/{file}"))
                .map(|text| text.trim().to_owned())
                .unwrap_or_default()
        };
        ports.push(PortInfo {
            path,
            card_name: read("id"),
            usb_id: read("usbid"),
        });
    }
    ports.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(ports)
}

/// Finds the USB MIDI port of a MIOS32 core.
pub fn find_bootloader_port() -> Result<PathBuf> {
    let ports = list_ports()?;
    // By USB id: the card name differs between the bootloader ("Bootloader")
    // and applications ("MIOS32").
    let mut candidates = ports.iter().filter(|port| port.usb_id == MIOS32_USB_ID);
    match (candidates.next(), candidates.next()) {
        (Some(port), None) => Ok(port.path.clone()),
        (Some(_), Some(_)) => Err("several MIOS32 MIDI ports found, pick one with --port".into()),
        (None, _) => Err("no MIOS32 MIDI port found.\n\
             Fit the J27 (bootloader hold) jumper, power-cycle the core and try again,\n\
             or name the port explicitly with --port (see `cargo xtask ports`)."
            .into()),
    }
}

/// An open MIDI port that exchanges complete SysEx messages.
pub struct Port {
    writer: File,
    incoming: Receiver<Vec<u8>>,
}

impl Port {
    pub fn open(path: &Path) -> Result<Self> {
        let writer = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|error| format!("cannot open {}: {error}", path.display()))?;
        let mut reader = writer.try_clone()?;

        // Blocking reads live on their own thread so that waiting for a reply
        // can time out. The thread ends with the process.
        let (sender, incoming) = mpsc::channel();
        thread::spawn(move || {
            let mut parser = SysexParser::default();
            let mut buffer = [0u8; 256];
            while let Ok(count @ 1..) = reader.read(&mut buffer) {
                for &byte in &buffer[..count] {
                    if let Some(message) = parser.push(byte)
                        && sender.send(message).is_err()
                    {
                        return;
                    }
                }
            }
        });
        Ok(Self { writer, incoming })
    }
}

/// Transport used by the upload protocol (a trait so it can be tested).
pub trait SysexIo {
    /// Sends one complete SysEx message (`F0 .. F7`).
    fn send(&mut self, message: &[u8]) -> Result<()>;
    /// Waits for the next complete SysEx message; `None` on timeout.
    fn receive(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>>;
}

impl SysexIo for Port {
    fn send(&mut self, message: &[u8]) -> Result<()> {
        self.writer.write_all(message)?;
        self.writer.flush()?;
        Ok(())
    }

    fn receive(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        let deadline = Instant::now() + timeout;
        match self
            .incoming
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(message) => Ok(Some(message)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err("MIDI port was closed".into()),
        }
    }
}

/// Extracts SysEx messages from a MIDI byte stream.
#[derive(Default)]
struct SysexParser {
    message: Option<Vec<u8>>,
}

impl SysexParser {
    fn push(&mut self, byte: u8) -> Option<Vec<u8>> {
        match byte {
            // Realtime messages may be interleaved anywhere.
            0xF8..=0xFF => None,
            SYSEX_START => {
                self.message = Some(vec![byte]);
                None
            }
            SYSEX_END => {
                let mut message = self.message.take()?;
                message.push(byte);
                Some(message)
            }
            // Any other status byte aborts a running SysEx.
            0x80.. => {
                self.message = None;
                None
            }
            data => {
                if let Some(message) = &mut self.message {
                    message.push(data);
                }
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(stream: &[u8]) -> Vec<Vec<u8>> {
        let mut parser = SysexParser::default();
        stream
            .iter()
            .filter_map(|&byte| parser.push(byte))
            .collect()
    }

    #[test]
    fn sysex_messages_are_extracted_from_the_stream() {
        let stream = [0x90, 60, 100, 0xF0, 1, 0xFE, 2, 0xF7, 0xF8, 0xF0, 3, 0xF7];
        assert_eq!(
            parse(&stream),
            vec![vec![0xF0, 1, 2, 0xF7], vec![0xF0, 3, 0xF7]]
        );
    }

    #[test]
    fn aborted_sysex_is_dropped() {
        assert_eq!(
            parse(&[0xF0, 1, 2, 0x90, 60, 100, 0xF7]),
            Vec::<Vec<u8>>::new()
        );
    }
}
