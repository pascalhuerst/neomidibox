//! Renders the analyzer picture on the host, for working on the layout
//! without hardware:
//!
//! ```text
//! cargo run -p neomidibox-analyzer --example preview -- target/preview.pgm
//! ```
//!
//! Plays a short scripted performance into the analyzer and writes the
//! resulting picture as a PGM image, enlarged and with gaps between the
//! panels like on the real device.

use std::fs;

use neomidibox_analyzer::Analyzer;
use neomidibox_display::{FrameBuffer, PANEL_HEIGHT, PANEL_WIDTH};
use neomidibox_midi::Parser;

const PANELS: usize = 6;
const SCALE: usize = 2;
const GAP: usize = 6;

fn main() {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "target/preview.pgm".into());

    let mut analyzer = Analyzer::new();
    let mut parser = Parser::new();
    let mut now = 0u32;
    let mut feed = |analyzer: &mut Analyzer, now: u32, bytes: &[u8]| {
        for &byte in bytes {
            if let Some(message) = parser.feed(byte) {
                analyzer.handle(now, message);
            }
        }
    };

    // 126.5 BPM clock, running for the whole script.
    let pulse_us = (60e6 / 126.5 / 24.0) as u32;
    // (time in ms, bytes)
    let script: &[(u32, &[u8])] = &[
        (0, &[0xFA]),
        (50, &[0xC0, 5]),
        (100, &[0x90, 36, 100]),
        (350, &[0x80, 36, 0]),
        (400, &[0x90, 48, 90, 55, 80]),
        (700, &[0x80, 48, 0, 55, 0]),
        (800, &[0x99, 38, 127]),
        (830, &[0x89, 38, 0]),
        (900, &[0x90, 72, 100]),
        (1000, &[0x90, 76, 100]),
        (1100, &[0x90, 79, 100]),
        (1200, &[0x80, 72, 0, 76, 0, 79, 0]),
        (1300, &[0xB0, 1, 10]),
        (1350, &[0xB0, 1, 64]),
        (1400, &[0xE0, 0, 0x50]),
        (1500, &[0x90, 57, 99, 60, 101, 64, 87, 67, 110]),
        (1700, &[0x91, 93, 64]),
    ];

    let mut next_pulse = 0u32;
    let mut events = script.iter().peekable();
    while now <= 1_900_000 {
        while next_pulse <= now {
            feed(&mut analyzer, next_pulse, &[0xF8]);
            next_pulse += pulse_us;
        }
        while let Some((_, bytes)) = events.next_if(|(at_ms, _)| at_ms * 1000 <= now) {
            feed(&mut analyzer, now, bytes);
        }
        analyzer.tick(now);
        now += 10_000;
    }

    let mut frame = FrameBuffer::<PANELS>::new();
    analyzer
        .render(&mut frame)
        .expect("frame buffer is infallible");

    let width = PANELS * PANEL_WIDTH * SCALE + (PANELS + 1) * GAP;
    let height = PANEL_HEIGHT * SCALE + 2 * GAP;
    let mut image = vec![90u8; width * height];
    for y in 0..PANEL_HEIGHT {
        for x in 0..PANELS * PANEL_WIDTH {
            let value = if frame.pixel(x, y) == Some(true) {
                255
            } else {
                0
            };
            let left = GAP + x * SCALE + (x / PANEL_WIDTH) * GAP;
            let top = GAP + y * SCALE;
            for dy in 0..SCALE {
                for dx in 0..SCALE {
                    image[(top + dy) * width + left + dx] = value;
                }
            }
        }
    }

    let mut file = format!("P5\n{width} {height}\n255\n").into_bytes();
    file.extend_from_slice(&image);
    fs::write(&path, file).expect("cannot write the image");
    println!("wrote {path}");
}
