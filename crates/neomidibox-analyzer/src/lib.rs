//! MIDI monitor application.
//!
//! Feed it the messages arriving on a MIDI cable and it draws what is going
//! on onto a 768 x 64 pixel canvas (six 128 x 64 panels in a row):
//!
//! | Panel | Contents                                                     |
//! |-------|--------------------------------------------------------------|
//! | 1     | MIDI clock: tempo, transport state, beat, channel activity   |
//! | 2     | Chord formed by the held notes, and the notes themselves     |
//! | 3 - 5 | Keyboard of all 128 notes with a piano roll scrolling upward |
//! | 6     | The most recent messages as text                             |
//!
//! The crate is hardware independent: time comes in as microsecond
//! timestamps and the picture goes to any `embedded-graphics` draw target.

#![cfg_attr(not(test), no_std)]

mod chord;
mod clock;
mod log;
mod notes;
mod render;

pub use chord::Chord;
pub use clock::{ClockTracker, Transport};
pub use log::EventLog;
pub use notes::NoteSet;

use neomidibox_midi::{Channel, Message, Note};

/// Width of the canvas [`Analyzer::render`] draws on.
pub const WIDTH: u32 = 768;
/// Height of the canvas [`Analyzer::render`] draws on.
pub const HEIGHT: u32 = 64;

/// Rows (pixels) of piano roll history.
const ROLL_ROWS: usize = 50;
/// Time covered by one piano roll row.
const ROLL_ROW_US: u32 = 40_000;
/// A channel counts as active for this long after a message.
const ACTIVITY_US: u32 = 120_000;
/// Delay before the chord display follows newly pressed keys: long enough
/// for the fingers of one chord to land.
const CHORD_SETTLE_PRESS_US: u32 = 30_000;
/// Delay before the chord display follows released keys: long enough for a
/// whole chord to be let go without showing its fragments.
const CHORD_SETTLE_RELEASE_US: u32 = 180_000;

/// State of the analyzer.
///
/// All timestamps are microseconds from a free running 32 bit counter; they
/// may wrap around. [`tick`](Self::tick) must be called regularly (at least
/// every few hundred milliseconds, normally once per frame).
pub struct Analyzer {
    clock: ClockTracker,
    /// Held notes per channel.
    held: [NoteSet; Channel::COUNT],
    /// Notes that were held at any time during the current roll row.
    row_notes: NoteSet,
    /// Piano roll history; `roll[roll_head]` is the newest row.
    roll: [NoteSet; ROLL_ROWS],
    roll_head: usize,
    last_row_at: Option<u32>,
    chord: Option<Chord>,
    /// When the chord display is to be brought up to date.
    chord_due: Option<u32>,
    /// Time of the last message per channel, while it counts as active.
    activity: [Option<u32>; Channel::COUNT],
    log: EventLog,
}

impl Analyzer {
    /// Creates an analyzer that has not seen anything yet.
    pub const fn new() -> Self {
        Self {
            clock: ClockTracker::new(),
            held: [NoteSet::EMPTY; Channel::COUNT],
            row_notes: NoteSet::EMPTY,
            roll: [NoteSet::EMPTY; ROLL_ROWS],
            roll_head: 0,
            last_row_at: None,
            chord: None,
            chord_due: None,
            activity: [None; Channel::COUNT],
            log: EventLog::new(),
        }
    }

