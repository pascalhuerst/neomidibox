//! Time bases.
//!
//! * [`millis`]: 1 kHz tick from the SysTick timer, for timeouts, UI refresh
//!   and blinking.
//! * [`micros`]: free running 1 MHz counter (Timer 0), for time stamping
//!   events such as incoming MIDI bytes.

use core::sync::atomic::{AtomicU32, Ordering};

use cortex_m::peripheral::SYST;
use cortex_m::peripheral::syst::SystClkSource;
use cortex_m_rt::exception;

use crate::clock::Clocks;
use crate::pac;

/// System ticks per second.
pub const TICK_HZ: u32 = 1_000;

/// Counts per second of [`micros`].
const MICROS_HZ: u32 = 1_000_000;

static TICKS: AtomicU32 = AtomicU32::new(0);

/// Starts both time bases. Takes the timer for good: nothing else may
/// reconfigure it while [`micros`] is in use.
pub(crate) fn init(mut syst: SYST, timer: pac::Timer0, syscon: &pac::Syscon, clocks: &Clocks) {
    syscon.pconp().modify(|_, w| w.pctim0().set_bit());
    // Hold the counter in reset while setting it up.
    // SAFETY: TCR bit 1 is "counter reset", bit 0 "counter enable".
    timer.tcr().write(|w| unsafe { w.bits(0b10) });
    // SAFETY: 0 selects timer mode (count PCLK edges), no capture input.
    timer.ctcr().write(|w| unsafe { w.bits(0) });
    // SAFETY: no interrupt, reset or stop on any match register.
    timer.mcr().write(|w| unsafe { w.bits(0) });
    debug_assert!(clocks.pclk_hz().is_multiple_of(MICROS_HZ));
    // SAFETY: any prescale value is valid.
    timer
        .pr()
        .write(|w| unsafe { w.bits(clocks.pclk_hz() / MICROS_HZ - 1) });
    // SAFETY: as above; release the reset and run.
    timer.tcr().write(|w| unsafe { w.bits(0b01) });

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

/// Microseconds since [`Board::take`](crate::Board::take).
///
/// Wraps around after about 71.6 minutes; compare instants with
/// `now.wrapping_sub(earlier)`. May be called from any context.
#[inline]
pub fn micros() -> u32 {
    // SAFETY: the timer is owned by this module since `init` and only its
    // read-only counter register is accessed, which has no side effects.
    unsafe { (*pac::Timer0::PTR).tc().read().bits() }
}

/// Sleeps for at least `ms` milliseconds. Interrupts keep being served.
pub fn delay_ms(ms: u32) {
    let start = millis();
    // `<=` because the first tick may arrive right after `start` was read.
    while millis().wrapping_sub(start) <= ms {
        cortex_m::asm::wfi();
    }
}
