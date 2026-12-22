//! Chord recognition.

use core::fmt;

use neomidibox_midi::pitch_class_name;

use crate::NoteSet;

/// A chord quality: the intervals above the root and how it is written.
struct Quality {
    /// Bit `n` set: the pitch class `n` semitones above the root is present.
    intervals: u16,
    suffix: &'static str,
}

const fn quality(semitones: &[u8], suffix: &'static str) -> Quality {
    let mut intervals = 1; // the root itself
    let mut i = 0;
    while i < semitones.len() {
        intervals |= 1 << semitones[i];
        i += 1;
    }
    Quality { intervals, suffix }
}

/// Known chords. If the held notes can be read as several of these (with
/// different roots), the one whose root is in the bass wins, then the one
/// listed first.
const QUALITIES: &[Quality] = &[
    quality(&[4, 7], ""),
    quality(&[3, 7], "m"),
    quality(&[4, 7, 10], "7"),
    quality(&[4, 7, 11], "maj7"),
    quality(&[3, 7, 10], "m7"),
    quality(&[3, 6], "dim"),
    quality(&[4, 8], "aug"),
    quality(&[5, 7], "sus4"),
    quality(&[2, 7], "sus2"),
    quality(&[4, 7, 9], "6"),
    quality(&[3, 7, 9], "m6"),
    quality(&[3, 6, 10], "m7b5"),
    quality(&[3, 6, 9], "dim7"),
    quality(&[3, 7, 11], "mM7"),
    quality(&[5, 7, 10], "7sus4"),
    quality(&[2, 4, 7], "add9"),
    quality(&[2, 3, 7], "madd9"),
    quality(&[2, 4, 7, 10], "9"),
    quality(&[2, 4, 7, 11], "maj9"),
    quality(&[2, 3, 7, 10], "m9"),
    quality(&[4, 7, 9, 2], "6/9"),
    quality(&[1, 4, 7, 10], "7b9"),
    quality(&[3, 4, 7, 10], "7#9"),
    quality(&[4, 8, 10], "7#5"),
    quality(&[4, 6, 10], "7b5"),
    // Seventh chords without their fifth.
    quality(&[4, 10], "7"),
    quality(&[4, 11], "maj7"),
    quality(&[3, 10], "m7"),
    quality(&[7], "5"),
];

/// What a set of notes amounts to harmonically.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    /// Pitch class of the root, 0 = C.
    root: u8,
    suffix: &'static str,
    /// Pitch class of the lowest note if it is not the root (slash chord).
    bass: Option<u8>,
}

impl Chord {
    /// Names the chord formed by `notes`, in any voicing or inversion.
    ///
    /// A single pitch class (also in several octaves) is reported as a bare
    /// note name. Returns `None` for no notes or an unknown combination.
    pub fn detect(notes: NoteSet) -> Option<Self> {
        let bass = notes.lowest()?.pitch_class();
        let classes = notes.pitch_classes();
        if classes.count_ones() == 1 {
            return Some(Self {
                root: bass,
                suffix: "",
                bass: None,
            });
        }

        // Candidate roots: the bass note first, then upwards from it.
        let mut best: Option<(usize, Self)> = None;
        for step in 0..12 {
            let root = (bass + step) % 12;
            if classes & (1 << root) == 0 {
                continue;
            }
            // Rotate so that the root lands on bit 0.
            let intervals = (classes >> root | classes << (12 - root)) & 0x0FFF;
            let Some(rank) = QUALITIES.iter().position(|q| q.intervals == intervals) else {
                continue;
            };
            let chord = Self {
                root,
                suffix: QUALITIES[rank].suffix,
                bass: (root != bass).then_some(bass),
            };
            if root == bass {
                return Some(chord);
            }
            if best.is_none_or(|(best_rank, _)| rank < best_rank) {
                best = Some((rank, chord));
            }
        }
        best.map(|(_, chord)| chord)
    }
}

impl fmt::Display for Chord {
    /// Formats like `C`, `F#m7` or `C/E`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", pitch_class_name(self.root), self.suffix)?;
        if let Some(bass) = self.bass {
            write!(f, "/{}", pitch_class_name(bass))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use neomidibox_midi::Note;

    use super::*;

    fn name(notes: &[u8]) -> String {
        let set: NoteSet = notes.iter().copied().map(Note::new).collect();
        Chord::detect(set).map_or_else(|| "?".into(), |chord| chord.to_string())
    }

    #[test]
    fn triads_in_root_position() {
        assert_eq!(name(&[60, 64, 67]), "C");
        assert_eq!(name(&[57, 60, 64]), "Am");
        assert_eq!(name(&[59, 62, 65]), "Bdim");
        assert_eq!(name(&[60, 64, 68]), "Caug");
        assert_eq!(name(&[62, 67, 69]), "Dsus4");
        assert_eq!(name(&[62, 64, 69]), "Dsus2");
        assert_eq!(name(&[40, 47]), "E5");
    }

    #[test]
    fn voicing_and_doubling_do_not_matter() {
        assert_eq!(name(&[36, 48, 64, 67, 72, 76]), "C");
        assert_eq!(name(&[54, 73, 81]), "F#m");
    }

    #[test]
    fn inversions_are_slash_chords() {
        assert_eq!(name(&[64, 67, 72]), "C/E");
        assert_eq!(name(&[67, 72, 76]), "C/G");
        assert_eq!(name(&[58, 60, 64, 67]), "C7/Bb");
        assert_eq!(name(&[55, 59, 62, 65]), "G7");
    }

    #[test]
    fn ambiguous_chords_are_named_after_their_bass() {
        // The same four notes.
        assert_eq!(name(&[60, 64, 67, 69]), "C6");
        assert_eq!(name(&[57, 60, 64, 67]), "Am7");
        // Symmetric chords.
        assert_eq!(name(&[61, 64, 67, 70]), "C#dim7");
        assert_eq!(name(&[64, 67, 70, 73]), "Edim7");
        assert_eq!(name(&[68, 72, 76]), "Abaug");
        // Csus2 and Gsus4 share their notes.
        assert_eq!(name(&[60, 62, 67]), "Csus2");
        assert_eq!(name(&[55, 60, 62]), "Gsus4");
    }

    #[test]
    fn sevenths_and_extensions() {
        assert_eq!(name(&[60, 64, 67, 71]), "Cmaj7");
        assert_eq!(name(&[62, 65, 69, 72]), "Dm7");
        assert_eq!(name(&[59, 62, 65, 69]), "Bm7b5");
        assert_eq!(name(&[60, 63, 67, 71]), "CmM7");
        assert_eq!(name(&[60, 64, 67, 70, 74]), "C9");
        assert_eq!(name(&[60, 64, 67, 71, 74]), "Cmaj9");
        assert_eq!(name(&[60, 63, 67, 70, 74]), "Cm9");
        assert_eq!(name(&[60, 64, 67, 74]), "Cadd9");
        assert_eq!(name(&[60, 64, 70]), "C7");
        assert_eq!(name(&[64, 68, 71, 74, 79]), "E7#9");
    }

    #[test]
    fn single_notes_and_unknown_combinations() {
        assert_eq!(name(&[]), "?");
        assert_eq!(name(&[61]), "C#");
        assert_eq!(name(&[46, 58, 70]), "Bb");
        assert_eq!(name(&[60, 61]), "?");
        assert_eq!(name(&[60, 61, 62, 63]), "?");
    }
}
