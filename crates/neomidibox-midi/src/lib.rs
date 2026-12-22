//! MIDI 1.0 messages and a parser for the serial byte stream.
//!
//! Hardware independent and allocation free.

#![cfg_attr(not(test), no_std)]

mod note;
mod parser;

pub use note::{Note, pitch_class_name};
pub use parser::Parser;

/// A MIDI channel, 0..=15 (shown to humans as 1..=16).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Channel(u8);

impl Channel {
    /// Number of MIDI channels.
    pub const COUNT: usize = 16;

    /// Channel from the low nibble of a status byte.
    pub const fn from_status(status: u8) -> Self {
        Self(status & 0x0F)
    }

    /// Zero based index, 0..=15.
    pub const fn index(self) -> usize {
        self.0 as usize
    }

    /// Channel number as musicians count, 1..=16.
    pub const fn number(self) -> u8 {
        self.0 + 1
    }
}

/// A complete MIDI message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// Key released. A note-on with velocity 0 is reported as this, too.
    NoteOff {
        /// Channel.
        channel: Channel,
        /// Key.
        note: Note,
        /// Release velocity, 0..=127.
        velocity: u8,
    },
    /// Key pressed.
    NoteOn {
        /// Channel.
        channel: Channel,
        /// Key.
        note: Note,
        /// Velocity, 1..=127.
        velocity: u8,
    },
    /// Polyphonic key pressure (aftertouch per key).
    PolyPressure {
        /// Channel.
        channel: Channel,
        /// Key.
        note: Note,
        /// Pressure, 0..=127.
        pressure: u8,
    },
    /// Controller moved.
    ControlChange {
        /// Channel.
        channel: Channel,
        /// Controller number, 0..=127.
        controller: u8,
        /// Value, 0..=127.
        value: u8,
    },
    /// Program (patch) selected.
    ProgramChange {
        /// Channel.
        channel: Channel,
        /// Program number, 0..=127.
        program: u8,
    },
    /// Channel pressure (aftertouch for the whole channel).
    ChannelPressure {
        /// Channel.
        channel: Channel,
        /// Pressure, 0..=127.
        pressure: u8,
    },
    /// Pitch wheel.
    PitchBend {
        /// Channel.
        channel: Channel,
        /// Deflection, -8192..=8191; 0 is the centre.
        value: i16,
    },
    /// A system exclusive message ended; its contents are not kept.
    SystemExclusive {
        /// Number of data bytes between `F0` and `F7`.
        length: usize,
    },
    /// MIDI time code quarter frame.
    TimeCodeQuarterFrame(u8),
    /// Song position in MIDI beats (sixteenth notes) since the start.
    SongPosition(u16),
    /// Song selected.
    SongSelect(u8),
    /// Request to tune oscillators.
    TuneRequest,
    /// Timing clock, sent 24 times per quarter note.
    TimingClock,
    /// Start playing from the beginning.
    Start,
    /// Continue playing from the current position.
    Continue,
    /// Stop playing.
    Stop,
    /// Keep-alive sent by some devices every 300 ms.
    ActiveSensing,
    /// System reset.
    Reset,
}

impl Message {
    /// The channel of a channel voice message.
    pub const fn channel(&self) -> Option<Channel> {
        match *self {
            Message::NoteOff { channel, .. }
            | Message::NoteOn { channel, .. }
            | Message::PolyPressure { channel, .. }
            | Message::ControlChange { channel, .. }
            | Message::ProgramChange { channel, .. }
            | Message::ChannelPressure { channel, .. }
            | Message::PitchBend { channel, .. } => Some(channel),
            _ => None,
        }
    }

    /// Whether this is a system realtime message (clock, transport, ...).
    pub const fn is_realtime(&self) -> bool {
        matches!(
            self,
            Message::TimingClock
                | Message::Start
                | Message::Continue
                | Message::Stop
                | Message::ActiveSensing
                | Message::Reset
        )
    }
}
