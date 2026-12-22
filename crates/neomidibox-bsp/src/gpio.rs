//! GPIO pins.
//!
//! [`Pins`] owns the GPIO and pin-connect blocks and hands out each pin at
//! most once. A configured [`Output`] only ever writes the atomic FIOSET /
//! FIOCLR registers, so pins can be used from any context without locking.

use core::convert::Infallible;

use crate::pac;

const PORTS: usize = 5;

// Word offsets inside the pin connect block (UM10360 chapter 8.5).
const PINSEL0: usize = 0;
const PINMODE0: usize = 16;

/// Identifies a port pin, e.g. `PinId::new(1, 28)` for P1.28.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PinId {
    port: u8,
    pin: u8,
}

impl PinId {
    /// # Panics
    /// If the port or pin number does not exist.
    pub const fn new(port: u8, pin: u8) -> Self {
        assert!((port as usize) < PORTS && pin < 32);
        Self { port, pin }
    }

    const fn mask(self) -> u32 {
        1 << self.pin
    }

    /// `const` comparison against a port and pin number.
    pub(crate) const fn eq_const(self, port: u8, pin: u8) -> bool {
        self.port == port && self.pin == pin
    }
}

/// Logic level of a pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// 0 V.
    Low,
    /// 3.3 V.
    High,
}

/// Pull resistor selection (PINMODE field values).
#[derive(Clone, Copy)]
pub(crate) enum Pull {
    Up = 0b00,
    None = 0b10,
}

/// Pin function selection (PINSEL field values); what the alternate
/// functions are depends on the pin, see UM10360 chapter 8.5.
#[derive(Clone, Copy)]
pub(crate) enum Function {
    Gpio = 0b00,
    #[allow(dead_code)]
    Alternate1 = 0b01,
    Alternate2 = 0b10,
    #[allow(dead_code)]
    Alternate3 = 0b11,
}

/// Owner of all port pins.
pub struct Pins {
    gpio: pac::Gpio,
    _pinconnect: pac::Pinconnect,
    claimed: [u32; PORTS],
}

impl Pins {
    pub(crate) fn new(gpio: pac::Gpio, pinconnect: pac::Pinconnect) -> Self {
        Self {
            gpio,
            _pinconnect: pinconnect,
            claimed: [0; PORTS],
        }
    }

    fn claim(&mut self, id: PinId) {
        let claimed = &mut self.claimed[usize::from(id.port)];
        assert!(*claimed & id.mask() == 0, "pin claimed twice");
        *claimed |= id.mask();
    }

    /// Selects the function and the pull resistor of a pin.
    fn configure(&mut self, id: PinId, function: Function, pull: Pull) {
        let word = 2 * usize::from(id.port) + usize::from(id.pin / 16);
        let shift = 2 * (id.pin % 16);
        let base = pac::Pinconnect::PTR.cast::<u32>().cast_mut();
        // SAFETY: `self` owns the pin connect block, so nothing else accesses
        // these registers concurrently. PINSELn / PINMODEn are consecutive
        // 32 bit registers and `word` < 10 addresses an existing one.
        unsafe {
            let pinsel = base.add(PINSEL0 + word);
            pinsel.write_volatile(
                pinsel.read_volatile() & !(0b11 << shift) | ((function as u32) << shift),
            );
            let pinmode = base.add(PINMODE0 + word);
            pinmode.write_volatile(
                pinmode.read_volatile() & !(0b11 << shift) | ((pull as u32) << shift),
            );
        }
    }

    /// Configures a pin as push-pull output with the given initial level.
    ///
    /// # Panics
    /// If the pin was handed out before.
    pub fn output(&mut self, id: PinId, initial: Level) -> Output {
        self.claim(id);
        let port = usize::from(id.port);
        let mut output = Output {
            set: self.gpio.set(port).as_ptr(),
            clr: self.gpio.clr(port).as_ptr(),
            mask: id.mask(),
        };
        // Level first, then direction: no glitch on the pin.
        output.set_level(initial);
        self.configure(id, Function::Gpio, Pull::None);
        // SAFETY: only the direction bit of the pin claimed above changes.
        self.gpio
            .dir(port)
            .modify(|r, w| unsafe { w.bits(r.bits() | id.mask()) });
        output
    }

    /// Returns a pin to its reset state: GPIO input with pull-up.
    ///
    /// # Panics
    /// If the pin was handed out before.
    pub fn reset_state(&mut self, id: PinId) {
        assert!(self.claimed[usize::from(id.port)] & id.mask() == 0);
        // SAFETY: only the direction bit of this unclaimed pin changes.
        self.gpio
            .dir(usize::from(id.port))
            .modify(|r, w| unsafe { w.bits(r.bits() & !id.mask()) });
        self.configure(id, Function::Gpio, Pull::Up);
    }

    /// Hands a pin over to an on-chip peripheral.
    ///
    /// # Panics
    /// If the pin was handed out before.
    pub(crate) fn peripheral(&mut self, id: PinId, function: Function, pull: Pull) {
        self.claim(id);
        self.configure(id, function, pull);
    }
}

/// A push-pull output pin.
pub struct Output {
    set: *mut u32,
    clr: *mut u32,
    mask: u32,
}

// SAFETY: the pointers refer to memory mapped FIOSET/FIOCLR registers that
// exist for the whole program, and writes to them are atomic and only affect
// the pin this value exclusively owns.
unsafe impl Send for Output {}

impl Output {
    /// Drives the pin to 3.3 V.
    #[inline(always)]
    pub fn set_high(&mut self) {
        // SAFETY: see `impl Send`; writing 1 bits to FIOSET only affects our pin.
        unsafe { self.set.write_volatile(self.mask) }
    }

    /// Drives the pin to 0 V.
    #[inline(always)]
    pub fn set_low(&mut self) {
        // SAFETY: see `impl Send`; writing 1 bits to FIOCLR only affects our pin.
        unsafe { self.clr.write_volatile(self.mask) }
    }

    /// Drives the pin to `level`.
    #[inline(always)]
    pub fn set_level(&mut self, level: Level) {
        match level {
            Level::High => self.set_high(),
            Level::Low => self.set_low(),
        }
    }
}

impl embedded_hal::digital::ErrorType for Output {
    type Error = Infallible;
}

impl embedded_hal::digital::OutputPin for Output {
    fn set_low(&mut self) -> Result<(), Infallible> {
        Output::set_low(self);
        Ok(())
    }

    fn set_high(&mut self) -> Result<(), Infallible> {
        Output::set_high(self);
        Ok(())
    }
}
