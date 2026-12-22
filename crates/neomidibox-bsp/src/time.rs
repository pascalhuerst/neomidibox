//! 1 kHz system time base on the SysTick timer.
//!
//! Good for timeouts, UI refresh and blinking. Musical timing will want a
//! hardware timer with finer resolution.

use core::sync::atomic::{AtomicU32, Ordering};

use cortex_m::peripheral::SYST;
use cortex_m::peripheral::syst::SystClkSource;
use cortex_m_rt::exception;

use crate::clock::Clocks;

/// System ticks per second.
pub const TICK_HZ: u32 = 1_000;

static TICKS: AtomicU32 = AtomicU32::new(0);

pub(crate) fn init(mut syst: SYST, clocks: &Clocks) {
    syst.set_clock_source(SystClkSource::Core);
    syst.set_reload(clocks.cclk_hz() / TICK_HZ - 1);
    syst.clear_current();
    syst.enable_interrupt();
    syst.enable_counter();
}

#[exception]
fn SysTick() {
    TICKS.fetch_add(1, Ordering::Relaxed);
}

/// Milliseconds since [`Board::take`](crate::Board::take).
///
/// Wraps around after about 49.7 days; compare instants with
/// `now.wrapping_sub(earlier)`.
pub fn millis() -> u32 {
    TICKS.load(Ordering::Relaxed)
}

/// Sleeps for at least `ms` milliseconds. Interrupts keep being served.
pub fn delay_ms(ms: u32) {
    let start = millis();
    // `<=` because the first tick may arrive right after `start` was read.
    while millis().wrapping_sub(start) <= ms {
        cortex_m::asm::wfi();
    }
}
