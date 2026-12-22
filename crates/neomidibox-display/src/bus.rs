//! Abstraction of the shared display bus.

use crate::MAX_PANELS;

/// Set of panels addressed by a bus transfer; bit `n` is chip select line `n`.
///
/// All panels share clock, data and D/C, so a transfer can be clocked into
/// several of them at once. That is used to initialise all panels in one go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelMask(u8);

impl PanelMask {
    /// No panel selected.
    pub const NONE: Self = Self(0);

    /// Only the panel on chip select line `cs`.
    ///
    /// # Panics
    /// If `cs` is not below [`MAX_PANELS`].
    pub const fn single(cs: u8) -> Self {
        assert!((cs as usize) < MAX_PANELS);
        Self(1 << cs)
    }

    /// The union of both sets.
    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Raw bit mask, bit `n` = chip select line `n`.
    pub const fn bits(self) -> u8 {
        self.0
    }
}

/// A serial bus that reaches one or more OLED panels.
///
/// Implementations assert the chip selects in `panels`, drive D/C accordingly
/// and clock out `bytes` MSB first.
pub trait PanelBus {
    /// Bus error type; [`core::convert::Infallible`] for bit-banged GPIO.
    type Error;

    /// Sends controller commands (D/C low).
    fn write_commands(&mut self, panels: PanelMask, bytes: &[u8]) -> Result<(), Self::Error>;

    /// Sends display RAM data (D/C high).
    fn write_data(&mut self, panels: PanelMask, bytes: &[u8]) -> Result<(), Self::Error>;
}
