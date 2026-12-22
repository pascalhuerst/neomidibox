//! Byte stream parser.

use crate::{Channel, Message, Note};

const SYSEX_START: u8 = 0xF0;
const SYSEX_END: u8 = 0xF7;

/// Turns the bytes of a MIDI stream into [`Message`]s.
///
/// Handles running status, realtime messages interleaved anywhere (even
/// inside other messages) and system exclusive messages of any length.
/// Malformed input is skipped; the parser re-synchronises on the next
/// status byte.
#[derive(Clone, Debug, Default)]
pub struct Parser {
    /// Status the next data bytes belong to; 0 if there is none.
    status: u8,
    data: [u8; 2],
    data_len: usize,
    /// Data bytes of the system exclusive message in progress.
    sysex_len: Option<usize>,
}

impl Parser {
    /// Creates a parser waiting for a status byte.
    pub const fn new() -> Self {
        Self {
            status: 0,
            data: [0; 2],
            data_len: 0,
            sysex_len: None,
        }
    }

    /// Consumes one byte; returns the message it completes, if any.
    pub fn feed(&mut self, byte: u8) -> Option<Message> {
        match byte {
            // System realtime: single byte, does not disturb anything.
            0xF8 => Some(Message::TimingClock),
            0xFA => Some(Message::Start),
            0xFB => Some(Message::Continue),
            0xFC => Some(Message::Stop),
            0xFE => Some(Message::ActiveSensing),
            0xFF => Some(Message::Reset),
            0xF9 | 0xFD => None, // undefined realtime

            0x80.. => self.status_byte(byte),
            _ => self.data_byte(byte),
        }
    }

    fn status_byte(&mut self, status: u8) -> Option<Message> {
        // Any status byte ends a system exclusive message in progress.
        let finished_sysex = self
            .sysex_len
            .take()
            .map(|length| Message::SystemExclusive { length });

        self.data_len = 0;
        match status {
            SYSEX_START => {
                self.status = 0;
                self.sysex_len = Some(0);
            }
            // The regular end of a system exclusive message.
            SYSEX_END => self.status = 0,
            0xF6 => {
                self.status = 0;
                return Some(Message::TuneRequest);
            }
            // Undefined system common messages cancel running status.
            0xF4 | 0xF5 => self.status = 0,
            _ => self.status = status,
        }
        finished_sysex
    }

    fn data_byte(&mut self, byte: u8) -> Option<Message> {
        if let Some(length) = &mut self.sysex_len {
            *length += 1;
            return None;
        }
        if self.status == 0 {
            return None; // data without status: noise or unsupported message
        }

        self.data[self.data_len] = byte;
        self.data_len += 1;
        if self.data_len < Self::data_bytes(self.status) {
            return None;
        }
        self.data_len = 0;

        let [first, second] = self.data;
        let channel = Channel::from_status(self.status);
        let message = match self.status & 0xF0 {
            0x80 => Message::NoteOff {
                channel,
                note: Note::new(first),
                velocity: second,
            },
            // "Note on" with velocity 0 means note off (used together with
            // running status to save bytes).
            0x90 if second == 0 => Message::NoteOff {
                channel,
                note: Note::new(first),
                velocity: 0,
            },
            0x90 => Message::NoteOn {
                channel,
                note: Note::new(first),
                velocity: second,
            },
            0xA0 => Message::PolyPressure {
                channel,
                note: Note::new(first),
                pressure: second,
            },
            0xB0 => Message::ControlChange {
                channel,
                controller: first,
                value: second,
            },
            0xC0 => Message::ProgramChange {
                channel,
                program: first,
            },
            0xD0 => Message::ChannelPressure {
                channel,
                pressure: first,
            },
            0xE0 => Message::PitchBend {
                channel,
                value: (i16::from(second) << 7 | i16::from(first)) - 8192,
            },
            _ => {
                // System common: no running status.
                let status = core::mem::take(&mut self.status);
                match status {
                    0xF1 => Message::TimeCodeQuarterFrame(first),
                    0xF2 => Message::SongPosition(u16::from(second) << 7 | u16::from(first)),
                    _ => Message::SongSelect(first), // 0xF3
                }
            }
        };
        Some(message)
    }

