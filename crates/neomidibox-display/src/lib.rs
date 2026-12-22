//! Driver for a row of SSD1306 / SH1106 OLED panels that share one serial bus.
//!
//! The panels sit next to each other and are presented as **one** wide
//! monochrome canvas (`N * 128` x `64` pixels) that implements
//! [`embedded_graphics_core::draw_target::DrawTarget`]. Drawing only touches
//! a RAM frame buffer; [`OledStrip::flush`] transfers the panels that actually
//! changed.
//!
//! The crate knows nothing about the microcontroller: the board support crate
//! implements [`PanelBus`], which keeps everything here testable on the host.

#![cfg_attr(not(test), no_std)]

mod bus;
mod framebuffer;
mod strip;

pub use bus::{PanelBus, PanelMask};
pub use framebuffer::FrameBuffer;
pub use strip::{Config, Controller, OledStrip, Rotation};

/// Width of a single panel in pixels.
pub const PANEL_WIDTH: usize = 128;
/// Height of a single panel in pixels.
pub const PANEL_HEIGHT: usize = 64;
/// Number of 8 pixel high pages of a panel.
pub const PANEL_PAGES: usize = PANEL_HEIGHT / 8;
/// Size of the frame buffer of a single panel in bytes.
pub const PANEL_BYTES: usize = PANEL_WIDTH * PANEL_PAGES;
/// Maximum number of panels on one bus (limited by the 8 bit [`PanelMask`]).
pub const MAX_PANELS: usize = 8;
