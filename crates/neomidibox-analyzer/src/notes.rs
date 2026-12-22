//! Sets of notes.

use neomidibox_midi::Note;

/// A set of MIDI notes, one bit per note.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoteSet(u128);

impl NoteSet {
    /// The empty set.
    pub const EMPTY: Self = Self(0);

    /// Adds a note.
    pub fn insert(&mut self, note: Note) {
        self.0 |= 1 << note.number();
    }

    /// Removes a note.
    pub fn remove(&mut self, note: Note) {
        self.0 &= !(1 << note.number());
    }

    /// Whether the set contains `note`.
    pub const fn contains(self, note: Note) -> bool {
        self.0 & (1 << note.number()) != 0
    }

    /// Whether the set contains no note at all.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Number of notes in the set.
    pub const fn len(self) -> usize {
        self.0.count_ones() as usize
    }

    /// Notes that are in either set.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// The lowest note.
    pub const fn lowest(self) -> Option<Note> {
        if self.0 == 0 {
            None
        } else {
            Some(Note::new(self.0.trailing_zeros() as u8))
        }
    }

    /// The notes from lowest to highest.
    pub fn iter(self) -> impl Iterator<Item = Note> {
        let mut rest = self.0;
        core::iter::from_fn(move || {
            let note = Self(rest).lowest()?;
            rest &= rest - 1;
            Some(note)
        })
    }

    /// The pitch classes present, bit 0 = C ..= bit 11 = B.
    pub fn pitch_classes(self) -> u16 {
        self.iter()
            .fold(0, |classes, note| classes | 1 << note.pitch_class())
    }
}

impl FromIterator<Note> for NoteSet {
    fn from_iter<I: IntoIterator<Item = Note>>(notes: I) -> Self {
        let mut set = Self::EMPTY;
        for note in notes {
            set.insert(note);
        }
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_operations() {
        let mut set: NoteSet = [127, 0, 60].into_iter().map(Note::new).collect();
        assert_eq!(set.len(), 3);
        assert_eq!(set.lowest(), Some(Note::new(0)));
        assert_eq!(
            set.iter().map(Note::number).collect::<Vec<_>>(),
            [0, 60, 127]
        );
        set.remove(Note::new(0));
        assert!(!set.contains(Note::new(0)));
        assert!(set.contains(Note::new(127)));
        assert_eq!(set.pitch_classes(), 1 << 0 | 1 << 7);
        assert_eq!(NoteSet::EMPTY.lowest(), None);
    }
}