    /// Processes a message received at `timestamp_us`.
    pub fn handle(&mut self, timestamp_us: u32, message: Message) {
        if let Some(channel) = message.channel() {
            self.activity[channel.index()] = Some(timestamp_us);
        }
        self.log.push(message);

        match message {
            Message::TimingClock => self.clock.pulse(timestamp_us),
            Message::Start => self.clock.start(),
            Message::Continue => self.clock.resume(),
            Message::Stop => self.clock.stop(),
            Message::NoteOn { channel, note, .. } => {
                self.held[channel.index()].insert(note);
                self.row_notes.insert(note);
                self.schedule_chord(timestamp_us, CHORD_SETTLE_PRESS_US);
            }
            Message::NoteOff { channel, note, .. } => {
                self.held[channel.index()].remove(note);
                self.schedule_chord(timestamp_us, CHORD_SETTLE_RELEASE_US);
            }
            // "All sound off" and "all notes off" (and the mode messages
            // above them, which imply the latter).
            Message::ControlChange {
                channel,
                controller: 120 | 123..=127,
                ..
            } => {
                self.held[channel.index()] = NoteSet::EMPTY;
            }
            Message::Reset => {
                self.held = [NoteSet::EMPTY; Channel::COUNT];
            }
            _ => {}
        }
    }

    /// Advances everything that depends on the passage of time.
    pub fn tick(&mut self, now_us: u32) {
        self.clock.expire(now_us);

        for activity in &mut self.activity {
            if activity.is_some_and(|at| now_us.wrapping_sub(at) > ACTIVITY_US) {
                *activity = None;
            }
        }

        if self.chord_due.is_some_and(|due| is_reached(now_us, due)) {
            self.chord_due = None;
            // With all keys up, the last chord stays on display.
            let held = self.held_notes();
            if !held.is_empty() {
                self.chord = Chord::detect(held);
            }
        }

        let last_row_at = *self.last_row_at.get_or_insert(now_us);
        let rows = (now_us.wrapping_sub(last_row_at) / ROLL_ROW_US) as usize;
        for _ in 0..rows.min(ROLL_ROWS) {
            self.roll_head = (self.roll_head + 1) % ROLL_ROWS;
            self.roll[self.roll_head] = self.row_notes.union(self.held_notes());
            self.row_notes = NoteSet::EMPTY;
        }
        self.last_row_at = Some(last_row_at.wrapping_add(rows as u32 * ROLL_ROW_US));
    }

    fn schedule_chord(&mut self, now_us: u32, delay_us: u32) {
        self.chord_due = Some(now_us.wrapping_add(delay_us));
    }

    /// The MIDI clock as observed so far.
    pub fn clock(&self) -> &ClockTracker {
        &self.clock
    }

    /// Notes currently held on any channel.
    pub fn held_notes(&self) -> NoteSet {
        self.held
            .iter()
            .fold(NoteSet::EMPTY, |all, &channel| all.union(channel))
    }

    /// The chord on display: the one formed by the held notes or, with no
    /// keys held, the one played last.
    pub fn chord(&self) -> Option<&Chord> {
        self.chord.as_ref()
    }

    /// The most recent messages.
    pub fn log(&self) -> &EventLog {
        &self.log
    }

    /// Whether `channel` received something a moment ago or holds notes.
    pub fn is_channel_active(&self, channel: usize) -> bool {
        self.activity[channel].is_some() || !self.held[channel].is_empty()
    }

    /// Piano roll row `age` rows back in time (0 is the newest).
    fn roll_row(&self, age: usize) -> NoteSet {
        self.roll[(self.roll_head + ROLL_ROWS - age % ROLL_ROWS) % ROLL_ROWS]
    }

    /// Whether `note` is held on any channel.
    pub fn is_held(&self, note: Note) -> bool {
        self.held_notes().contains(note)
    }
}

impl Default for Analyzer {
    fn default() -> Self {
        Self::new()
    }
}

