//! The most recent messages, for the list view.

use core::fmt::{self, Write};

use heapless::Deque;
use neomidibox_midi::Message;

/// Number of messages kept (and lines shown).
pub const LOG_LINES: usize = 6;

/// The most recent messages worth reading.
///
/// Timing clock and active sensing are left out: they would push everything
/// else off the display. A stream of values from one source (a turned knob,
/// a moving pitch wheel) occupies a single line that is updated in place.
#[derive(Debug, Default)]
pub struct EventLog {
    entries: Deque<Message, LOG_LINES>,
}

impl EventLog {
    /// Creates an empty log.
    pub const fn new() -> Self {
        Self {
            entries: Deque::new(),
        }
    }

    /// Records a message.
    pub fn push(&mut self, message: Message) {
        if matches!(message, Message::TimingClock | Message::ActiveSensing) {
            return;
        }
        if let Some(newest) = self.entries.back_mut()
            && is_update_of(&message, newest)
        {
            *newest = message;
            return;
        }
        if self.entries.is_full() {
            self.entries.pop_front();
        }
        // Cannot fail: there is room now.
        let _ = self.entries.push_back(message);
    }

    /// The recorded messages, oldest first.
    pub fn iter(&self) -> impl Iterator<Item = &Message> {
        self.entries.iter()
    }
}

/// Whether `new` is just the next value from the source that sent `old`.
fn is_update_of(new: &Message, old: &Message) -> bool {
    use Message::{
        ChannelPressure, ControlChange, PitchBend, PolyPressure, SongPosition, TimeCodeQuarterFrame,
    };
    match (new, old) {
        (
            ControlChange {
                channel: a,
                controller: x,
                ..
            },
            ControlChange {
                channel: b,
                controller: y,
                ..
            },
        ) => a == b && x == y,
        (
            PolyPressure {
                channel: a,
                note: x,
                ..
            },
            PolyPressure {
                channel: b,
                note: y,
                ..
            },
        ) => a == b && x == y,
        (ChannelPressure { channel: a, .. }, ChannelPressure { channel: b, .. })
        | (PitchBend { channel: a, .. }, PitchBend { channel: b, .. }) => a == b,
        (TimeCodeQuarterFrame(_), TimeCodeQuarterFrame(_)) | (SongPosition(_), SongPosition(_)) => {
            true
        }
        _ => false,
    }
}

/// Characters per line of the list view.
pub const LINE_CHARS: usize = 21;

/// One line of the list view.
pub type Line = heapless::String<LINE_CHARS>;

/// Describes a message in at most [`LINE_CHARS`] characters.
///
/// Channel messages start with the channel number, followed by a three
/// letter kind and the values.
pub fn describe(message: &Message) -> Line {
    let mut line = Line::new();
    // Every format below fits for all possible values; should one ever not,
    // the line is simply cut off.
    let _ = write_description(&mut line, message);
    line
}

fn write_description(line: &mut Line, message: &Message) -> fmt::Result {
    if let Some(channel) = message.channel() {
        write!(line, "{:>2} ", channel.number())?;
    }
    match *message {
        Message::NoteOn { note, velocity, .. } => {
            write!(line, "On  {note:<4} {velocity:>3}")
        }
        Message::NoteOff { note, velocity, .. } => {
            write!(line, "Off {note:<4} {velocity:>3}")
        }
        Message::PolyPressure { note, pressure, .. } => {
            write!(line, "PAT {note:<4} {pressure:>3}")
        }
        Message::ControlChange {
            controller, value, ..
        } => write!(line, "CC  {controller:<4} {value:>3}"),
        Message::ProgramChange { program, .. } => write!(line, "Prg {program}"),
        Message::ChannelPressure { pressure, .. } => write!(line, "CAT      {pressure:>3}"),
        Message::PitchBend { value, .. } => write!(line, "Bnd    {value:>+5}"),
        Message::SystemExclusive { length } => write!(line, "SysEx {length} bytes"),
        Message::TimeCodeQuarterFrame(data) => write!(line, "Timecode {data:02X}"),
        Message::SongPosition(beats) => write!(line, "Song pos {beats}"),
        Message::SongSelect(song) => write!(line, "Song select {song}"),
        Message::TuneRequest => line.write_str("Tune request"),
        Message::TimingClock => line.write_str("Clock"),
        Message::Start => line.write_str("Start"),
        Message::Continue => line.write_str("Continue"),
        Message::Stop => line.write_str("Stop"),
        Message::ActiveSensing => line.write_str("Active sensing"),
        Message::Reset => line.write_str("Reset"),
    }
}

