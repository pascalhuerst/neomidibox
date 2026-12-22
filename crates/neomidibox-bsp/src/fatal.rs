//! Last resort error signalling for a board without debugger attached.

use cortex_m::asm;

use crate::pac;
use crate::pins;

/// What went wrong; determines the blink pattern of the status LED.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Rust panic: groups of 2 flashes.
    Panic = 2,
    /// HardFault exception: groups of 3 flashes.
    HardFault = 3,
    /// An unexpected system exception: groups of 4 flashes.
    UnexpectedException = 4,
}

/// Rough core cycles per millisecond; exact only at 120 MHz, which is fine.
const CYCLES_PER_MS: u32 = 120_000;

/// Stops everything and blinks the fault code on the status LED forever.
///
/// Usable in any state of the system (before [`Board::take`](crate::Board::take),
/// inside exception handlers, ...): it configures the LED pin itself.
pub fn halt(fault: Fault) -> ! {
    cortex_m::interrupt::disable();

    let mask = 1u32 << 22;
    const { assert!(pins::LED.eq_const(0, 22)) };
    // SAFETY: interrupts are off and this function never returns, so it has
    // exclusive access to the hardware from here on, whoever owned the
    // peripherals before.
    let (gpio, pinconnect) = unsafe { (&*pac::Gpio::PTR, &*pac::Pinconnect::PTR) };
    // P0.22 as GPIO output (PINSEL1 bits 13:12 = 00).
    // SAFETY: only the function select bits of P0.22 are changed.
    pinconnect
        .pinsel1()
        .modify(|r, w| unsafe { w.bits(r.bits() & !(0b11 << 12)) });
    // SAFETY: only the direction bit of P0.22 is changed.
    gpio.dir(0)
        .modify(|r, w| unsafe { w.bits(r.bits() | mask) });

    loop {
        for _ in 0..fault as u32 {
            // SAFETY: FIOSET/FIOCLR writes only affect P0.22.
            gpio.set(0).write(|w| unsafe { w.bits(mask) });
            asm::delay(120 * CYCLES_PER_MS);
            // SAFETY: as above.
            gpio.clr(0).write(|w| unsafe { w.bits(mask) });
            asm::delay(180 * CYCLES_PER_MS);
        }
        asm::delay(900 * CYCLES_PER_MS);
    }
}
