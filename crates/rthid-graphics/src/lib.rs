#![doc = include_str!("../README.md")]

mod fit;
mod sixel;

use std::{
    io::{self, Write},
    time::Duration,
};

use image::RgbaImage;
use ratatui::{
    buffer::{Buffer, CellDiffOption},
    layout::{Rect, Size},
    widgets::Widget,
};
use ratatui_image::{
    Image, Resize,
    errors::Errors,
    picker::{
        Capability, Picker, ProtocolType,
        cap_parser::{Parser, QueryStdioOptions},
    },
    protocol::{Protocol, kitty::Kitty},
};

/// Image renderer for one detected protocol. Keep one per process, since all instances share
/// a pinned Kitty image id, and drop it before leaving the alternate screen.
pub struct Graphics {
    picker: Picker,
    // Only a detected Kitty renderer deletes its image.
    delete_on_drop: bool,
    name: &'static str,
    cache: Option<Encoded>,
    error: Option<String>,
    placement: Option<Rect>,
    #[cfg(test)]
    builds: u32,
}

struct Encoded {
    key: u64,
    size: Size,
    image: EncodedImage,
}

enum EncodedImage {
    Single(Protocol),
    Sixel(sixel::Bands),
}

/// Fixed id ("rth" in ASCII) so each upload replaces the last image and exit can delete it.
const KITTY_IMAGE_ID: u32 = 0x727468;

/// Picks an image protocol for the current terminal, or `None` when none is usable. Call in raw
/// mode before the first frame. It blocks up to 200 ms writing queries to stdout and enables
/// `allow-passthrough` for the pane inside tmux.
pub fn detect() -> Option<Graphics> {
    let terminal = Terminal::from_env(
        std::env::var("TERM_PROGRAM").ok().as_deref(),
        std::env::var("LC_TERMINAL").ok().as_deref(),
    );
    let blacklist_protocols = excluded_protocols(terminal)?;
    let picker = Picker::from_query_stdio_with_options(QueryStdioOptions {
        timeout: Duration::from_millis(200),
        blacklist_protocols,
        ..QueryStdioOptions::default()
    })
    .ok()?;
    let delete_on_drop = picker.protocol_type() == ProtocolType::Kitty;
    Graphics::new(picker, delete_on_drop)
}

/// Terminals whose protocol detection needs special handling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Terminal {
    Apple,
    Iterm2,
    Other,
}

impl Terminal {
    // LC_TERMINAL survives inside tmux, where TERM_PROGRAM becomes tmux.
    fn from_env(term_program: Option<&str>, lc_terminal: Option<&str>) -> Self {
        match (term_program, lc_terminal) {
            (Some("Apple_Terminal"), _) => Self::Apple,
            (Some("iTerm.app"), _) | (_, Some("iTerm2")) => Self::Iterm2,
            _ => Self::Other,
        }
    }
}

// None skips the query because the terminal is known to lack image support.
fn excluded_protocols(terminal: Terminal) -> Option<Vec<ProtocolType>> {
    match terminal {
        Terminal::Apple => None,
        // iTerm2 shows nothing for the Kitty placements ratatui-image sends, so force its
        // own protocol.
        Terminal::Iterm2 => Some(vec![ProtocolType::Kitty, ProtocolType::Sixel]),
        Terminal::Other => Some(Vec::new()),
    }
}

/// Deletes the pinned Kitty image so it does not linger after exit.
impl Drop for Graphics {
    fn drop(&mut self) {
        if !self.delete_on_drop {
            return;
        }
        let (start, escape, end) = Parser::tmux_start_escape_end(self.picker.tmux_detected());
        let mut stdout = io::stdout().lock();
        let _ = write!(
            stdout,
            "{start}{escape}_Ga=d,d=I,i={KITTY_IMAGE_ID}{escape}\\{end}"
        )
        .and_then(|()| stdout.flush());
    }
}

