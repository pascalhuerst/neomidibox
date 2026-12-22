//! Drawing the analyzer state.

use core::fmt::Write;

use embedded_graphics::mono_font::ascii::{FONT_4X6, FONT_6X10, FONT_10X20};
use embedded_graphics::mono_font::{MonoFont, MonoTextStyle};
use embedded_graphics::pixelcolor::BinaryColor;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::{PrimitiveStyle, Rectangle};
use embedded_graphics::text::{Alignment, Text};
use neomidibox_midi::{Channel, Note};

use crate::log::{LINE_CHARS, LOG_LINES, describe};
use crate::{Analyzer, ROLL_ROWS, Transport};

/// Width of one display panel; the layout is arranged in panels.
const PANEL: i32 = 128;

const CLOCK_X: i32 = 0;
const CHORD_X: i32 = PANEL;
const KEYS_X: i32 = 2 * PANEL;
const LOG_X: i32 = 5 * PANEL;

/// Width of a key: three panels show all 128 notes.
const KEY_PITCH: i32 = 3;
/// Lit columns of a key; the rest is the gap to its neighbour.
const KEY_BODY: u32 = 2;
/// The piano roll occupies the rows above this one.
const ROLL_BOTTOM: i32 = ROLL_ROWS as i32 - 1;
const KEYBOARD_TOP: i32 = 51;
const BLACK_KEY_BOTTOM: i32 = 58;
const KEYBOARD_BOTTOM: i32 = 63;

const ON: BinaryColor = BinaryColor::On;

fn text_style(font: &'static MonoFont<'static>) -> MonoTextStyle<'static, BinaryColor> {
    MonoTextStyle::new(font, ON)
}

fn fill_rect<D>(target: &mut D, x: i32, y: i32, width: u32, height: u32) -> Result<(), D::Error>
where
    D: DrawTarget<Color = BinaryColor>,
{
    Rectangle::new(Point::new(x, y), Size::new(width, height))
        .into_styled(PrimitiveStyle::with_fill(ON))
        .draw(target)
}

fn stroke_rect<D>(target: &mut D, x: i32, y: i32, width: u32, height: u32) -> Result<(), D::Error>
where
    D: DrawTarget<Color = BinaryColor>,
{
    Rectangle::new(Point::new(x, y), Size::new(width, height))
        .into_styled(PrimitiveStyle::with_stroke(ON, 1))
        .draw(target)
}

impl Analyzer {
    /// Draws the complete picture.
    ///
    /// The target should be [`WIDTH`](crate::WIDTH) x
    /// [`HEIGHT`](crate::HEIGHT) pixels; it is cleared first.
    pub fn render<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = BinaryColor>,
    {
        target.clear(BinaryColor::Off)?;
        self.render_clock(target)?;
        self.render_chord(target)?;
        self.render_keys(target)?;
        self.render_log(target)
    }

    /// Panel 1: tempo, transport, beat and channel activity.
    fn render_clock<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = BinaryColor>,
    {
        let small = text_style(&FONT_6X10);

        let mut tempo = heapless::String::<8>::new();
        match self.clock.tempo_decibpm() {
            // Cannot overflow: the fastest measurable tempo has six digits.
            Some(tempo_decibpm) => {
                let _ = write!(tempo, "{}.{}", tempo_decibpm / 10, tempo_decibpm % 10);
            }
            None => {
                let _ = tempo.push_str("---.-");
            }
        }
        Text::with_alignment(
            &tempo,
            Point::new(CLOCK_X + 62, 16),
            text_style(&FONT_10X20),
            Alignment::Right,
        )
        .draw(target)?;
        Text::new("BPM", Point::new(CLOCK_X + 66, 16), small).draw(target)?;

        let status = match (self.clock.is_present(), self.clock.transport()) {
            (_, Transport::Playing) => "PLAY",
            (_, Transport::Stopped) => "STOP",
            (true, Transport::Unknown) => "CLOCK",
            (false, Transport::Unknown) => "",
        };
        Text::with_alignment(
            status,
            Point::new(CLOCK_X + 126, 8),
            small,
            Alignment::Right,
        )
        .draw(target)?;
        if !self.clock.is_present() {
            Text::with_alignment(
                "no clock",
                Point::new(CLOCK_X + 126, 19),
                text_style(&FONT_4X6),
                Alignment::Right,
            )
            .draw(target)?;
        }

        // The four beats of a bar.
        let beat = self.clock.beat();
        for index in 0..4 {
            let x = CLOCK_X + 2 + 32 * index;
            if beat == Some(index as u32) {
                fill_rect(target, x, 25, 28, 10)?;
            } else {
                stroke_rect(target, x, 25, 28, 10)?;
            }
        }

        // One box per MIDI channel.
        let tiny = text_style(&FONT_4X6);
        for channel in 0..Channel::COUNT {
            let x = CLOCK_X + 8 * channel as i32;
            if matches!(channel + 1, 1 | 4 | 8 | 12 | 16) {
                let mut label = heapless::String::<2>::new();
                let _ = write!(label, "{}", channel + 1);
                Text::with_alignment(&label, Point::new(x + 4, 48), tiny, Alignment::Center)
                    .draw(target)?;
            }
            if self.is_channel_active(channel) {
                fill_rect(target, x + 1, 52, 7, 10)?;
            } else {
                stroke_rect(target, x + 1, 52, 7, 10)?;
            }
        }
        Ok(())
    }