#[cfg(test)]
mod tests {
    use neomidibox_midi::{Channel, Note};

    use super::*;

    fn channel(number: u8) -> Channel {
        Channel::from_status(number - 1)
    }

    fn lines(log: &EventLog) -> Vec<String> {
        log.iter().map(|m| describe(m).to_string()).collect()
    }

    #[test]
    fn descriptions() {
        let text = |m| describe(&m).to_string();
        let (channel, note) = (channel(10), Note::new(61));
        assert_eq!(
            text(Message::NoteOn {
                channel,
                note,
                velocity: 127
            }),
            "10 On  C#4  127"
        );
        assert_eq!(
            text(Message::NoteOff {
                channel,
                note,
                velocity: 0
            }),
            "10 Off C#4    0"
        );
        assert_eq!(
            text(Message::PolyPressure {
                channel,
                note,
                pressure: 9
            }),
            "10 PAT C#4    9"
        );
        assert_eq!(
            text(Message::ControlChange {
                channel,
                controller: 74,
                value: 64
            }),
            "10 CC  74    64"
        );
        assert_eq!(
            text(Message::ProgramChange {
                channel,
                program: 5
            }),
            "10 Prg 5"
        );
        assert_eq!(
            text(Message::ChannelPressure {
                channel,
                pressure: 5
            }),
            "10 CAT        5"
        );
        assert_eq!(
            text(Message::PitchBend {
                channel,
                value: -8192
            }),
            "10 Bnd    -8192"
        );
        assert_eq!(
            text(Message::PitchBend { channel, value: 0 }),
            "10 Bnd       +0"
        );
        assert_eq!(
            text(Message::SystemExclusive { length: 123_456 }),
            "SysEx 123456 bytes"
        );
        assert_eq!(text(Message::SongPosition(16383)), "Song pos 16383");
        assert_eq!(text(Message::Start), "Start");
    }

    #[test]
    fn keeps_the_newest_lines_and_skips_clock() {
        let mut log = EventLog::new();
        for program in 0..10 {
            log.push(Message::TimingClock);
            log.push(Message::ActiveSensing);
            log.push(Message::ProgramChange {
                channel: channel(1),
                program,
            });
        }
        assert_eq!(
            lines(&log),
            [
                " 1 Prg 4", " 1 Prg 5", " 1 Prg 6", " 1 Prg 7", " 1 Prg 8", " 1 Prg 9"
            ]
        );
    }

    #[test]
    fn a_moving_controller_updates_its_line_in_place() {
        let mut log = EventLog::new();
        log.push(Message::Start);
        for value in 0..100 {
            log.push(Message::ControlChange {
                channel: channel(1),
                controller: 1,
                value,
            });
        }
        assert_eq!(lines(&log), ["Start", " 1 CC  1     99"]);
        for value in [10, 20] {
            log.push(Message::ControlChange {
                channel: channel(1),
                controller: 7,
                value,
            });
            log.push(Message::PitchBend {
                channel: channel(1),
                value: 100,
            });
            log.push(Message::PitchBend {
                channel: channel(2),
                value: 100,
            });
        }
        assert_eq!(
            lines(&log),
            [
                " 1 CC  7     10",
                " 1 Bnd     +100",
                " 2 Bnd     +100",
                " 1 CC  7     20",
                " 1 Bnd     +100",
                " 2 Bnd     +100",
            ]
        );
    }
}
