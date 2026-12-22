//! Firmware upload through the MIOS32 bootloader.
//!
//! Protocol (see `bootloader/src/bsl_sysex.c` and `mios32/common/mios32_midi.c`
//! of MIOS32). Every message starts with `F0 00 00 7E 32 <device id>`:
//!
//! * `00 7F`: "reset". An application reboots into the bootloader, the
//!   bootloader itself just leaves its halt state. Both answer with an upload
//!   request `01`.
//! * `02 <address> <length> <payload> <checksum>`: write memory. Address and
//!   length are sent divided by 16 as 4 x 7 bit, the payload as a big-endian
//!   bit stream cut into 7 bit groups. Answered with `0F <checksum>`
//!   (acknowledge) or `0E <error code>`.
//!
//! The bootloader erases a flash sector when a block starting at the sector's
//! first address arrives, so blocks have to be sent in ascending order.

use std::time::Duration;

use crate::Result;
use crate::image::{BLOCK_SIZE, Image};
use crate::midi::SysexIo;

const HEADER: [u8; 5] = [0xF0, 0x00, 0x00, 0x7E, 0x32];
const SYSEX_END: u8 = 0xF7;

const CMD_QUERY: u8 = 0x00;
const CMD_UPLOAD_REQUEST: u8 = 0x01;
const CMD_WRITE: u8 = 0x02;
const CMD_DISACK: u8 = 0x0E;
const CMD_ACK: u8 = 0x0F;
const QUERY_RESET: u8 = 0x7F;

/// The bootloader waits 2 s for traffic after reset.
const UPLOAD_REQUEST_TIMEOUT: Duration = Duration::from_secs(3);
/// Generous: a block may include erasing a 32 KiB sector.
const ACK_TIMEOUT: Duration = Duration::from_secs(3);
const ATTEMPTS: usize = 3;

fn message(device_id: u8, body: &[u8]) -> Vec<u8> {
    let mut message = HEADER.to_vec();
    message.push(device_id);
    message.extend_from_slice(body);
    message.push(SYSEX_END);
    message
}

/// Body (command and arguments) of a message addressed to/from `device_id`.
fn body(message: &[u8], device_id: u8) -> Option<&[u8]> {
    let rest = message.strip_prefix(&HEADER)?.strip_suffix(&[SYSEX_END])?;
    rest.strip_prefix(&[device_id])
}

/// Splits a value that is a multiple of 16 into four 7 bit digits.
fn encode_u32(value: u32) -> [u8; 4] {
    debug_assert_eq!(value % 16, 0);
    [25, 18, 11, 4].map(|shift| ((value >> shift) & 0x7F) as u8)
}

/// Repacks bytes into 7 bit groups, most significant bit first. An incomplete
/// last group is padded with zero bits at the low end.
fn encode_payload(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() * 8 / 7 + 1);
    let (mut accumulator, mut bits) = (0u32, 0u32);
    for &byte in data {
        accumulator = (accumulator << 8) | u32::from(byte);
        bits += 8;
        while bits >= 7 {
            bits -= 7;
            out.push(((accumulator >> bits) & 0x7F) as u8);
        }
    }
    if bits > 0 {
        out.push(((accumulator << (7 - bits)) & 0x7F) as u8);
    }
    out
}

fn checksum(bytes: &[u8]) -> u8 {
    bytes
        .iter()
        .fold(0u8, |sum, byte| sum.wrapping_add(*byte))
        .wrapping_neg()
        & 0x7F
}

/// Builds a write command and returns it together with its checksum.
fn write_message(device_id: u8, address: u32, data: &[u8]) -> (Vec<u8>, u8) {
    let mut body = vec![CMD_WRITE];
    body.extend_from_slice(&encode_u32(address));
    body.extend_from_slice(&encode_u32(data.len() as u32));
    body.extend_from_slice(&encode_payload(data));
    let checksum = checksum(&body[1..]);
    body.push(checksum);
    (message(device_id, &body), checksum)
}

fn disack_reason(code: u8) -> &'static str {
    match code {
        0x01 => "fewer bytes received than announced",
        0x02 => "more bytes received than announced",
        0x03 => "checksum mismatch",
        0x04 => "flash write failed",
        0x05 => "write access denied",
        0x06 => "MIDI timeout",
        0x08 => "address outside of the writable range",
        0x09 => "address not aligned",
        0x0E => "write command not accepted - the core is not in bootloader mode",
        _ => "unknown error code",
    }
}

/// Waits for a message of this device that `accept` recognises.
fn wait_for<T>(
    io: &mut dyn SysexIo,
    device_id: u8,
    timeout: Duration,
    mut accept: impl FnMut(&[u8]) -> Option<T>,
) -> Result<Option<T>> {
    // Unrelated messages (debug output of an application, ...) are skipped;
    // each one restarts the timeout, which is fine for this purpose.
    while let Some(message) = io.receive(timeout)? {
        if let Some(result) = body(&message, device_id).and_then(&mut accept) {
            return Ok(Some(result));
        }
    }
    Ok(None)
}

