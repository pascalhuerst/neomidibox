//! neomidibox firmware.
//!
//! Current application: the MIDI monitor. Whatever arrives at MIDI IN1 is shown
//! on the six OLED panels on J15, see [`neomidibox_analyzer`].

#![no_std]
#![no_main]

use core::panic::PanicInfo;

use cortex_m_rt::{ExceptionFrame, entry, exception};
use embedded_graphics::mono_font::MonoTextStyle;
use embedded_graphics::mono_font::ascii::FONT_6X10;
use embedded_graphics::pixelcolor::BinaryColor;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::{PrimitiveStyle, Rectangle};
use embedded_graphics::text::{Alignment, Text};
use neomidibox_analyzer::Analyzer;
use neomidibox_bsp::fatal::{self, Fault};
use neomidibox_bsp::j15::J15Oled;
use neomidibox_bsp::{Board, boot, time};
use neomidibox_display::{Config, Controller, OledStrip, PANEL_WIDTH};
use neomidibox_midi::Parser;

/// Number of OLED panels mounted side by side.
const PANELS: usize = 6;
type Display = OledStrip<J15Oled, PANELS>;

// The analyzer's layout is made for exactly this strip.
const _: () = assert!(PANELS * PANEL_WIDTH == neomidibox_analyzer::WIDTH as usize);

/// Shows the brightness calibration picture instead of the application: a
/// large lit area per panel plus its contrast setting, for comparing the
/// panels by eye while tuning `PANEL_CONTRAST`.
const CALIBRATE_BRIGHTNESS: bool = false;

/// Contrast per panel, left to right, chosen so that the panels of this
/// unit look equally bright (they differ considerably at equal settings).
const PANEL_CONTRAST: [u8; PANELS] = [112, 112, 75, 112, 127, 55];

/// The panels' RC reset circuits need this long after power-up.
const DISPLAY_POWER_UP_MS: u32 = 500;
/// 25 frames per second: one piano roll row per frame.
const FRAME_PERIOD_MS: u32 = 40;
const HEARTBEAT_PERIOD_MS: u32 = 500;

#[entry]
fn main() -> ! {
    let Some(mut board) = Board::take() else {
        fatal::halt(Fault::Panic)
    };

    time::delay_ms(DISPLAY_POWER_UP_MS);

    let config = Config {
        controller: Controller::Sh1106,
        // On this unit the panels hang on J15 D1..D6; D0 and D7 are unused.
        chip_selects: [1, 2, 3, 4, 5, 6],
        contrast: PANEL_CONTRAST,
        ..Config::default()
    };

    // The frame buffer is several kilobytes: keep it off the stack.
    let display: &'static mut Display = cortex_m::singleton!(
        : Display = OledStrip::new(board.oled_bus, config)
    )
    .expect("singleton is taken exactly once");

    let Ok(()) = display.init();
    if CALIBRATE_BRIGHTNESS {
        draw_calibration_picture(display, &config.contrast);
        let Ok(()) = display.flush();
    }

    let analyzer: &'static mut Analyzer =
        cortex_m::singleton!(: Analyzer = Analyzer::new()).expect("taken exactly once");
    let mut parser = Parser::new();

    let mut next_frame = time::millis();
    let mut next_heartbeat = next_frame;
    loop {
        // Received bytes carry their time of arrival, so it does not matter
        // that they wait in the queue while a frame is sent to the panels.
        while let Some(received) = board.midi_in.read() {
            if let Some(message) = parser.feed(received.byte) {
                analyzer.handle(received.timestamp_us, message);
            }
        }

        let now = time::millis();
        if is_due(now, next_frame) {
            next_frame = next_frame.wrapping_add(FRAME_PERIOD_MS);
            if is_due(now, next_frame) {
                // Fell behind by a whole frame: do not try to catch up.
                next_frame = now.wrapping_add(FRAME_PERIOD_MS);
            }
            analyzer.tick(time::micros());
            if !CALIBRATE_BRIGHTNESS {
                // Drawing into the frame buffer is infallible.
                let Ok(()) = analyzer.render(display);
                let Ok(()) = display.flush();
            }
        }
        if is_due(now, next_heartbeat) {
            next_heartbeat = next_heartbeat.wrapping_add(HEARTBEAT_PERIOD_MS);
            board.led.toggle();
        }
        // Sleep until the next interrupt: a MIDI byte or, at the latest, the
        // 1 ms tick.
        cortex_m::asm::wfi();
    }
}

/// Wrap-safe "has `deadline` passed" for millisecond timestamps.
fn is_due(now: u32, deadline: u32) -> bool {
    now.wrapping_sub(deadline) < u32::MAX / 2
}

/// Per panel: a lit block that is large enough to judge brightness, and
/// below it the panel's position and contrast setting.
fn draw_calibration_picture(display: &mut Display, contrast: &[u8; PANELS]) {
    let small = MonoTextStyle::new(&FONT_6X10, BinaryColor::On);

    let Ok(()) = display.clear(BinaryColor::Off);
    for (panel, &contrast) in contrast.iter().enumerate() {
        let left = (panel * PANEL_WIDTH) as i32;
        let Ok(()) = Rectangle::new(Point::new(left + 8, 4), Size::new(112, 40))
            .into_styled(PrimitiveStyle::with_fill(BinaryColor::On))
            .draw(display);

        let label = [
            b'1' + panel as u8,
            b':',
            b' ',
            b'0' + contrast / 100,
            b'0' + contrast / 10 % 10,
            b'0' + contrast % 10,
        ];
        let centre = left + (PANEL_WIDTH / 2) as i32;
        let Ok(_) = Text::with_alignment(
            ascii(&label),
            Point::new(centre, 58),
            small,
            Alignment::Center,
        )
        .draw(display);
    }
}

/// Views labels built from ASCII bytes as text.
fn ascii(bytes: &[u8]) -> &str {
    core::str::from_utf8(bytes).unwrap_or("?")
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    fatal::halt(Fault::Panic)
}

#[exception]
unsafe fn HardFault(_frame: &ExceptionFrame) -> ! {
    fatal::halt(Fault::HardFault)
}

/// Interrupts and exceptions without a handler.
///
/// A device interrupt can get here if the bootloader left its source enabled
/// and it fires before `Board::take` has cleaned up: silence it and carry on.
/// Anything else is a bug.
#[exception]
unsafe fn DefaultHandler(irqn: i16) {
    match u8::try_from(irqn) {
        Ok(irqn) => boot::mask_unhandled_irq(irqn),
        Err(_) => fatal::halt(Fault::UnexpectedException),
    }
}