impl Graphics {
    fn new(picker: Picker, delete_on_drop: bool) -> Option<Self> {
        let name = match picker.protocol_type() {
            ProtocolType::Kitty => "kitty",
            ProtocolType::Iterm2 => "iTerm2",
            ProtocolType::Sixel => "sixel",
            ProtocolType::Halfblocks => return None,
        };
        Some(Self {
            picker,
            delete_on_drop,
            name,
            cache: None,
            error: None,
            placement: None,
            #[cfg(test)]
            builds: 0,
        })
    }

    /// Kitty, iTerm2 and Sixel renderers with 10 by 20 pixel cells that never touch stdout.
    #[cfg(any(test, feature = "test-util"))]
    pub fn fakes() -> [Graphics; 3] {
        [
            ProtocolType::Kitty,
            ProtocolType::Iterm2,
            ProtocolType::Sixel,
        ]
        .map(Self::fake)
    }

    #[cfg(any(test, feature = "test-util"))]
    fn fake(protocol: ProtocolType) -> Self {
        let mut picker = Picker::halfblocks();
        picker.set_protocol_type(protocol);
        Self::new(picker, false).expect("test renderers select an image protocol")
    }

    /// Protocol label: `kitty`, `iTerm2` or `sixel`.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Cell height divided by width when the measured ratio is positive and finite.
    pub fn cell_aspect(&self) -> Option<f64> {
        let font = self.picker.font_size();
        aspect(font.width, font.height)
    }

    /// Why the last [`Self::show`] failed to encode the current image, if it did.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    // Cell diffing cannot see iTerm2 or Sixel pixels, so a moved or hidden image needs its old
    // cells redrawn. Kitty placeholder cells are already diffed normally.
    fn repaint_previous(&mut self, placement: Option<Rect>, buffer: &mut Buffer) {
        if !self.kitty()
            && self.placement != placement
            && let Some(rect) = self.placement
        {
            for pos in rect.intersection(buffer.area).positions() {
                buffer[pos].set_diff_option(CellDiffOption::AlwaysUpdate);
            }
        }
        self.placement = placement;
    }

    fn kitty(&self) -> bool {
        self.picker.protocol_type() == ProtocolType::Kitty
    }

    fn encode(
        &self,
        image: RgbaImage,
        size: Size,
        previous: Option<sixel::Bands>,
    ) -> Result<EncodedImage, Errors> {
        // Small images cost less to encode whole than to split among several encoders.
        if self.picker.protocol_type() == ProtocolType::Sixel
            && size.height > sixel::BAND_ROWS
            && image.len() >= 256 * 1024
        {
            return sixel::Bands::encode(image, size, &self.picker, previous)
                .map(EncodedImage::Sixel);
        }
        let protocol = if self.kitty() {
            Kitty::new(
                image.into(),
                size,
                KITTY_IMAGE_ID,
                self.picker.tmux_detected(),
                self.picker
                    .capabilities()
                    .contains(&Capability::KittyCompression),
            )
            .map(Protocol::Kitty)
        } else {
            self.picker
                .new_protocol(image.into(), size, Resize::Fit(None))
        }?;
        Ok(EncodedImage::Single(protocol))
    }

