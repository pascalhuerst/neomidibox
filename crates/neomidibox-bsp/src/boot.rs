//! Taking over from the MIOS32 bootloader.
//!
//! The bootloader does not reset the peripherals before it jumps to the
//! application, so nothing can be assumed to be in its reset state. In
//! particular interrupt sources it used (USB, UART) may still be enabled.

use cortex_m::peripheral::{NVIC, SYST};

/// Number of NVIC enable/pending registers needed for the 35 LPC17xx IRQs.
const NVIC_WORDS: usize = 2;

/// Stops the system tick and disables and clears every device interrupt.
pub fn quiesce(nvic: &mut NVIC, syst: &mut SYST) {
    syst.disable_interrupt();
    syst.disable_counter();
    for word in 0..NVIC_WORDS {
        // SAFETY: write-1-to-clear registers; disabling and un-pending
        // interrupts cannot break any invariant.
        unsafe {
            nvic.icer[word].write(u32::MAX);
            nvic.icpr[word].write(u32::MAX);
        }
    }
}

/// Disables a device interrupt nobody handles, so that it cannot fire again.
///
/// Meant to be called from the application's `DefaultHandler` with the
/// (non-negative) IRQ number.
pub fn mask_unhandled_irq(irqn: u8) {
    // SAFETY: a single write to the atomic write-1-to-clear ICER register.
    unsafe {
        (*NVIC::PTR).icer[usize::from(irqn / 32)].write(1 << (irqn % 32));
    }
}