    /// Number of data bytes following a status byte.
    const fn data_bytes(status: u8) -> usize {
        match status {
            0xC0..=0xDF | 0xF1 | 0xF3 => 1,
            _ => 2,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(bytes: &[u8]) -> Vec<Message> {
        let mut parser = Parser::new();
        bytes.iter().filter_map(|&b| parser.feed(b)).collect()
    }

    fn channel(number: u8) -> Channel {
        Channel::from_status(number - 1)
    }

    #[test]
    fn channel_voice_messages() {
        assert_eq!(
            parse(&[
                0x90, 60, 100, 0x81, 60, 64, 0xA2, 61, 5, 0xB3, 7, 127, 0xC4, 9, 0xD5, 33, 0xEF,
                0x00, 0x40,
            ]),
            [
                Message::NoteOn {
                    channel: channel(1),
                    note: Note::new(60),
                    velocity: 100
                },
                Message::NoteOff {
                    channel: channel(2),
                    note: Note::new(60),
                    velocity: 64
                },
                Message::PolyPressure {
                    channel: channel(3),
                    note: Note::new(61),
                    pressure: 5
                },
                Message::ControlChange {
                    channel: channel(4),
                    controller: 7,
                    value: 127
                },
                Message::ProgramChange {
                    channel: channel(5),
                    program: 9
                },
                Message::ChannelPressure {
                    channel: channel(6),
                    pressure: 33
                },
                Message::PitchBend {
                    channel: channel(16),
                    value: 0
                },
            ]
        );
    }

    #[test]
    fn pitch_bend_range() {
        let value = |lsb, msb| match parse(&[0xE0, lsb, msb])[0] {
            Message::PitchBend { value, .. } => value,
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(value(0x00, 0x00), -8192);
        assert_eq!(value(0x7F, 0x7F), 8191);
    }

    #[test]
    fn running_status_repeats_the_last_status() {
        let c = channel(1);
        assert_eq!(
            parse(&[0x90, 60, 100, 64, 90, 60, 0, 0xC0, 1, 2]),
            [
                Message::NoteOn {
                    channel: c,
                    note: Note::new(60),
                    velocity: 100
                },
                Message::NoteOn {
                    channel: c,
                    note: Note::new(64),
                    velocity: 90
                },
                Message::NoteOff {
                    channel: c,
                    note: Note::new(60),
                    velocity: 0
                },
                Message::ProgramChange {
                    channel: c,
                    program: 1
                },
                Message::ProgramChange {
                    channel: c,
                    program: 2
                },
            ]
        );
    }

    #[test]
    fn realtime_bytes_may_appear_inside_other_messages() {
        let c = channel(1);
        assert_eq!(
            parse(&[0x90, 60, 0xF8, 100, 0xFA, 0xF0, 1, 0xF8, 2, 0xF7, 0xFC]),
            [
                Message::TimingClock,
                Message::NoteOn {
                    channel: c,
                    note: Note::new(60),
                    velocity: 100
                },
                Message::Start,
                Message::TimingClock,
                Message::SystemExclusive { length: 2 },
                Message::Stop,
            ]
        );
    }

    #[test]
    fn system_common_messages_cancel_running_status() {
        assert_eq!(
            parse(&[
                0x90, 60, 100, 0xF2, 0x01, 0x02, 61, 100, 0xF3, 5, 0xF6, 0xF1, 0x23
            ]),
            [
                Message::NoteOn {
                    channel: channel(1),
                    note: Note::new(60),
                    velocity: 100
                },
                Message::SongPosition(0x101),
                // "61, 100" has no status any more and is dropped.
                Message::SongSelect(5),
                Message::TuneRequest,
                Message::TimeCodeQuarterFrame(0x23),
            ]
        );
    }

    #[test]
    fn sysex_cut_short_by_another_status_is_still_reported() {
        assert_eq!(
            parse(&[0xF0, 1, 2, 3, 0x90, 60, 100]),
            [
                Message::SystemExclusive { length: 3 },
                Message::NoteOn {
                    channel: channel(1),
                    note: Note::new(60),
                    velocity: 100
                },
            ]
        );
    }

    #[test]
    fn garbage_before_the_first_status_is_ignored() {
        assert_eq!(parse(&[1, 2, 3, 0xF7, 0xF4, 9, 0xF9, 0xFD]), []);
    }

    #[test]
    fn an_interrupted_message_does_not_leak_into_the_next() {
        // Note-on missing its velocity, followed by a complete one.
        assert_eq!(
            parse(&[0x90, 60, 0x90, 62, 100]),
            [Message::NoteOn {
                channel: channel(1),
                note: Note::new(62),
                velocity: 100
            }]
        );
    }
}