    /// Draws `image` centered and fitted in `target`, ignoring source alpha. Returns false when
    /// nothing was placed or encoding failed (see [`Self::error`]). `key` must change whenever
    /// the pixels change.
    pub fn show(&mut self, buf: &mut Buffer, key: u64, target: Rect, image: &RgbaImage) -> bool {
        if target.intersection(buf.area).is_empty() {
            self.hide(buf);
            return false;
        }
        // A move changes only placement. Including x or y here would re-encode the same pixels.
        if !self
            .cache
            .as_ref()
            .is_some_and(|c| c.key == key && c.size == target.as_size())
        {
            let size = target.as_size();
            let previous = self.cache.take().and_then(|cache| match cache.image {
                EncodedImage::Sixel(bands) if cache.size == size => Some(bands),
                _ => None,
            });
            self.error = None;
            let font = self.picker.font_size();
            let fitted = fit::fit_opaque(image, target, (font.width, font.height));
            if fitted.is_empty() {
                self.hide(buf);
                return false;
            }
            let image = match self.encode(fitted, size, previous) {
                Ok(image) => image,
                Err(error) => {
                    self.hide(buf);
                    self.error = Some(error.to_string());
                    return false;
                }
            };
            self.cache = Some(Encoded { key, size, image });
            #[cfg(test)]
            {
                self.builds += 1;
            }
        }
        self.repaint_previous(Some(target), buf);
        let cached = self.cache.as_ref().expect("nonempty image has a protocol");
        match &cached.image {
            EncodedImage::Single(protocol) => Image::new(protocol).render(target, buf),
            EncodedImage::Sixel(bands) => bands.render(target, buf),
        }
        true
    }

    /// Call on every frame without [`Self::show`] so a previous iTerm2 or Sixel image is erased.
    pub fn hide(&mut self, buf: &mut Buffer) {
        self.error = None;
        self.repaint_previous(None, buf);
    }
}

