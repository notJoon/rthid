#![doc = include_str!("../README.md")]

mod fit;
mod iterm2;
mod kitty;
mod protocol;
mod sixel;

use std::{
    fmt,
    io::{self, Write},
};

use image::RgbaImage;
use ratatui::{
    buffer::{Buffer, CellDiffOption},
    layout::{Rect, Size},
};
use rthid_term::{
    escape::Passthrough,
    probe::{CellSize, TerminalEnv, TerminalProfile},
};

use crate::protocol::{EncodeError, EncodedFrame, PlacementMode, ProtocolKind, SurfaceSpec};

/// Image renderer for one detected protocol. Keep one per process, since all instances share
/// a pinned Kitty image id, and drop it before leaving the alternate screen.
pub struct Graphics {
    kind: ProtocolKind,
    cell: CellSize,
    passthrough: Passthrough,
    // Only a detected Kitty renderer deletes its image on drop.
    delete_on_drop: bool,
    cache: Option<CachedFrame>,
    error: Option<String>,
    placement: Option<Rect>,
    #[cfg(test)]
    builds: u32,
}

struct CachedFrame {
    key: u64,
    size: Size,
    frame: EncodedFrame,
}

/// Picks an image protocol for the current terminal, or `None` when none is usable. Call in raw
/// mode before the first frame. It blocks up to 200 ms writing queries to stdout and enables
/// `allow-passthrough` for the pane inside tmux.
#[must_use]
pub fn detect() -> Option<Graphics> {
    let env = TerminalEnv::from_env();
    let options = ProtocolKind::probe_options(env.kind())?;
    let profile = env.probe(options);
    Graphics::from_profile(&profile)
}

impl fmt::Debug for Graphics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Graphics")
            .field("protocol", &self.kind.name())
            .field("cell", &self.cell)
            .field("passthrough", &self.passthrough)
            .field("placement", &self.placement)
            .field("cached", &self.cache.is_some())
            .field("error", &self.error.as_deref())
            .finish()
    }
}

/// Deletes the pinned Kitty image so it does not linger after exit.
impl Drop for Graphics {
    fn drop(&mut self) {
        if !self.delete_on_drop {
            return;
        }
        let seq = kitty::delete_sequence(self.passthrough, kitty::IMAGE_ID);
        let mut stdout = io::stdout().lock();
        let _ = stdout
            .write_all(seq.as_bytes())
            .and_then(|()| stdout.flush());
    }
}

impl Graphics {
    fn new(
        kind: ProtocolKind,
        cell: CellSize,
        passthrough: Passthrough,
        delete_on_drop: bool,
    ) -> Self {
        Self {
            kind,
            cell,
            passthrough,
            delete_on_drop,
            cache: None,
            error: None,
            placement: None,
            #[cfg(test)]
            builds: 0,
        }
    }

    /// Builds a renderer from a [`TerminalProfile`] produced by [`rthid_term::probe`], or returns
    /// `None` when the profile has no cell size or no supported protocol.
    ///
    /// Use this escape hatch when you already probed the terminal with custom
    /// [`rthid_term::probe::ProbeOptions`] or want to construct a synthetic profile in tests.
    /// The returned instance follows the same lifecycle rules as [`detect`], including deleting
    /// the pinned Kitty image on drop.
    #[must_use]
    pub fn from_profile(profile: &TerminalProfile) -> Option<Self> {
        let kind = ProtocolKind::select(profile)?;
        let cell = profile.cell_size?;
        Some(Self::new(
            kind,
            cell,
            profile.env.passthrough(),
            kind.cleanup_on_drop(),
        ))
    }

    /// Kitty, iTerm2 and Sixel renderers with 10 by 20 pixel cells that never touch stdout.
    #[cfg(any(test, feature = "test-util"))]
    #[must_use]
    pub fn fakes() -> [Graphics; 3] {
        [
            ProtocolKind::Kitty,
            ProtocolKind::Iterm2,
            ProtocolKind::Sixel,
        ]
        .map(Self::fake)
    }

