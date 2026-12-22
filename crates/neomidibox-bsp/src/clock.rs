//! Clock tree: 12 MHz crystal -> PLL0 -> 120 MHz core clock.

use crate::pac;

/// Crystal on the LPCXpresso board.
pub const XTAL_HZ: u32 = 12_000_000;

// PLL0: Fcco = 2 * M * Fin / N = 2 * 120 * 12 MHz / 6 = 480 MHz (valid range
// 275..550 MHz), divided by 4 for the CPU.
const PLL0_M: u32 = 120;
const PLL0_N: u32 = 6;
const CCLK_DIV: u32 = 4;
const PCLK_DIV: u32 = 4;

/// PCONP bit of the GPIO block.
const PCONP_GPIO: u32 = 1 << 15;

/// Frequencies of the configured clock tree.
#[derive(Clone, Copy, Debug)]
pub struct Clocks {
    cclk_hz: u32,
    pclk_hz: u32,
}

impl Clocks {
    /// Core clock (CPU, SysTick, GPIO).
    pub const fn cclk_hz(&self) -> u32 {
        self.cclk_hz
    }

    /// Clock of all peripherals (every PCLKSEL divider is left at /4).
    pub const fn pclk_hz(&self) -> u32 {
        self.pclk_hz
    }
}

fn feed_pll0(syscon: &pac::Syscon) {
    // SAFETY: 0xAA, 0x55 is the feed sequence required by the PLL.
    syscon.pll0feed().write(|w| unsafe { w.bits(0xAA) });
    // SAFETY: as above.
    syscon.pll0feed().write(|w| unsafe { w.bits(0x55) });
}

/// Switches the core to 120 MHz derived from the crystal.
///
/// Follows the PLL0 setup sequence of UM10360 (chapter 4.5.13) and works from
/// any starting point: directly after reset on the internal RC oscillator, or
/// chain-loaded by the bootloader with the PLL already in use.
///
/// Must be called with interrupts disabled (the two feed writes may not be
/// separated by another bus access).
pub(crate) fn init(syscon: &pac::Syscon) -> Clocks {
    // 1. Disconnect and stop PLL0 if it is running.
    if syscon.pll0stat().read().pllc0_stat().bit_is_set() {
        syscon.pll0con().modify(|_, w| w.pllc0().clear_bit());
        feed_pll0(syscon);
    }
    syscon
        .pll0con()
        .write(|w| w.plle0().clear_bit().pllc0().clear_bit());
    feed_pll0(syscon);

    // 2. Flash access time for up to 120 MHz, before the clock goes up.
    syscon.flashcfg().modify(|_, w| w.flashtim()._5clk());

    // 3. Peripheral clocks and power in a defined state while no PLL is
    //    connected (PCLKSEL must not be changed afterwards, see the LPC176x
    //    errata sheet). Only GPIO is needed so far; drivers switch on what
    //    they use.
    // SAFETY: 0 selects CCLK/4 for every peripheral, the reset value.
    syscon.pclksel0().write(|w| unsafe { w.bits(0) });
    // SAFETY: as above.
    syscon.pclksel1().write(|w| unsafe { w.bits(0) });
    // SAFETY: only a defined, non-reserved power control bit is set.
    syscon.pconp().write(|w| unsafe { w.bits(PCONP_GPIO) });

    // 4. Start the crystal oscillator (1..20 MHz range) and select it.
    syscon
        .scs()
        .modify(|_, w| w.oscrange().low().oscen().enabled());
    while syscon.scs().read().oscstat().is_not_ready() {}
    syscon
        .clksrcsel()
        .write(|w| w.clksrc().selects_the_main_osc());

    // 5. Configure and enable PLL0, wait for lock.
    // SAFETY: M and N are within the limits given above.
    syscon.pll0cfg().write(|w| unsafe {
        w.msel0()
            .bits((PLL0_M - 1) as u16)
            .nsel0()
            .bits((PLL0_N - 1) as u8)
    });
    feed_pll0(syscon);
    syscon.pll0con().write(|w| w.plle0().set_bit());
    feed_pll0(syscon);
    while syscon.pll0stat().read().plock0().bit_is_clear() {}

    // 6. Set the CPU divider for the PLL output, then connect the PLL.
    // SAFETY: divider 4 keeps the core at its 120 MHz maximum.
    syscon
        .cclkcfg()
        .write(|w| unsafe { w.cclksel().bits((CCLK_DIV - 1) as u8) });
    syscon
        .pll0con()
        .write(|w| w.plle0().set_bit().pllc0().set_bit());
    feed_pll0(syscon);
    loop {
        let stat = syscon.pll0stat().read();
        if stat.plle0_stat().bit_is_set() && stat.pllc0_stat().bit_is_set() {
            break;
        }
    }

    let cclk_hz = 2 * PLL0_M * (XTAL_HZ / PLL0_N) / CCLK_DIV;
    Clocks {
        cclk_hz,
        pclk_hz: cclk_hz / PCLK_DIV,
    }
}