    /// Panel 2: the chord and the notes it is made of.
    fn render_chord<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = BinaryColor>,
    {
        const NOTE_LINES: usize = 3;
        let centre = CHORD_X + PANEL / 2;
        let small = text_style(&FONT_6X10);

        let held = self.held_notes();
        let mut name = heapless::String::<12>::new();
        match self.chord() {
            // The longest name, like "Abmadd9/Bb", fits.
            Some(chord) => {
                let _ = write!(name, "{chord}");
            }
            None if held.is_empty() => {}
            None => {
                let _ = name.push('?');
            }
        }
        Text::with_alignment(
            &name,
            Point::new(centre, 18),
            text_style(&FONT_10X20),
            Alignment::Center,
        )
        .draw(target)?;

        // Held notes, lowest first, wrapped at note boundaries.
        let mut notes = held.iter().peekable();
        for line_index in 0..NOTE_LINES {
            let mut line = heapless::String::<LINE_CHARS>::new();
            while let Some(note) = notes.peek() {
                let mut word = heapless::String::<5>::new();
                let _ = write!(word, "{note}");
                let separator = usize::from(!line.is_empty());
                // On the last line, keep room for the "more" marker.
                let reserve = if line_index == NOTE_LINES - 1 { 3 } else { 0 };
                if line.len() + separator + word.len() + reserve > LINE_CHARS {
                    break;
                }
                if separator == 1 {
                    let _ = line.push(' ');
                }
                let _ = line.push_str(&word);
                notes.next();
            }
            if line_index == NOTE_LINES - 1 && notes.peek().is_some() {
                let _ = line.push_str(" ..");
            }
            let baseline = 37 + 11 * line_index as i32;
            Text::with_alignment(
                &line,
                Point::new(centre, baseline),
                small,
                Alignment::Center,
            )
            .draw(target)?;
        }
        Ok(())
    }

    /// Panels 3 to 5: keyboard and piano roll.
    fn render_keys<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = BinaryColor>,
    {
        let key_x = |note: Note| KEYS_X + KEY_PITCH * i32::from(note.number());

        // Piano roll: the newest row sits right above the keyboard.
        for age in 0..ROLL_ROWS {
            let y = ROLL_BOTTOM - age as i32;
            for note in self.roll_row(age).iter() {
                fill_rect(target, key_x(note), y, KEY_BODY, 1)?;
            }
        }

        // Keyboard.
        fill_rect(target, KEYS_X, KEYBOARD_TOP, (3 * PANEL) as u32, 1)?;
        let white_height = (KEYBOARD_BOTTOM - KEYBOARD_TOP) as u32;
        let black_height = (BLACK_KEY_BOTTOM - KEYBOARD_TOP) as u32;
        let held = self.held_notes();
        for note in (0..Note::COUNT as u8).map(Note::new) {
            let x = key_x(note);
            if note.is_black_key() {
                fill_rect(target, x, KEYBOARD_TOP + 1, KEY_BODY, black_height)?;
                // The white keys left and right meet below the black one.
                fill_rect(
                    target,
                    x,
                    BLACK_KEY_BOTTOM + 1,
                    1,
                    white_height - black_height,
                )?;
            } else if matches!(note.pitch_class(), 0 | 5) && note.number() > 0 {
                // No black key between B and C or E and F: full length gap.
                fill_rect(target, x - 1, KEYBOARD_TOP + 1, 1, white_height)?;
            }
            if held.contains(note) {
                fill_rect(target, x, BLACK_KEY_BOTTOM + 2, KEY_BODY, 4)?;
            }
        }
        Ok(())
    }

    /// Panel 6: the latest messages, newest at the bottom.
    fn render_log<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = BinaryColor>,
    {
        let style = text_style(&FONT_6X10);
        let first_line = LOG_LINES - self.log.iter().count();
        for (index, message) in self.log.iter().enumerate() {
            let baseline = 8 + 10 * (first_line + index) as i32;
            Text::new(&describe(message), Point::new(LOG_X + 1, baseline), style).draw(target)?;
        }
        Ok(())
    }
}