    #[cfg(any(test, feature = "test-util"))]
    fn fake(kind: ProtocolKind) -> Self {
        let cell = CellSize::new(10, 20).expect("non-zero fake cell size");
        Self::new(kind, cell, Passthrough::Direct, false)
    }

    /// Protocol label: `kitty`, `iTerm2` or `sixel`.
    #[must_use]
    pub fn name(&self) -> &'static str {
        self.kind.name()
    }

    /// Cell height divided by width (always `Some` with a positive, finite ratio).
    #[must_use]
    pub fn cell_aspect(&self) -> Option<f64> {
        Some(self.cell.aspect())
    }

    /// Why the last [`Self::show`] failed to encode the current image, if it did.
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    // Cell diffing cannot see DirectOverlay (iTerm2/Sixel) pixels, so a moved or hidden image
    // needs its old cells redrawn. PlaceholderCells (Kitty) are already diffed normally.
    fn repaint_previous(&mut self, placement: Option<Rect>, buffer: &mut Buffer) {
        if self.kind.placement_mode() == PlacementMode::DirectOverlay
            && self.placement != placement
            && let Some(rect) = self.placement
        {
            for pos in rect.intersection(buffer.area).positions() {
                buffer[pos].set_diff_option(CellDiffOption::AlwaysUpdate);
            }
        }
        self.placement = placement;
    }

    fn encode_if_needed(
        &mut self,
        key: u64,
        target: Rect,
        image: &RgbaImage,
    ) -> Result<bool, EncodeError> {
        let size = target.as_size();
        // A move changes only placement. Including x or y here would re-encode the same pixels.
        if self
            .cache
            .as_ref()
            .is_some_and(|c| c.key == key && c.size == size)
        {
            return Ok(true);
        }
        let previous = self
            .cache
            .take()
            .filter(|cache| cache.size == size)
            .and_then(|cache| cache.frame.into_sixel());
        let fitted = fit::fit_opaque(image, target, self.cell);
        if fitted.is_empty() {
            return Ok(false);
        }
        let spec = SurfaceSpec {
            size,
            cell: self.cell,
            passthrough: self.passthrough,
        };
        let frame = EncodedFrame::encode(self.kind, fitted, spec, previous)?;
        self.cache = Some(CachedFrame { key, size, frame });
        #[cfg(test)]
        {
            self.builds += 1;
        }
        Ok(true)
    }

    /// Draws `image` centered and fitted in `target`, ignoring source alpha. Returns false when
    /// nothing was placed or encoding failed (see [`Self::error`]). `key` must change whenever
    /// the pixels change.
    pub fn show(&mut self, buf: &mut Buffer, key: u64, target: Rect, image: &RgbaImage) -> bool {
        if target.intersection(buf.area).is_empty() {
            self.hide(buf);
            return false;
        }
        match self.encode_if_needed(key, target, image) {
            Ok(true) => {
                self.error = None;
                self.repaint_previous(Some(target), buf);
                if let Some(cached) = self.cache.as_mut() {
                    cached.frame.render(target, buf);
                }
                true
            }
            Ok(false) => {
                self.hide(buf);
                false
            }
            Err(error) => {
                self.hide(buf);
                self.error = Some(error.to_string());
                false
            }
        }
    }

    /// Call on every frame without [`Self::show`] so a previous iTerm2 or Sixel image is erased.
    pub fn hide(&mut self, buf: &mut Buffer) {
        self.error = None;
        self.repaint_previous(None, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_profile_and_debug_expose_protocol_and_tmux_framing() {
        use rthid_term::probe::{TerminalEnv, TerminalEnvVars};

        let env = TerminalEnv::from_vars(
            TerminalEnvVars::default()
                .term_program("tmux")
                .lc_terminal("iTerm2")
                .tmux("/tmp/tmux/default,1,0"),
        );
        let missing_cell = TerminalProfile::new(env);
        assert!(Graphics::from_profile(&missing_cell).is_none());

        let profile = missing_cell.with_cell_size(CellSize::new(9, 18).unwrap());
        let mut graphics = Graphics::from_profile(&profile).expect("iTerm2 in tmux");
        assert_eq!(graphics.name(), "iTerm2");
        assert_eq!(graphics.cell_aspect(), Some(2.0));
        let debug = format!("{graphics:?}");
        assert!(debug.contains("iTerm2") && debug.contains("Tmux"));

        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 10));
        let image = RgbaImage::new(20, 20);
        assert!(graphics.show(&mut buf, 1, Rect::new(0, 0, 10, 5), &image));
        assert!(buf[(0, 0)].symbol().starts_with("\x1bPtmux;"));
    }

    #[test]
    fn cell_aspect_is_height_over_width() {
        let graphics = Graphics::fake(ProtocolKind::Iterm2);
        assert_eq!(graphics.cell_aspect(), Some(2.0));
    }

    #[test]
    fn cache_tracks_key_and_size_across_all_protocols() {
        let image = RgbaImage::new(120, 120);
        let a = Rect::new(1, 4, 69, 30);
        let b = Rect::new(1, 4, 59, 26);
        let moved = Rect::new(2, 3, a.width, a.height);
        for mut graphics in Graphics::fakes() {
            let mut buf = Buffer::empty(Rect::new(0, 0, 100, 40));
            for (key, target, builds) in [(1, a, 1), (1, moved, 1), (2, a, 2), (2, b, 3), (2, b, 3)]
            {
                assert!(graphics.show(&mut buf, key, target, &image));
                assert_eq!(graphics.builds, builds, "{}", graphics.name());
            }
            let mut buf = Buffer::empty(buf.area);
            assert!(!graphics.show(&mut buf, 3, b, &RgbaImage::new(0, 1)));
            assert_eq!(
                b.positions()
                    .all(|p| buf[p].diff_option == CellDiffOption::AlwaysUpdate),
                graphics.kind.placement_mode() == PlacementMode::DirectOverlay
            );
            assert_eq!(graphics.builds, 3);
        }
    }

    #[test]
    fn sixel_edit_updates_one_band_and_preserves_padding_and_the_last_row() {
        let mut graphics = Graphics::fake(ProtocolKind::Sixel);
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
        let mut graphics = Graphics::fake(ProtocolKind::Kitty);
        let area = Rect::new(0, 0, 5, 1);
        let image = RgbaImage::new(3, 2);
        let mut buf = Buffer::empty(area);
        assert!(!graphics.show(&mut buf, 1, Rect::new(5, 0, 2, 1), &image));
        for (x, uploads) in [(0, true), (1, false)] {
            let mut buf = Buffer::empty(area);
            assert!(graphics.show(&mut buf, 1, Rect::new(x, 0, 2, 1), &image));
            let symbol = buf[(x, 0)].symbol();
            assert_eq!(symbol.contains("\x1b_G"), uploads);
            if uploads {
                assert!(symbol.contains(",c=2,r=1,"));
            }
            assert!(symbol.contains('\u{10eeee}'));
        }
    }

    #[test]
    fn iterm2_uses_cell_dimensions_instead_of_px() {
        let mut graphics = Graphics::fake(ProtocolKind::Iterm2);
        let mut buf = Buffer::empty(Rect::new(0, 0, 40, 20));
        let target = Rect::new(2, 3, 24, 12);
        let image = RgbaImage::new(120, 80);
        assert!(graphics.show(&mut buf, 1, target, &image));
        let symbol = buf[(target.x, target.y)].symbol();
        let header = symbol.split_once(':').expect("OSC 1337 header").0;
        assert!(
            header.contains(";width=24;height=12;preserveAspectRatio=0;doNotMoveCursor=1"),
            "unexpected iTerm2 header: {header}"
        );
        assert!(!header.contains("px;"), "unexpected px units: {header}");
    }

    #[test]
    fn repaint_only_previous_placement_for_overlay_protocols() {
        let area = Rect::new(0, 0, 10, 8);
        let old = Rect::new(2, 1, 6, 3);
        let image = RgbaImage::new(6, 6);
        for kind in [
            ProtocolKind::Kitty,
            ProtocolKind::Iterm2,
            ProtocolKind::Sixel,
        ] {
            let mut graphics = Graphics::fake(kind);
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
                                && kind.placement_mode() == PlacementMode::DirectOverlay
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
