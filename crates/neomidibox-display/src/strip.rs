//! The display driver proper: controller protocol on top of a [`PanelBus`].

use core::convert::Infallible;

use embedded_graphics_core::Pixel;
use embedded_graphics_core::draw_target::DrawTarget;
use embedded_graphics_core::geometry::{OriginDimensions, Size};
use embedded_graphics_core::pixelcolor::BinaryColor;

use crate::{FrameBuffer, PANEL_BYTES, PANEL_PAGES, PANEL_WIDTH, PanelBus, PanelMask};

/// Display controller fitted on the OLED modules.
///
/// 1.3" modules are sold as "SSD1306" but frequently carry an SH1106. The two
/// are command compatible for everything this driver uses, except that the
/// SH1106 has 132 columns of RAM with the glass connected to columns 2..=129.
/// If the picture is shifted by two pixels with a garbage stripe at one edge,
/// select [`Controller::Sh1106`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Controller {
    /// SSD1306: 128 columns, picture starts at column 0.
    Ssd1306,
    /// SH1106: 132 columns, picture starts at column 2.
    Sh1106,
}

impl Controller {
    /// Commands that differ between the controllers: supply of the panel
    /// voltage and, on the SSD1306, the addressing mode.
    const fn specific_setup(self) -> &'static [u8] {
        match self {
            Controller::Ssd1306 => &[
                cmd::SSD1306_CHARGE_PUMP,
                cmd::SSD1306_CHARGE_PUMP_ON,
                cmd::SSD1306_MEMORY_MODE,
                cmd::SSD1306_MEMORY_MODE_PAGE,
            ],
            // The SH1106 only knows page addressing.
            Controller::Sh1106 => &[cmd::SH1106_DC_DC, cmd::SH1106_DC_DC_ON],
        }
    }

    const fn column_offset(self) -> u8 {
        match self {
            Controller::Ssd1306 => 0,
            Controller::Sh1106 => 2,
        }
    }
}

/// Mounting orientation of the panels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rotation {
    /// Flex cable / pin header side at the bottom edge of the picture.
    Deg0,
    /// Panels mounted upside down.
    Deg180,
}

/// Static configuration of an [`OledStrip`].
#[derive(Clone, Copy, Debug)]
pub struct Config<const N: usize> {
    /// Controller chip on the modules.
    pub controller: Controller,
    /// Mounting orientation (applies to all panels).
    pub rotation: Rotation,
    /// Contrast (brightness) of each panel, 0..=255, listed from the leftmost
    /// panel to the rightmost one. Individual values allow evening out
    /// panels that differ in brightness.
    pub contrast: [u8; N],
    /// Chip select line of each panel, listed from the leftmost panel to the
    /// rightmost one. Change this if the panels are wired in another order.
    pub chip_selects: [u8; N],
}

impl<const N: usize> Default for Config<N> {
    fn default() -> Self {
        let mut chip_selects = [0; N];
        let mut i = 0;
        while i < N {
            chip_selects[i] = i as u8;
            i += 1;
        }
        Self {
            controller: Controller::Ssd1306,
            rotation: Rotation::Deg0,
            contrast: [0x7F; N],
            chip_selects,
        }
    }
}