/// Asks for bootloader mode and waits for the upload request.
fn request_upload(io: &mut dyn SysexIo, device_id: u8) -> Result<bool> {
    io.send(&message(device_id, &[CMD_QUERY, QUERY_RESET]))?;
    let requested = wait_for(io, device_id, UPLOAD_REQUEST_TIMEOUT, |body| {
        (body == [CMD_UPLOAD_REQUEST]).then_some(())
    })?;
    Ok(requested.is_some())
}

/// Uploads `image` and releases the bootloader afterwards.
pub fn upload(io: &mut dyn SysexIo, device_id: u8, image: &Image) -> Result<()> {
    if !request_upload(io, device_id)? {
        return Err("the core did not send an upload request.\n\
             Is it in bootloader mode (J27 hold jumper fitted, then power-cycled)\n\
             and is this the right MIDI port?"
            .into());
    }

    let blocks = image.data.len() / BLOCK_SIZE;
    for (index, block) in image.data.chunks(BLOCK_SIZE).enumerate() {
        let address = image.base + (index * BLOCK_SIZE) as u32;
        write_block(io, device_id, address, block)?;
        eprint!("\r  block {}/{blocks}", index + 1);
    }
    eprintln!();

    // Leave the halt state the bootloader entered with the first write, so
    // that it starts the application.
    if !request_upload(io, device_id)? {
        eprintln!(
            "warning: no reply to the final reset request; power-cycle the core if it does not start"
        );
    }
    Ok(())
}

