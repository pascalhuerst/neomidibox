//! neomidibox firmware.
//!
//! Current state: board bring-up. Initialises the six OLED panels on J15 and
//! shows a test picture that makes the panel order and orientation obvious.

#![no_std]
#![no_main]

use core::panic::PanicInfo;

use cortex_m_rt::{ExceptionFrame, entry, exception};
use embedded_graphics::mono_font::MonoTextStyle;
use embedded_graphics::mono_font::ascii::{FONT_6X10, FONT_10X20};
use embedded_graphics::pixelcolor::BinaryColor;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::{PrimitiveStyle, Rectangle};
use embedded_graphics::text::{Alignment, Text};
use neomidibox_bsp::fatal::{self, Fault};
use neomidibox_bsp::j15::J15Oled;
use neomidibox_bsp::{Board, boot, time};
use neomidibox_display::{Config, Controller, OledStrip, PANEL_HEIGHT, PANEL_WIDTH};

/// Number of OLED panels mounted side by side.
const PANELS: usize = 6;
type Display = OledStrip<J15Oled, PANELS>;

const WIDTH: i32 = (PANELS * PANEL_WIDTH) as i32;
const HEIGHT: i32 = PANEL_HEIGHT as i32;

/// Shows the brightness calibration picture instead of the test picture:
/// a large lit area per panel plus its contrast setting, for comparing the
/// panels by eye while tuning `PANEL_CONTRAST`.
const CALIBRATE_BRIGHTNESS: bool = false;

/// Contrast per panel, left to right, chosen so that the panels of this
/// unit look equally bright (they differ considerably at equal settings).
const PANEL_CONTRAST: [u8; PANELS] = [112, 112, 75, 112, 127, 55];

/// The panels' RC reset circuits need this long after power-up.
const DISPLAY_POWER_UP_MS: u32 = 500;
const FRAME_PERIOD_MS: u32 = 20;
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
    } else {
        draw_test_picture(display, &config.chip_selects);
    }
    let Ok(()) = display.flush();

    let mut marker = Marker::new();
    let mut next_frame = time::millis();
    let mut next_heartbeat = next_frame;
    loop {
        let now = time::millis();
        if is_due(now, next_frame) {
            next_frame = next_frame.wrapping_add(FRAME_PERIOD_MS);
            if !CALIBRATE_BRIGHTNESS {
                marker.advance(display);
                let Ok(()) = display.flush();
            }
        }
        if is_due(now, next_heartbeat) {
            next_heartbeat = next_heartbeat.wrapping_add(HEARTBEAT_PERIOD_MS);
            board.led.toggle();
        }
        cortex_m::asm::wfi();
    }
}

/// Wrap-safe "has `deadline` passed" for millisecond timestamps.
fn is_due(now: u32, deadline: u32) -> bool {
    now.wrapping_sub(deadline) < u32::MAX / 2
}

/// A frame around the whole strip and, per panel, its position (counted from
/// the left) and the chip select line it is expected on.
fn draw_test_picture(display: &mut Display, chip_selects: &[u8; PANELS]) {
    let big = MonoTextStyle::new(&FONT_10X20, BinaryColor::On);
    let small = MonoTextStyle::new(&FONT_6X10, BinaryColor::On);

    // Drawing into the frame buffer is infallible.
    let Ok(()) = display.clear(BinaryColor::Off);
    let Ok(()) = Rectangle::new(Point::zero(), Size::new(WIDTH as u32, HEIGHT as u32))
        .into_styled(PrimitiveStyle::with_stroke(BinaryColor::On, 1))
        .draw(display);

    for (panel, &chip_select) in chip_selects.iter().enumerate() {
        let centre = (panel * PANEL_WIDTH + PANEL_WIDTH / 2) as i32;
        let position = [b'1' + panel as u8];
        let line = [b'C', b'S', b'0' + chip_select];
        let texts = [
            ("neomidibox", 14, small),
            (ascii(&position), 38, big),
            (ascii(&line), 50, small),
        ];
        for (text, baseline, style) in texts {
            let Ok(_) =
                Text::with_alignment(text, Point::new(centre, baseline), style, Alignment::Center)
                    .draw(display);
        }
    }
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

/// Views single digit labels built from ASCII bytes as text.
fn ascii(bytes: &[u8]) -> &str {
    core::str::from_utf8(bytes).unwrap_or("?")
}

/// A block running along the bottom of the strip, across all panels: shows
/// that the firmware is alive and that the panels are in the right order.
struct Marker {
    x: i32,
}

impl Marker {
    const SIZE: Size = Size::new(12, 4);
    const Y: i32 = HEIGHT - 8;
    const MIN_X: i32 = 3;
    const MAX_X: i32 = WIDTH - 3 - Self::SIZE.width as i32;
    const STEP: i32 = 4;

    const fn new() -> Self {
        Self { x: Self::MIN_X }
    }

    fn draw(&self, display: &mut Display, color: BinaryColor) {
        let Ok(()) = Rectangle::new(Point::new(self.x, Self::Y), Self::SIZE)
            .into_styled(PrimitiveStyle::with_fill(color))
            .draw(display);
    }

    fn advance(&mut self, display: &mut Display) {
        self.draw(display, BinaryColor::Off);
        self.x += Self::STEP;
        if self.x > Self::MAX_X {
            self.x = Self::MIN_X;
        }
        self.draw(display, BinaryColor::On);
    }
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