/// Controller commands (identical on SSD1306 and SH1106 unless prefixed).
mod cmd {
    pub const SET_COLUMN_LOW: u8 = 0x00;
    pub const SET_COLUMN_HIGH: u8 = 0x10;
    pub const SSD1306_MEMORY_MODE: u8 = 0x20;
    pub const SSD1306_MEMORY_MODE_PAGE: u8 = 0x02;
    pub const SET_START_LINE: u8 = 0x40;
    pub const SET_CONTRAST: u8 = 0x81;
    pub const SSD1306_CHARGE_PUMP: u8 = 0x8D;
    pub const SSD1306_CHARGE_PUMP_ON: u8 = 0x14;
    pub const SEGMENT_REMAP_OFF: u8 = 0xA0;
    pub const SEGMENT_REMAP_ON: u8 = 0xA1;
    pub const RESUME_FROM_RAM: u8 = 0xA4;
    pub const NORMAL_DISPLAY: u8 = 0xA6;
    pub const SET_MULTIPLEX: u8 = 0xA8;
    pub const SH1106_DC_DC: u8 = 0xAD;
    pub const SH1106_DC_DC_ON: u8 = 0x8B;
    pub const DISPLAY_OFF: u8 = 0xAE;
    pub const DISPLAY_ON: u8 = 0xAF;
    pub const SET_PAGE: u8 = 0xB0;
    pub const COM_SCAN_INC: u8 = 0xC0;
    pub const COM_SCAN_DEC: u8 = 0xC8;
    pub const SET_DISPLAY_OFFSET: u8 = 0xD3;
    pub const SET_CLOCK_DIV: u8 = 0xD5;
    pub const SET_PRECHARGE: u8 = 0xD9;
    pub const SET_COM_PINS: u8 = 0xDA;
    pub const SET_VCOM_DESELECT: u8 = 0xDB;
}

/// `N` OLED panels in a row, driven as one `N * 128` x `64` canvas.
///
/// Draw with `embedded-graphics`, then call [`flush`](Self::flush).
///
/// The driver remembers what each panel currently shows, so a flush only
/// transfers the pages (8 pixel high rows) whose contents really differ.
/// Applications may therefore simply clear and redraw the whole canvas for
/// every frame.
pub struct OledStrip<B, const N: usize> {
    bus: B,
    frame: FrameBuffer<N>,
    /// What the panels show, as far as `shown_known` says we know it.
    shown: [[u8; PANEL_BYTES]; N],
    /// Bit per panel: `shown` matches the display RAM of that panel.
    shown_known: u8,
    config: Config<N>,
}

impl<B: PanelBus, const N: usize> OledStrip<B, N> {
    /// Creates the driver. Nothing is sent until [`init`](Self::init).
    pub fn new(bus: B, config: Config<N>) -> Self {
        Self {
            bus,
            frame: FrameBuffer::new(),
            shown: [[0; PANEL_BYTES]; N],
            shown_known: 0,
            config,
        }
    }

    fn all_panels(&self) -> PanelMask {
        self.config
            .chip_selects
            .iter()
            .fold(PanelMask::NONE, |mask, &cs| {
                mask.with(PanelMask::single(cs))
            })
    }

    /// Configures all panels, blanks their RAM and switches them on.
    ///
    /// The panels must be out of reset; give them some time after power-up.
    /// The sequence does not rely on a preceding hardware reset, so it also
    /// recovers the displays after a warm restart of the microcontroller.
    pub fn init(&mut self) -> Result<(), B::Error> {
        let (segment_remap, com_scan) = match self.config.rotation {
            Rotation::Deg0 => (cmd::SEGMENT_REMAP_ON, cmd::COM_SCAN_DEC),
            Rotation::Deg180 => (cmd::SEGMENT_REMAP_OFF, cmd::COM_SCAN_INC),
        };
        let all = self.all_panels();

        #[rustfmt::skip]
        let setup = [
            cmd::DISPLAY_OFF,
            cmd::SET_CLOCK_DIV, 0x80,
            cmd::SET_MULTIPLEX, 0x3F,
            cmd::SET_DISPLAY_OFFSET, 0x00,
            cmd::SET_START_LINE,
            segment_remap,
            com_scan,
            cmd::SET_COM_PINS, 0x12,
            cmd::SET_PRECHARGE, 0xF1,
            cmd::SET_VCOM_DESELECT, 0x40,
            cmd::RESUME_FROM_RAM,
            cmd::NORMAL_DISPLAY,
        ];
        self.bus.write_commands(all, &setup)?;
        self.bus
            .write_commands(all, self.config.controller.specific_setup())?;
        for panel in 0..N {
            self.set_contrast(panel, self.config.contrast[panel])?;
        }

        // Display RAM is random after power-up: push the frame buffer before
        // lighting the panels so they never show noise.
        self.frame.mark_all_dirty();
        self.shown_known = 0;
        self.flush()?;

        self.bus.write_commands(all, &[cmd::DISPLAY_ON])
    }