/// Wrap-safe "has `deadline` passed" for microsecond timestamps.
fn is_reached(now: u32, deadline: u32) -> bool {
    now.wrapping_sub(deadline) < u32::MAX / 2
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(number: u8) -> Channel {
        Channel::from_status(number - 1)
    }

    fn on(ch: u8, note: u8) -> Message {
        Message::NoteOn {
            channel: channel(ch),
            note: Note::new(note),
            velocity: 100,
        }
    }

    fn off(ch: u8, note: u8) -> Message {
        Message::NoteOff {
            channel: channel(ch),
            note: Note::new(note),
            velocity: 0,
        }
    }

    fn chord_name(analyzer: &Analyzer) -> String {
        analyzer.chord().map(Chord::to_string).unwrap_or_default()
    }

    #[test]
    fn chord_follows_pressed_keys_and_outlives_their_release() {
        let mut a = Analyzer::new();
        a.tick(0);
        for note in [60, 64, 67] {
            a.handle(1_000, on(1, note));
        }
        a.tick(10_000);
        assert_eq!(chord_name(&a), "", "still settling");
        a.tick(40_000);
        assert_eq!(chord_name(&a), "C");

        // Fingers leave one after the other: no "C5" or "C" fragments.
        a.handle(500_000, off(1, 64));
        a.tick(520_000);
        a.handle(530_000, off(1, 60));
        a.tick(560_000);
        a.handle(570_000, off(1, 67));
        a.tick(1_000_000);
        assert_eq!(chord_name(&a), "C");
        assert!(a.held_notes().is_empty());

        // A key released for good does change the chord.
        for note in [57, 60, 64, 67] {
            a.handle(2_000_000, on(1, note));
        }
        a.tick(2_100_000);
        assert_eq!(chord_name(&a), "Am7");
        a.handle(2_200_000, off(1, 67));
        a.tick(2_500_000);
        assert_eq!(chord_name(&a), "Am");
    }

    #[test]
    fn the_same_note_on_two_channels_is_held_until_both_release_it() {
        let mut a = Analyzer::new();
        a.handle(0, on(1, 60));
        a.handle(0, on(2, 60));
        a.handle(0, off(1, 60));
        assert!(a.is_held(Note::new(60)));
        a.handle(0, off(2, 60));
        assert!(!a.is_held(Note::new(60)));
    }

    #[test]
    fn all_notes_off_releases_one_channel() {
        let mut a = Analyzer::new();
        a.handle(0, on(1, 60));
        a.handle(0, on(2, 62));
        a.handle(
            0,
            Message::ControlChange {
                channel: channel(1),
                controller: 123,
                value: 0,
            },
        );
        assert_eq!(
            a.held_notes().iter().map(Note::number).collect::<Vec<_>>(),
            [62]
        );
    }

    #[test]
    fn piano_roll_records_held_and_very_short_notes() {
        let mut a = Analyzer::new();
        a.tick(0);
        a.handle(1_000, on(1, 60));
        // Pressed and released within a single row.
        a.handle(2_000, on(1, 72));
        a.handle(3_000, off(1, 72));
        a.tick(ROLL_ROW_US);
        a.tick(3 * ROLL_ROW_US);

        let row = |age| a.roll_row(age).iter().map(Note::number).collect::<Vec<_>>();
        assert_eq!(row(0), [60]);
        assert_eq!(row(1), [60]);
        assert_eq!(row(2), [60, 72]);
        assert_eq!(row(3), []);
    }

    #[test]
    fn channel_activity_fades() {
        let mut a = Analyzer::new();
        a.handle(
            1_000,
            Message::ProgramChange {
                channel: channel(3),
                program: 1,
            },
        );
        a.tick(50_000);
        assert!(a.is_channel_active(2));
        assert!(!a.is_channel_active(0));
        a.tick(1_000 + ACTIVITY_US + 1);
        assert!(!a.is_channel_active(2));
    }

    #[test]
    fn timestamps_may_wrap_around() {
        let mut a = Analyzer::new();
        let start = u32::MAX - 100_000;
        a.tick(start);
        for note in [60, 63, 67] {
            a.handle(start.wrapping_add(90_000), on(1, note));
        }
        a.tick(start.wrapping_add(200_000));
        assert_eq!(chord_name(&a), "Cm");
        // 200 ms are five rows; the tick before the notes left none.
        assert_eq!(a.roll_row(0).len(), 3);
        assert!(a.roll_row(5).is_empty());
    }
}