fn aspect(width: u16, height: u16) -> Option<f64> {
    let ratio = f64::from(height) / f64::from(width);
    (ratio.is_finite() && ratio > 0.0).then_some(ratio)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_from_env_respects_tmux() {
        for (program, lc, terminal) in [
            (Some("Apple_Terminal"), Some("iTerm2"), Terminal::Apple),
            (Some("iTerm.app"), None, Terminal::Iterm2),
            (Some("tmux"), Some("iTerm2"), Terminal::Iterm2),
            (Some("other"), None, Terminal::Other),
            (None, None, Terminal::Other),
        ] {
            assert_eq!(Terminal::from_env(program, lc), terminal);
        }
    }

    #[test]
    fn excluded_protocols_skip_apple_terminal_and_force_iterm2() {
        assert_eq!(excluded_protocols(Terminal::Apple), None);
        assert_eq!(
            excluded_protocols(Terminal::Iterm2),
            Some(vec![ProtocolType::Kitty, ProtocolType::Sixel])
        );
        assert_eq!(excluded_protocols(Terminal::Other), Some(vec![]));
    }

    #[test]
    fn cell_aspect_is_height_over_width() {
        let graphics = Graphics::fake(ProtocolType::Iterm2);
        assert_eq!(graphics.cell_aspect(), Some(2.0));
        assert_eq!(aspect(0, 20), None);
        assert_eq!(aspect(10, 0), None);
    }

    #[test]
    fn cache_tracks_key_and_size() {
        let mut graphics = Graphics::fake(ProtocolType::Iterm2);
        let mut buf = Buffer::empty(Rect::new(0, 0, 100, 40));
        let image = RgbaImage::new(120, 120);
        let a = Rect::new(1, 4, 69, 30);
        let b = Rect::new(1, 4, 59, 26);
        let moved = Rect::new(2, 3, a.width, a.height);
        for (key, target, builds) in [(1, a, 1), (1, moved, 1), (2, a, 2), (2, b, 3), (2, b, 3)] {
            assert!(graphics.show(&mut buf, key, target, &image));
            assert_eq!(graphics.builds, builds);
        }
        let mut buf = Buffer::empty(buf.area);
        assert!(!graphics.show(&mut buf, 3, b, &RgbaImage::new(0, 1)));
        assert!(
            b.positions()
                .all(|p| buf[p].diff_option == CellDiffOption::AlwaysUpdate)
        );
        assert_eq!(graphics.builds, 3);
    }

    #[test]
    fn sixel_edit_updates_one_band_and_preserves_padding_and_the_last_row() {
        let mut graphics = Graphics::fake(ProtocolType::Sixel);
        let target = Rect::new(2, 1, 30, 13);
        let mut before = Buffer::empty(Rect::new(0, 0, 33, 15));
        let mut image = RgbaImage::from_pixel(26, 26, image::Rgba([255; 4]));
        assert!(graphics.show(&mut before, 1, target, &image));
        image.put_pixel(0, 12, image::Rgba([0, 0, 0, 255]));
        let mut after = Buffer::empty(before.area);
        assert!(graphics.show(&mut after, 2, target, &image));
        let updates = before.diff(&after);
        assert_eq!(updates.len(), 1);
        assert_eq!((updates[0].0, updates[0].1), (2, 7));
        for (y, height) in [(1, 120_usize), (7, 120), (13, 20)] {
            let symbol = after[(2, y)].symbol();
            let start = symbol.find("\x1bP").unwrap();
            let band = icy_sixel::SixelImage::decode(&symbol.as_bytes()[start..]).unwrap();
            assert!(symbol[start..].contains(&format!("\"1;1;300;{height}#")));
            assert_eq!((band.width, band.height), (300, height.next_multiple_of(6)));
            for (i, &rgba) in band.pixels.as_chunks::<4>().0.iter().enumerate() {
                let (x, row) = (i % band.width, i / band.width);
                if row >= height || !(20..280).contains(&x) {
                    assert_eq!(rgba[3], 0);
                } else if y == 7 && x < 30 && row < 10 {
                    assert_eq!(rgba, [0, 0, 0, 255]);
                } else {
                    assert_eq!(rgba, [255; 4]);
                }
            }
        }
    }

    #[test]
    fn kitty_uploads_on_first_visible_placement_and_reuses_it_after_a_move() {
        let mut graphics = Graphics::fake(ProtocolType::Kitty);
        let area = Rect::new(0, 0, 5, 1);
        let image = RgbaImage::new(3, 2);
        let mut buf = Buffer::empty(area);
        assert!(!graphics.show(&mut buf, 1, Rect::new(5, 0, 2, 1), &image));
        for (x, uploads) in [(0, true), (1, false)] {
            let mut buf = Buffer::empty(area);
            assert!(graphics.show(&mut buf, 1, Rect::new(x, 0, 2, 1), &image));
            let symbol = buf[(x, 0)].symbol();
            assert_eq!(symbol.contains("\x1b_G"), uploads);
            assert!(symbol.contains('\u{10eeee}'));
        }
    }

    #[test]
    fn repaint_only_previous_placement_for_iterm2_and_sixel() {
        let area = Rect::new(0, 0, 10, 8);
        let old = Rect::new(2, 1, 6, 3);
        let image = RgbaImage::new(6, 6);
        for protocol in [
            ProtocolType::Kitty,
            ProtocolType::Iterm2,
            ProtocolType::Sixel,
        ] {
            let mut graphics = Graphics::fake(protocol);
            for target in [
                Some(Rect::new(0, 6, 2, 1)),
                Some(Rect::new(3, 1, old.width, old.height)),
                Some(old),
                None,
                Some(Rect::default()),
            ] {
                assert!(graphics.show(&mut Buffer::empty(area), 1, old, &image));
                let placement = target.filter(|rect| !rect.is_empty());
                for first in [true, false] {
                    let mut buf = Buffer::empty(area);
                    if let Some(rect) = target {
                        assert_eq!(
                            graphics.show(&mut buf, 1, rect, &image),
                            placement.is_some()
                        );
                    } else {
                        graphics.hide(&mut buf);
                    }
                    assert_eq!(graphics.placement, placement);
                    for pos in area.positions() {
                        assert_eq!(
                            buf[pos].diff_option == CellDiffOption::AlwaysUpdate,
                            first
                                && protocol != ProtocolType::Kitty
                                && placement != Some(old)
                                && old.contains(pos)
                                && !placement.is_some_and(|r| r.contains(pos))
                        );
                    }
                }
            }
        }
    }
}