    /// Transfers every page that differs from what its panel shows.
    pub fn flush(&mut self) -> Result<(), B::Error> {
        let column = self.config.controller.column_offset();
        for panel in 0..N {
            if !self.frame.is_dirty(panel) {
                continue;
            }
            let known = self.shown_known & (1 << panel) != 0;
            // If a transfer fails half way, the panel's contents are unknown.
            self.shown_known &= !(1 << panel);

            let target = PanelMask::single(self.config.chip_selects[panel]);
            let (pages, _) = self.frame.panel(panel).as_chunks::<PANEL_WIDTH>();
            let (shown_pages, _) = self.shown[panel].as_chunks_mut::<PANEL_WIDTH>();
            debug_assert_eq!(pages.len(), PANEL_PAGES);
            for (page, (data, shown)) in pages.iter().zip(shown_pages).enumerate() {
                if known && data == shown {
                    continue;
                }
                self.bus.write_commands(
                    target,
                    &[
                        cmd::SET_PAGE | page as u8,
                        cmd::SET_COLUMN_LOW | (column & 0x0F),
                        cmd::SET_COLUMN_HIGH | (column >> 4),
                    ],
                )?;
                self.bus.write_data(target, data)?;
                *shown = *data;
            }
            self.shown_known |= 1 << panel;
            self.frame.mark_clean(panel);
        }
        Ok(())
    }

    /// Forces the next [`flush`](Self::flush) to transfer everything, e.g.
    /// after the panels lost power.
    pub fn invalidate(&mut self) {
        self.shown_known = 0;
        self.frame.mark_all_dirty();
    }

    /// Sets the contrast (brightness) of one panel, 0..=255.
    ///
    /// # Panics
    /// If `panel` is not below `N`.
    pub fn set_contrast(&mut self, panel: usize, contrast: u8) -> Result<(), B::Error> {
        self.config.contrast[panel] = contrast;
        let target = PanelMask::single(self.config.chip_selects[panel]);
        self.bus
            .write_commands(target, &[cmd::SET_CONTRAST, contrast])
    }

    /// Switches all panels on or off (sleep mode); RAM contents are kept.
    pub fn set_display_on(&mut self, on: bool) -> Result<(), B::Error> {
        let all = self.all_panels();
        let command = if on {
            cmd::DISPLAY_ON
        } else {
            cmd::DISPLAY_OFF
        };
        self.bus.write_commands(all, &[command])
    }

    /// Read access to the frame buffer.
    pub fn frame(&self) -> &FrameBuffer<N> {
        &self.frame
    }

    /// Direct access to the frame buffer.
    pub fn frame_mut(&mut self) -> &mut FrameBuffer<N> {
        &mut self.frame
    }

    /// Gives the bus back.
    pub fn release(self) -> B {
        self.bus
    }
}

impl<B, const N: usize> OriginDimensions for OledStrip<B, N> {
    fn size(&self) -> Size {
        self.frame.size()
    }
}

/// Drawing only modifies the frame buffer and therefore cannot fail.
impl<B, const N: usize> DrawTarget for OledStrip<B, N> {
    type Color = BinaryColor;
    type Error = Infallible;

    fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = Pixel<Self::Color>>,
    {
        self.frame.draw_iter(pixels)
    }

    fn clear(&mut self, color: Self::Color) -> Result<(), Self::Error> {
        self.frame.clear(color)
    }
}

#[cfg(test)]
mod tests {
    use embedded_graphics::prelude::*;
    use embedded_graphics::primitives::{PrimitiveStyle, Rectangle};

    use super::*;

    #[derive(Debug, PartialEq, Eq, Clone)]
    enum Transfer {
        Commands(u8, Vec<u8>),
        Data(u8, Vec<u8>),
    }

    #[derive(Default)]
    struct MockBus(Vec<Transfer>);

    impl PanelBus for MockBus {
        type Error = Infallible;

