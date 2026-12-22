//! Status LED.

use crate::gpio::Output;

/// The red status LED on the LPCXpresso board.
pub struct Led {
    pin: Output,
    on: bool,
}

impl Led {
    pub(crate) fn new(pin: Output) -> Self {
        Self { pin, on: false }
    }

    /// Switches the LED on or off.
    pub fn set(&mut self, on: bool) {
        self.on = on;
        if on {
            self.pin.set_high();
        } else {
            self.pin.set_low();
        }
    }

    /// Inverts the LED.
    pub fn toggle(&mut self) {
        self.set(!self.on);
    }
}
