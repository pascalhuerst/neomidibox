//! Note numbers.

/// A MIDI note number, 0..=127. Middle C (C4) is 60.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Note(u8);

/// Names of the twelve pitch classes, with the accidentals most commonly
/// used for chord roots.
const PITCH_CLASS_NAMES: [&str; 12] = [
    "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
];

impl Note {
    /// Number of MIDI notes.
    pub const COUNT: usize = 128;

    /// Note from a data byte; the top bit is ignored.
    pub const fn new(number: u8) -> Self {
        Self(number & 0x7F)
    }

    /// The note number, 0..=127.
    pub const fn number(self) -> u8 {
        self.0
    }

    /// Position within the octave, 0 (C) ..= 11 (B).
    pub const fn pitch_class(self) -> u8 {
        self.0 % 12
    }

    /// Octave number, -1..=9, in the convention where middle C is C4.
    pub const fn octave(self) -> i8 {
        (self.0 / 12) as i8 - 1
    }

    /// Whether this is a black key on a piano.
    pub const fn is_black_key(self) -> bool {
        matches!(self.pitch_class(), 1 | 3 | 6 | 8 | 10)
    }

    /// Name of the note without octave, e.g. `"Eb"`.
    pub const fn name(self) -> &'static str {
        pitch_class_name(self.pitch_class())
    }
}

/// Name of a pitch class (0 = C ..= 11 = B); larger values wrap around.
pub const fn pitch_class_name(pitch_class: u8) -> &'static str {
    PITCH_CLASS_NAMES[(pitch_class % 12) as usize]
}

impl core::fmt::Display for Note {
    /// Formats as name and octave, e.g. `C4` or `F#-1`. Width and
    /// alignment of the format specification are honoured.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut text = [0u8; 4];
        let mut len = 0;
        let mut push = |byte| {
            text[len] = byte;
            len += 1;
        };
        self.name().bytes().for_each(&mut push);
        match self.octave() {
            -1 => {
                push(b'-');
                push(b'1');
            }
            octave => push(b'0' + octave as u8),
        }
        // Only ASCII was written, so this cannot fail.
        f.pad(core::str::from_utf8(&text[..len]).unwrap_or("?"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_middle_c_is_c4_convention() {
        assert_eq!(Note::new(60).to_string(), "C4");
        assert_eq!(Note::new(69).to_string(), "A4");
        assert_eq!(Note::new(0).to_string(), "C-1");
        assert_eq!(Note::new(127).to_string(), "G9");
        assert_eq!(Note::new(61).to_string(), "C#4");
        assert_eq!(Note::new(70).to_string(), "Bb4");
        assert_eq!(Note::new(1).to_string(), "C#-1");
        assert_eq!(
            format!("[{:<4}|{:>4}]", Note::new(60), Note::new(61)),
            "[C4  | C#4]"
        );
    }

    #[test]
    fn black_keys() {
        let black: Vec<u8> = (60..72).filter(|&n| Note::new(n).is_black_key()).collect();
        assert_eq!(black, [61, 63, 66, 68, 70]);
    }
}
