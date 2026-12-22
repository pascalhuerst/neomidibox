//! RAM copy of the display contents.

use core::convert::Infallible;

use embedded_graphics_core::Pixel;
use embedded_graphics_core::draw_target::DrawTarget;
use embedded_graphics_core::geometry::{OriginDimensions, Size};
use embedded_graphics_core::pixelcolor::BinaryColor;

use crate::{MAX_PANELS, PANEL_BYTES, PANEL_HEIGHT, PANEL_WIDTH};

/// Frame buffer for `N` panels arranged left to right.
///
/// Each panel is stored in the controller's native layout: 8 pages of 128
/// column bytes, bit 0 being the topmost pixel of the page. A page can thus be
/// sent to the display without any conversion.
///
/// The buffer tracks which panels were modified since the last flush.
pub struct FrameBuffer<const N: usize> {
    panels: [[u8; PANEL_BYTES]; N],
    dirty: u8,
}

impl<const N: usize> FrameBuffer<N> {
    /// Total width of the canvas in pixels.
    pub const WIDTH: usize = N * PANEL_WIDTH;
    /// Height of the canvas in pixels.
    pub const HEIGHT: usize = PANEL_HEIGHT;

    /// Creates a blank frame buffer with every panel marked as modified.
    pub const fn new() -> Self {
        const { assert!(N >= 1 && N <= MAX_PANELS) };
        Self {
            panels: [[0; PANEL_BYTES]; N],
            dirty: Self::all_dirty(),
        }
    }

    const fn all_dirty() -> u8 {
        (((1u16) << N) - 1) as u8
    }

    /// Sets a single pixel; coordinates outside the canvas are ignored.
    pub fn set_pixel(&mut self, x: usize, y: usize, on: bool) {
        if x >= Self::WIDTH || y >= Self::HEIGHT {
            return;
        }
        let panel = x / PANEL_WIDTH;
        let byte = &mut self.panels[panel][(y / 8) * PANEL_WIDTH + x % PANEL_WIDTH];
        let bit = 1 << (y % 8);
        let new = if on { *byte | bit } else { *byte & !bit };
        if new != *byte {
            *byte = new;
            self.dirty |= 1 << panel;
        }
    }

    /// Returns the state of a pixel, `None` outside the canvas.
    pub fn pixel(&self, x: usize, y: usize) -> Option<bool> {
        if x >= Self::WIDTH || y >= Self::HEIGHT {
            return None;
        }
        let byte = self.panels[x / PANEL_WIDTH][(y / 8) * PANEL_WIDTH + x % PANEL_WIDTH];
        Some(byte & (1 << (y % 8)) != 0)
    }

    /// Fills the whole canvas.
    pub fn fill(&mut self, on: bool) {
        let value = if on { 0xFF } else { 0x00 };
        for (index, panel) in self.panels.iter_mut().enumerate() {
            if panel.iter().any(|&b| b != value) {
                panel.fill(value);
                self.dirty |= 1 << index;
            }
        }
    }

    /// Raw page-ordered contents of one panel.
    pub fn panel(&self, panel: usize) -> &[u8; PANEL_BYTES] {
        &self.panels[panel]
    }

    /// Whether `panel` changed since it was last marked clean.
    pub fn is_dirty(&self, panel: usize) -> bool {
        self.dirty & (1 << panel) != 0
    }

    /// Marks `panel` as transferred.
    pub fn mark_clean(&mut self, panel: usize) {
        self.dirty &= !(1 << panel);
    }

    /// Forces every panel to be transferred on the next flush.
    pub fn mark_all_dirty(&mut self) {
        self.dirty = Self::all_dirty();
    }
}

impl<const N: usize> Default for FrameBuffer<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> OriginDimensions for FrameBuffer<N> {
    fn size(&self) -> Size {
        Size::new(Self::WIDTH as u32, Self::HEIGHT as u32)
    }
}

impl<const N: usize> DrawTarget for FrameBuffer<N> {
    type Color = BinaryColor;
    type Error = Infallible;

    fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = Pixel<Self::Color>>,
    {
        for Pixel(point, color) in pixels {
            if let (Ok(x), Ok(y)) = (usize::try_from(point.x), usize::try_from(point.y)) {
                self.set_pixel(x, y, color.is_on());
            }
        }
        Ok(())
    }

    fn clear(&mut self, color: Self::Color) -> Result<(), Self::Error> {
        self.fill(color.is_on());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_land_in_the_right_panel_page_and_bit() {
        let mut fb = FrameBuffer::<6>::new();
        for panel in 0..6 {
            fb.mark_clean(panel);
        }

        // Third panel, column 5, row 19 -> page 2, bit 3.
        fb.set_pixel(2 * 128 + 5, 19, true);

        assert_eq!(fb.panel(2)[2 * 128 + 5], 1 << 3);
        assert_eq!(fb.pixel(2 * 128 + 5, 19), Some(true));
        assert_eq!(fb.pixel(2 * 128 + 5, 18), Some(false));
        for panel in 0..6 {
            assert_eq!(fb.is_dirty(panel), panel == 2);
        }
    }

    #[test]
    fn unchanged_pixels_do_not_dirty_a_panel() {
        let mut fb = FrameBuffer::<2>::new();
        fb.mark_clean(0);
        fb.mark_clean(1);

        fb.set_pixel(3, 3, false);
        fb.fill(false);

        assert!(!fb.is_dirty(0));
        assert!(!fb.is_dirty(1));
    }

    #[test]
    fn out_of_range_coordinates_are_ignored() {
        let mut fb = FrameBuffer::<2>::new();
        fb.set_pixel(256, 0, true);
        fb.set_pixel(0, 64, true);

        assert!(fb.panel(0).iter().chain(fb.panel(1)).all(|&b| b == 0));
        assert_eq!(fb.pixel(256, 0), None);
    }

    #[test]
    fn new_buffer_is_fully_dirty() {
        let fb = FrameBuffer::<8>::new();
        assert!((0..8).all(|p| fb.is_dirty(p)));
    }
}
