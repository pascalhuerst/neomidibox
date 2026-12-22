//! MIDI input (the MIDI IN1 socket) on UART1.
//!
//! Bytes are received by interrupt, time stamped on arrival and queued, so
//! the application may be busy for a while (e.g. updating the displays)
//! without losing data or timing information.

use core::cell::RefCell;
use core::sync::atomic::{AtomicU32, Ordering};

use cortex_m::peripheral::NVIC;
use cortex_m_rt::interrupt;
use critical_section::Mutex;
use heapless::spsc::{Consumer, Producer, Queue};

use crate::clock::Clocks;
use crate::gpio::{Function, Pins, Pull};
// The `#[interrupt]` attribute looks the handler name up in an enum that
// must be in scope under this name.
use crate::pac::{self, Interrupt as interrupt};
use crate::{pins, time};

/// MIDI bit rate.
const BAUD: u32 = 31_250;
/// The UART samples each bit 16 times.
const OVERSAMPLING: u32 = 16;

/// Bytes that can wait for the application: at most 3125 bytes arrive per
/// second, so this covers more than 80 ms.
const QUEUE_SIZE: usize = 256;

// Register bits (UM10360 chapter 15.4).
const IER_RX_DATA: u32 = 1 << 0;
/// FIFOs on (required for the UART to work at all) and emptied; interrupt
/// on every received character, for accurate time stamps.
const FCR_ENABLE_AND_RESET: u32 = 0b0000_0111;
const LCR_8N1: u32 = 0b0000_0011;
const LCR_DIVISOR_ACCESS: u32 = 1 << 7;
/// Fractional divider off: DIVADDVAL = 0, MULVAL = 1.
const FDR_OFF: u32 = 0x10;
const LSR_DATA_READY: u32 = 1 << 0;
const LSR_OVERRUN: u32 = 1 << 1;
/// Parity, framing or break: the character on top of the FIFO is garbage.
const LSR_BAD_CHARACTER: u32 = 0b0001_1100;

/// A received byte.
#[derive(Clone, Copy, Debug)]
pub struct Received {
    /// [`time::micros`] when the byte was taken from the UART; this is
    /// within some ten microseconds of the end of its stop bit.
    pub timestamp_us: u32,
    /// The byte.
    pub byte: u8,
}

/// Sending end of the queue, used by the interrupt handler.
static PRODUCER: Mutex<RefCell<Option<Producer<'static, Received>>>> =
    Mutex::new(RefCell::new(None));

/// Bytes lost to line errors, UART overruns or a full queue.
static LOST: AtomicU32 = AtomicU32::new(0);

/// Receiver of the MIDI IN1 socket.
pub struct MidiIn {
    queue: Consumer<'static, Received>,
}

impl MidiIn {
    /// Sets up UART1 for MIDI and starts receiving. Returns `None` if
    /// called a second time.
    ///
    /// Reception really starts once interrupts are enabled globally.
    pub(crate) fn new(
        uart: pac::Uart1,
        syscon: &pac::Syscon,
        pins: &mut Pins,
        clocks: &Clocks,
    ) -> Option<Self> {
        let queue = cortex_m::singleton!(: Queue<Received, QUEUE_SIZE> = Queue::new())?;
        let (producer, consumer) = queue.split();
        critical_section::with(|cs| PRODUCER.borrow(cs).replace(Some(producer)));

        syscon.pconp().modify(|_, w| w.pcuart1().set_bit());

        let divisor = clocks.pclk_hz() / (OVERSAMPLING * BAUD);
        debug_assert!(clocks.pclk_hz().is_multiple_of(OVERSAMPLING * BAUD));
        debug_assert!(divisor > 0 && divisor <= 0xFF);

        // The bootloader may have used the UART: start from scratch.
        // SAFETY: all values are composed of the documented bits above, with
        // reserved bits written as zero, and the divisor was checked.
        unsafe {
            uart.ier().write(|w| w.bits(0));
            uart.lcr().write(|w| w.bits(LCR_8N1 | LCR_DIVISOR_ACCESS));
            uart.dll().write(|w| w.bits(divisor));
            uart.dlm().write(|w| w.bits(0));
            uart.fdr().write(|w| w.bits(FDR_OFF));
            uart.lcr().write(|w| w.bits(LCR_8N1));
            uart.fcr().write(|w| w.bits(FCR_ENABLE_AND_RESET));
        }

        // The optocoupler output is open collector: idle level by pull-up.
        pins.peripheral(pins::MIDI_IN1, Function::Alternate2, Pull::Up);

        // Discard stale status and data, then enable the interrupt.
        let _ = uart.lsr().read();
        let _ = uart.rbr().read();
        // SAFETY: a documented bit, as above.
        uart.ier().write(|w| unsafe { w.bits(IER_RX_DATA) });
        // SAFETY: the handler below is ready, and unmasking cannot break a
        // critical section because interrupts are still disabled globally
        // or the handler only uses a critical section itself.
        unsafe { NVIC::unmask(pac::Interrupt::UART1) };

        // `uart` ends here: the interrupt handler owns the UART from now on.
        Some(Self { queue: consumer })
    }

    /// Takes the oldest received byte from the queue.
    pub fn read(&mut self) -> Option<Received> {
        self.queue.dequeue()
    }

    /// Number of bytes lost so far (line errors, or the application not
    /// reading for too long). Wraps around.
    pub fn lost_bytes(&self) -> u32 {
        LOST.load(Ordering::Relaxed)
    }
}

#[interrupt]
fn UART1() {
    // SAFETY: `MidiIn::new` consumed the peripheral singleton and nothing
    // else accesses the receive registers used here.
    let uart = unsafe { &*pac::Uart1::PTR };

    critical_section::with(|cs| {
        let mut producer = PRODUCER.borrow_ref_mut(cs);
        let mut lost = 0;
        loop {
            // Reading LSR reports and clears the errors; reading RBR then
            // takes the character they belong to and clears the interrupt.
            let status = uart.lsr().read().bits();
            if status & LSR_DATA_READY == 0 {
                break;
            }
            let byte = uart.rbr().read().bits() as u8;
            let received = Received {
                timestamp_us: time::micros(),
                byte,
            };
            if status & LSR_OVERRUN != 0 {
                lost += 1; // a later character, this one is fine
            }
            if status & LSR_BAD_CHARACTER != 0 {
                lost += 1;
                continue;
            }
            let queued = producer
                .as_mut()
                .is_some_and(|producer| producer.enqueue(received).is_ok());
            if !queued {
                lost += 1;
            }
        }
        if lost > 0 {
            LOST.fetch_add(lost, Ordering::Relaxed);
        }
    });
}