        fn write_commands(&mut self, panels: PanelMask, bytes: &[u8]) -> Result<(), Infallible> {
            self.0
                .push(Transfer::Commands(panels.bits(), bytes.to_vec()));
            Ok(())
        }

        fn write_data(&mut self, panels: PanelMask, bytes: &[u8]) -> Result<(), Infallible> {
            self.0.push(Transfer::Data(panels.bits(), bytes.to_vec()));
            Ok(())
        }
    }

    fn initialised<const N: usize>(config: Config<N>) -> OledStrip<MockBus, N> {
        let mut strip = OledStrip::new(MockBus::default(), config);
        strip.init().unwrap();
        strip.bus.0.clear();
        strip
    }

    #[test]
    fn init_configures_all_panels_at_once_and_blanks_before_switching_on() {
        let mut strip = OledStrip::<_, 6>::new(MockBus::default(), Config::default());
        strip.init().unwrap();
        let log = &strip.bus.0;

        let Transfer::Commands(mask, setup) = &log[0] else {
            panic!("expected setup commands first");
        };
        assert_eq!(*mask, 0b0011_1111);
        assert_eq!(setup[0], cmd::DISPLAY_OFF);
        assert!(!setup.contains(&cmd::DISPLAY_ON));

        assert_eq!(
            log[1],
            Transfer::Commands(0b0011_1111, vec![0x8D, 0x14, 0x20, 0x02])
        );

        // Two setup transfers, contrast per panel, then
        // 6 panels * 8 pages * (address + data), then display on.
        assert_eq!(log.len(), 2 + 6 + 6 * 8 * 2 + 1);
        assert!(log[2..log.len() - 1].iter().all(|t| match t {
            Transfer::Commands(mask, _) => mask.count_ones() == 1,
            Transfer::Data(mask, data) => mask.count_ones() == 1 && data == &[0u8; 128],
        }));
        assert_eq!(
            log.last(),
            Some(&Transfer::Commands(0b0011_1111, vec![cmd::DISPLAY_ON]))
        );
    }

    #[test]
    fn flush_only_transfers_modified_pages() {
        let mut strip = initialised::<6>(Config::default());

        // One pixel on the fifth panel: column 7, row 9 -> page 1, bit 1.
        Pixel(Point::new(4 * 128 + 7, 9), BinaryColor::On)
            .draw(&mut strip)
            .unwrap();
        strip.flush().unwrap();

        let log = &strip.bus.0;
        assert_eq!(log.len(), 2);
        assert_eq!(log[0], Transfer::Commands(1 << 4, vec![0xB1, 0x00, 0x10]));
        let Transfer::Data(mask, data) = &log[1] else {
            panic!("expected page data");
        };
        assert_eq!(*mask, 1 << 4);
        assert_eq!(data.len(), 128);
        assert_eq!(data[7], 0b0000_0010);
        assert_eq!(data.iter().filter(|&&b| b != 0).count(), 1);

        strip.bus.0.clear();
        strip.flush().unwrap();
        assert!(strip.bus.0.is_empty(), "nothing changed, nothing sent");
    }

    #[test]
    fn redrawing_the_same_picture_transfers_nothing() {
        let mut strip = initialised::<2>(Config::default());
        let draw = |strip: &mut OledStrip<MockBus, 2>| {
            strip.clear(BinaryColor::Off).unwrap();
            Rectangle::new(Point::new(100, 4), Size::new(60, 30))
                .into_styled(PrimitiveStyle::with_stroke(BinaryColor::On, 1))
                .draw(strip)
                .unwrap();
            strip.flush().unwrap();
        };

        draw(&mut strip);
        assert!(!strip.bus.0.is_empty());
        strip.bus.0.clear();

        draw(&mut strip);
        assert!(strip.bus.0.is_empty(), "clear + identical redraw is free");

        strip.invalidate();
        strip.flush().unwrap();
        assert_eq!(strip.bus.0.len(), 2 * 8 * 2, "everything is sent again");
    }

