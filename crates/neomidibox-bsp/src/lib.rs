//! Board support for the MBHP_CORE_LPC17 module (LPCXpresso LPC1769 on the
//! MIDIbox core PCB, <https://www.ucapps.de/mbhp_core_lpc17.html>).
//!
//! [`Board::take`] brings the hardware into a known state and hands out
//! drivers for the on-board resources. The application never needs to touch
//! a register; anything missing should be added here.

#![no_std]

pub mod boot;
pub mod clock;
pub mod fatal;
pub mod gpio;
pub mod j15;
pub mod led;
pub mod midi_in;
pub mod time;

pub use lpc176x5x_pac as pac;

use clock::Clocks;
use gpio::{Level, PinId, Pins};
use j15::J15Oled;
use led::Led;
use midi_in::MidiIn;

/// Pin assignment of the board (from the MBHP_CORE_LPC17 schematic).
pub mod pins {
    use super::PinId;

    /// Red status LED of the LPCXpresso board, active high.
    pub const LED: PinId = PinId::new(0, 22);
    /// J15 "RS": serial input of the 74HC595 at J15 and D/C of serial displays.
    pub const J15_SER: PinId = PinId::new(1, 28);
    /// Shift clock of the 74HC595.
    pub const J15_SCLK: PinId = PinId::new(1, 25);
    /// Latch clock of the 74HC595.
    pub const J15_RCLK: PinId = PinId::new(1, 26);
    /// J15 "RW": data of serial displays, also /OE of the 74HC595.
    pub const J15_RW: PinId = PinId::new(1, 27);
    /// J15A "E": clock of serial displays connected to J15A.
    pub const J15_E1: PinId = PinId::new(1, 29);
    /// J15B "E": clock of serial displays connected to J15B.
    pub const J15_E2: PinId = PinId::new(3, 25);
    /// MIDI IN1 (J13, via the optocoupler): RXD of UART1.
    pub const MIDI_IN1: PinId = PinId::new(2, 1);
    /// USB soft-connect (controls the D+ pull-up).
    pub const USB_CONNECT: PinId = PinId::new(2, 9);
}

/// The initialised board.
pub struct Board {
    /// Frequencies the clock tree was configured for.
    pub clocks: Clocks,
    /// Status LED.
    pub led: Led,
    /// Bus to the OLED panels on J15.
    pub oled_bus: J15Oled,
    /// Receiver of the MIDI IN1 socket.
    pub midi_in: MidiIn,
}

impl Board {
    /// Initialises the board; returns `None` if called a second time.
    ///
    /// On return the core runs at 120 MHz from the crystal, the time bases
    /// ([`time`]) are running, MIDI is being received and interrupts are
    /// enabled.
    pub fn take() -> Option<Self> {
        cortex_m::interrupt::disable();

        let dp = pac::Peripherals::take()?;
        let mut cp = cortex_m::Peripherals::take()?;

        boot::quiesce(&mut cp.NVIC, &mut cp.SYST);
        let clocks = clock::init(&dp.syscon);

        let mut pins = Pins::new(dp.gpio, dp.pinconnect);
        // Drop off the USB bus in case the bootloader left us attached: the
        // host would otherwise keep talking to a device that no longer answers.
        pins.reset_state(pins::USB_CONNECT);
        let led = Led::new(pins.output(pins::LED, Level::Low));
        let oled_bus = J15Oled::new(&mut pins, &clocks);

        time::init(cp.SYST, dp.timer0, &dp.syscon, &clocks);
        let midi_in = MidiIn::new(dp.uart1, &dp.syscon, &mut pins, &clocks)?;

        // SAFETY: no critical section is active (they were disabled at the top
        // of this function, not inside one), and every interrupt source that
        // is enabled at this point has a handler.
        unsafe { cortex_m::interrupt::enable() };

        Some(Self {
            clocks,
            led,
            oled_bus,
            midi_in,
        })
    }
}
