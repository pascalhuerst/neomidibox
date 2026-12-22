//! Serial OLED panels on the LCD port J15 (bit-banged).
//!
//! J15 is a character LCD port; MIOS32 established the following way of
//! hanging up to eight SPI OLED modules on it, which this driver follows:
//!
//! | J15 pin   | MCU pin        | OLED signal                         |
//! |-----------|----------------|-------------------------------------|
//! | E         | P1.29 / P3.25  | D0 / SCLK (J15A resp. J15B)         |
//! | RW        | P1.27          | D1 / SDA (MOSI)                     |
//! | RS        | P1.28          | DC                                  |
//! | D0 .. D7  | 74HC595 output | CS of panel 0 .. 7 (active low)     |
//!
//! The 74HC595 is loaded through P1.28 (data, shared with DC), P1.25 (shift
//! clock) and P1.26 (latch). The panels have no reset line to the MCU; the
//! modules need their own RC reset circuit.
//!
//! One wart of the board: RW also drives the /OE input of the 74HC595, so the
//! chip selects are not driven (they float) whenever the data line is high.
//! The driver keeps that harmless by
//! - raising the data line only briefly around each clock edge
//!   (return-to-zero), so a chip select floats for a fraction of a
//!   microsecond and is actively driven again within the same bit,
//! - shifting a byte without interruption, and
//! - releasing all chip selects after every transfer, which also makes the
//!   panels re-synchronise their bit counters each time.

use core::convert::Infallible;

use cortex_m::asm;
use neomidibox_display::{PanelBus, PanelMask};

use crate::clock::Clocks;
use crate::gpio::{Level, Output, Pins};
use crate::pins;

// Bus timing. The SH1106 is the slower of the two supported controllers: at
// 3.3 V it asks for a clock period of 250 ns with 100 ns high and low time,
// 100 ns data setup and hold, and 120 to 150 ns setup for chip select and DC.
// The figures below leave room for the ribbon cable to six panels and the
// weak 74HC595 outputs; a panel still refreshes in about 5 ms.

/// Data valid before, and held after, the rising clock edge.
const DATA_SETUP_HOLD_NS: u32 = 150;
/// Rest of each clock half period, with the data line low.
const CLOCK_PAD_NS: u32 = 100;
/// Settling time for the 74HC595 lines, chip selects and DC.
const CONTROL_SETTLE_NS: u32 = 300;

/// The OLED bus on J15A/J15B.
pub struct J15Oled {
    /// 74HC595 serial input and OLED DC.
    ser_dc: Output,
    sr_clock: Output,
    sr_latch: Output,
    /// OLED data and 74HC595 /OE.
    mosi: Output,
    sclk_a: Output,
    sclk_b: Output,
    /// Chip selects currently latched in the 74HC595, if known.
    selected: Option<PanelMask>,
    data_cycles: u32,
    pad_cycles: u32,
    control_cycles: u32,
}

impl J15Oled {
    pub(crate) fn new(pins: &mut Pins, clocks: &Clocks) -> Self {
        let cycles = |ns: u32| (clocks.cclk_hz() / 1_000_000 * ns).div_ceil(1_000);
        let mut bus = Self {
            ser_dc: pins.output(pins::J15_SER, Level::Low),
            sr_clock: pins.output(pins::J15_SCLK, Level::Low),
            sr_latch: pins.output(pins::J15_RCLK, Level::Low),
            mosi: pins.output(pins::J15_RW, Level::Low),
            sclk_a: pins.output(pins::J15_E1, Level::Low),
            sclk_b: pins.output(pins::J15_E2, Level::Low),
            selected: None,
            data_cycles: cycles(DATA_SETUP_HOLD_NS),
            pad_cycles: cycles(CLOCK_PAD_NS),
            control_cycles: cycles(CONTROL_SETTLE_NS),
        };
        bus.select(PanelMask::NONE);
        bus
    }

    #[inline(always)]
    fn settle(&self) {
        asm::delay(self.control_cycles);
    }

    /// Latches the chip select pattern into the 74HC595.
    fn select(&mut self, panels: PanelMask) {
        if self.selected == Some(panels) {
            return;
        }
        let levels = !panels.bits(); // chip selects are active low
        // Q7 is shifted in first, so bit n ends up on output Dn = CSn.
        for bit in (0..8).rev() {
            self.ser_dc.set_level(level(levels & (1 << bit) != 0));
            self.settle();
            self.sr_clock.set_high();
            self.settle();
            self.sr_clock.set_low();
        }
        self.sr_latch.set_high();
        self.settle();
        self.sr_latch.set_low();
        self.settle();
        self.selected = Some(panels);
    }

    /// Clocks one byte into the selected panels, MSB first (SPI mode 0).
    fn shift_out(&mut self, byte: u8) {
        // Uninterrupted, because the chip selects float while MOSI is high
        // (see module documentation). This blocks interrupts for about 5 µs.
        cortex_m::interrupt::free(|_| {
            for bit in (0..8).rev() {
                asm::delay(self.pad_cycles);
                if byte & (1 << bit) != 0 {
                    self.mosi.set_high();
                }
                asm::delay(self.data_cycles);
                self.sclk_a.set_high();
                self.sclk_b.set_high();
                asm::delay(self.data_cycles);
                self.mosi.set_low();
                asm::delay(self.pad_cycles);
                self.sclk_a.set_low();
                self.sclk_b.set_low();
            }
        });
    }

    fn transfer(&mut self, panels: PanelMask, dc: Level, bytes: &[u8]) {
        self.select(panels);
        // The 74HC595 ignores its data input while its shift clock is idle,
        // so the line is free to act as DC now.
        self.ser_dc.set_level(dc);
        self.settle();
        for &byte in bytes {
            self.shift_out(byte);
        }
        self.settle();
        self.select(PanelMask::NONE);
    }
}

const fn level(high: bool) -> Level {
    if high { Level::High } else { Level::Low }
}

impl PanelBus for J15Oled {
    type Error = Infallible;

    fn write_commands(&mut self, panels: PanelMask, bytes: &[u8]) -> Result<(), Infallible> {
        self.transfer(panels, Level::Low, bytes);
        Ok(())
    }

    fn write_data(&mut self, panels: PanelMask, bytes: &[u8]) -> Result<(), Infallible> {
        self.transfer(panels, Level::High, bytes);
        Ok(())
    }
}