fn write_block(io: &mut dyn SysexIo, device_id: u8, address: u32, block: &[u8]) -> Result<()> {
    let (message, checksum) = write_message(device_id, address, block);
    let mut last_error = String::new();
    for _ in 0..ATTEMPTS {
        io.send(&message)?;
        let reply = wait_for(io, device_id, ACK_TIMEOUT, |body| match *body {
            [CMD_ACK, argument] => Some(Ok(argument)),
            [CMD_DISACK, code] => Some(Err(code)),
            _ => None,
        })?;
        last_error = match reply {
            Some(Ok(received)) if received == checksum => return Ok(()),
            Some(Ok(received)) => {
                format!("acknowledged with checksum {received:#04x}, expected {checksum:#04x}")
            }
            Some(Err(code)) => format!("{} (code {code:#04x})", disack_reason(code)),
            None => "no reply".to_owned(),
        };
    }
    Err(format!("writing block at {address:#010x} failed: {last_error}").into())
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    /// Model of the receiving side, transcribed from MIOS32's
    /// `BSL_SYSEX_Cmd_WriteMem` / `BSL_SYSEX_RecAddrAndLen` (not derived from
    /// the encoder above, so that the two can be checked against each other).
    #[derive(Default)]
    struct Bootloader {
        memory: Vec<(u32, Vec<u8>)>,
        replies: VecDeque<Vec<u8>>,
        halted: bool,
        reject_next_write: bool,
    }

    impl Bootloader {
        fn write_mem(&mut self, bytes: &[u8]) -> std::result::Result<u8, u8> {
            let (mut address, mut length) = (0u32, 0u32);
            let mut checksum = 0u8;
            let mut received_checksum = None;
            let mut data = Vec::new();
            let (mut value8, mut bit_ctr8) = (0u8, 0);
            let mut overflow = false;

            for (index, &midi_in) in bytes.iter().enumerate() {
                if index < 4 {
                    checksum = checksum.wrapping_add(midi_in);
                    address = (address << 7) | (u32::from(midi_in & 0x7F) << 4);
                } else if index < 8 {
                    checksum = checksum.wrapping_add(midi_in);
                    length = (length << 7) | (u32::from(midi_in & 0x7F) << 4);
                } else if (data.len() as u32) < length {
                    checksum = checksum.wrapping_add(midi_in);
                    let mut value7 = midi_in;
                    for _ in 0..7 {
                        value8 = (value8 << 1) | u8::from(value7 & 0x40 != 0);
                        value7 <<= 1;
                        bit_ctr8 += 1;
                        if bit_ctr8 >= 8 {
                            bit_ctr8 = 0;
                            if (data.len() as u32) < length {
                                data.push(value8);
                            }
                        }
                    }
                } else if received_checksum.is_none() {
                    received_checksum = Some(midi_in);
                } else {
                    overflow = true;
                }
            }

            if (data.len() as u32) < length {
                return Err(0x01);
            }
            if overflow {
                return Err(0x02);
            }
            let expected = checksum.wrapping_neg() & 0x7F;
            if received_checksum != Some(expected) {
                return Err(0x03);
            }
            // LPC17xx IAP: 256 byte aligned destination, fixed block sizes.
            if address % 256 != 0 || ![256, 512, 1024].contains(&length) {
                return Err(0x04);
            }
            if !(0x4000..0x8_0000).contains(&address) {
                return Err(0x08);
            }
            self.halted = true;
            self.memory.push((address, data));
            Ok(expected)
        }
    }

    impl SysexIo for Bootloader {
        fn send(&mut self, message: &[u8]) -> Result<()> {
            let body = body(message, 0).expect("well-formed message for device 0");
            match body {
                [CMD_QUERY, QUERY_RESET] => {
                    self.halted = false;
                    self.replies
                        .push_back(super::message(0, &[CMD_UPLOAD_REQUEST]));
                }
                [CMD_WRITE, rest @ ..] => {
                    assert!(
                        rest.iter().all(|byte| *byte < 0x80),
                        "data bytes must be 7 bit"
                    );
                    let reply = match self.write_mem(rest) {
                        Ok(_) if self.reject_next_write => {
                            // Simulated transmission error: nothing is stored.
                            self.reject_next_write = false;
                            self.memory.pop();
                            vec![CMD_DISACK, 0x03]
                        }
                        Ok(checksum) => vec![CMD_ACK, checksum],
                        Err(code) => vec![CMD_DISACK, code],
                    };
                    self.replies.push_back(super::message(0, &reply));
                }
                other => panic!("unexpected command {other:02x?}"),
            }
            Ok(())
        }

        fn receive(&mut self, _timeout: Duration) -> Result<Option<Vec<u8>>> {
            Ok(self.replies.pop_front())
        }
    }

    fn test_image(len: usize) -> Image {
        Image {
            base: 0x4000,
            data: (0..len).map(|i| (i * 7 + i / 256) as u8).collect(),
        }
    }

    #[test]
    fn address_and_length_encoding_matches_the_documented_layout() {
        // 0x4000 / 16 = 0x400 -> 7 bit digits 00 00 08 00.
        assert_eq!(encode_u32(0x4000), [0x00, 0x00, 0x08, 0x00]);
        assert_eq!(encode_u32(256), [0x00, 0x00, 0x00, 0x10]);
        assert_eq!(encode_u32(0x0007_FF00), [0x00, 0x01, 0x7F, 0x70]);
    }

    #[test]
    fn payload_is_a_big_endian_bit_stream_in_7_bit_groups() {
        // 0xFF 0x00 = 1111111 1000000 00(00000)
        assert_eq!(encode_payload(&[0xFF, 0x00]), [0x7F, 0x40, 0x00]);
        // 0x01 = 0000000 1(000000)
        assert_eq!(encode_payload(&[0x01]), [0x00, 0x40]);
        assert_eq!(encode_payload(&[0u8; 256]).len(), 293);
    }

    #[test]
    fn upload_arrives_intact_in_ascending_blocks() {
        let image = test_image(3 * 256);
        let mut bootloader = Bootloader::default();

        upload(&mut bootloader, 0, &image).unwrap();

        let addresses: Vec<u32> = bootloader
            .memory
            .iter()
            .map(|(address, _)| *address)
            .collect();
        assert_eq!(addresses, [0x4000, 0x4100, 0x4200]);
        let received: Vec<u8> = bootloader
            .memory
            .iter()
            .flat_map(|(_, data)| data.clone())
            .collect();
        assert_eq!(received, image.data);
        assert!(
            !bootloader.halted,
            "bootloader must be released to start the application"
        );
    }

    #[test]
    fn a_rejected_block_is_sent_again() {
        let image = test_image(256);
        let mut bootloader = Bootloader {
            reject_next_write: true,
            ..Default::default()
        };

        upload(&mut bootloader, 0, &image).unwrap();

        assert_eq!(bootloader.memory, [(0x4000, image.data.clone())]);
    }

    #[test]
    fn a_silent_port_is_reported() {
        struct Silent;
        impl SysexIo for Silent {
            fn send(&mut self, _message: &[u8]) -> Result<()> {
                Ok(())
            }
            fn receive(&mut self, _timeout: Duration) -> Result<Option<Vec<u8>>> {
                Ok(None)
            }
        }

        let error = upload(&mut Silent, 0, &test_image(256)).unwrap_err();
        assert!(error.to_string().contains("upload request"));
    }

    #[test]
    fn messages_of_other_devices_are_ignored() {
        assert_eq!(body(&message(3, &[CMD_ACK, 1]), 0), None);
        assert_eq!(body(&message(3, &[CMD_ACK, 1]), 3), Some(&[CMD_ACK, 1][..]));
    }
}