    #[test]
    fn a_shape_spanning_two_panels_updates_both() {
        let mut strip = initialised::<6>(Config::default());

        Rectangle::new(Point::new(120, 0), Size::new(16, 8))
            .into_styled(PrimitiveStyle::with_fill(BinaryColor::On))
            .draw(&mut strip)
            .unwrap();
        strip.flush().unwrap();

        let touched: Vec<u8> = strip
            .bus
            .0
            .iter()
            .filter_map(|t| match t {
                Transfer::Data(mask, data) if data.iter().any(|&b| b != 0) => Some(*mask),
                _ => None,
            })
            .collect();
        assert_eq!(touched, vec![0b01, 0b10]);
        assert_eq!(strip.frame().panel(0)[120..128], [0xFF; 8]);
        assert_eq!(strip.frame().panel(1)[0..8], [0xFF; 8]);
    }

    #[test]
    fn chip_select_order_is_configurable() {
        let mut strip = initialised::<3>(Config {
            chip_selects: [2, 1, 0],
            ..Config::default()
        });

        Pixel(Point::new(0, 0), BinaryColor::On)
            .draw(&mut strip)
            .unwrap();
        strip.flush().unwrap();

        // The leftmost panel hangs on chip select 2.
        assert!(
            strip
                .bus
                .0
                .iter()
                .all(|t| matches!(t, Transfer::Commands(0b100, _) | Transfer::Data(0b100, _)))
        );
    }

    #[test]
    fn sh1106_pages_start_at_column_two() {
        let mut strip = initialised::<1>(Config {
            controller: Controller::Sh1106,
            ..Config::default()
        });

        strip.clear(BinaryColor::On).unwrap();
        strip.flush().unwrap();

        assert_eq!(
            strip.bus.0[0],
            Transfer::Commands(1, vec![0xB0, 0x02, 0x10])
        );
    }

    #[test]
    fn sh1106_gets_its_own_power_setup_and_no_ssd1306_commands() {
        let mut strip = OledStrip::<_, 1>::new(
            MockBus::default(),
            Config {
                controller: Controller::Sh1106,
                ..Config::default()
            },
        );
        strip.init().unwrap();

        assert_eq!(strip.bus.0[1], Transfer::Commands(1, vec![0xAD, 0x8B]));
        let Transfer::Commands(_, setup) = &strip.bus.0[0] else {
            panic!("expected setup commands first");
        };
        assert!(!setup.contains(&0x8D) && !setup.contains(&0x20));
    }

    #[test]
    fn each_panel_gets_its_own_contrast() {
        let mut strip = OledStrip::<_, 3>::new(
            MockBus::default(),
            Config {
                contrast: [10, 20, 30],
                chip_selects: [1, 2, 3],
                ..Config::default()
            },
        );
        strip.init().unwrap();
        assert_eq!(
            strip.bus.0[2..5],
            [
                Transfer::Commands(0b0010, vec![0x81, 10]),
                Transfer::Commands(0b0100, vec![0x81, 20]),
                Transfer::Commands(0b1000, vec![0x81, 30]),
            ]
        );

        strip.bus.0.clear();
        strip.set_contrast(1, 99).unwrap();
        assert_eq!(strip.bus.0, [Transfer::Commands(0b0100, vec![0x81, 99])]);
    }

    #[test]
    fn rotation_selects_scan_direction() {
        for (rotation, expected) in [
            (Rotation::Deg0, [cmd::SEGMENT_REMAP_ON, cmd::COM_SCAN_DEC]),
            (
                Rotation::Deg180,
                [cmd::SEGMENT_REMAP_OFF, cmd::COM_SCAN_INC],
            ),
        ] {
            let mut strip = OledStrip::<_, 1>::new(
                MockBus::default(),
                Config {
                    rotation,
                    ..Config::default()
                },
            );
            strip.init().unwrap();
            let Transfer::Commands(_, setup) = &strip.bus.0[0] else {
                panic!("expected setup commands first");
            };
            assert!(setup.windows(2).any(|w| w == expected));
        }
    }
}
