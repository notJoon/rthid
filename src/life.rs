//! Easter egg: G animates the dithered preview as a life-like automaton.
//!
//! The board is sampled from what the preview shows, one cell per subcell, or
//! per dot at In(k), and runs Day & Night (B3678/S34678) rather than Conway's
//! B3/S23. Conway decays any dense seed to about 3% live cells, so a dither
//! loses most of its dots within a few generations. Day & Night treats ink and
//! paper symmetrically, keeping solid regions while their edges move.
//!
//! App owns one [`Life`], toggles it, feeds it a [`Preview`] after each sync, and
//! the event loop ticks it. Everything else about the animation stays here.

use std::time::{Duration, Instant};

use crate::{
    cells::{self, Glyphs},
    viewport::PreviewGeometry,
};

const LIFE_INTERVAL: Duration = Duration::from_millis(250);

/// Preview state the animation follows, gathered once per App sync.
pub(crate) struct Preview<'a> {
    /// Leaving the Dithered view turns the animation off.
    pub dithered: bool,
    /// Painting drops the board; it reseeds once painting stops.
    pub painting: bool,
    /// A dialog or key overlay pauses and hides the board without dropping it,
    /// since some dialogs preview edits live.
    pub covered: bool,
    /// Dither indices and their version, when built.
    pub dither: Option<(&'a [u8], u64)>,
    pub paper: u8,
    pub glyphs: Glyphs,
    pub geometry: PreviewGeometry,
}

/// Whether the animation is on, and its board while it can run.
#[derive(Default)]
pub(crate) struct Life {
    on: bool,
    covered: bool,
    board: Option<Board>,
}

impl Life {
    pub(crate) fn toggle(&mut self) {
        self.on = !self.on;
    }

    #[cfg(test)]
    pub(crate) fn is_on(&self) -> bool {
        self.on
    }

    /// Follows the preview: turns off outside Dithered, drops the board while
    /// painting, and reseeds when the dither, zoom, pan or size changes.
    pub(crate) fn sync(&mut self, preview: Preview<'_>) {
        self.on &= preview.dithered;
        self.covered = preview.covered;
        let run = self.on && !preview.painting;
        let version = preview.dither.map(|(_, version)| version);
        self.board
            .take_if(|board| !run || version.is_none_or(|v| board.source != (v, preview.geometry)));
        if run
            && self.board.is_none()
            && let Some((dither, version)) = preview.dither
        {
            self.board = Board::new(dither, version, &preview);
        }
    }

    /// When the next generation is due, or None while stopped or covered.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.visible().and_then(|board| board.next_at)
    }

    /// Advances one generation when due and reports whether it did.
    pub(crate) fn tick(&mut self, now: Instant) -> bool {
        !self.covered && self.board.as_mut().is_some_and(|board| board.tick(now))
    }

    /// Board indices and the geometry that draws them, None while covered.
    pub(crate) fn board(&self) -> Option<(&[u8], &PreviewGeometry)> {
        self.visible()
            .map(|board| (board.indices.as_slice(), &board.geometry))
    }

    fn visible(&self) -> Option<&Board> {
        self.board.as_ref().filter(|_| !self.covered)
    }
}

struct Board {
    /// Dither version and preview geometry the board was sampled from.
    source: (u64, PreviewGeometry),
    /// Draws the board one cell per subcell, or per dot at In(k).
    geometry: PreviewGeometry,
    paper: u8,
    next_at: Option<Instant>,
    indices: Vec<u8>,
    scratch: Vec<u8>,
}

impl Board {
    /// Samples the visible dither at screen resolution, or None when nothing is visible.
    fn new(dither: &[u8], version: u64, preview: &Preview<'_>) -> Option<Self> {
        if preview.geometry.target.is_empty() {
            return None;
        }
        let (indices, geometry) = cells::screen_board(dither, preview.glyphs, &preview.geometry);
        Some(Self {
            source: (version, preview.geometry),
            geometry,
            paper: preview.paper,
            next_at: Some(Instant::now() + LIFE_INTERVAL),
            scratch: vec![0; indices.len()],
            indices,
        })
    }

    /// Advances one generation when due. A board that stops changing stays
    /// put until reseeded.
    fn tick(&mut self, now: Instant) -> bool {
        if !self.next_at.is_some_and(|at| now >= at) {
            return false;
        }
        self.next_at = self.advance().then(|| now + LIFE_INTERVAL);
        true
    }

    fn advance(&mut self) -> bool {
        let (width, height) = (self.geometry.grid.0 as usize, self.geometry.grid.1 as usize);
        let paper = self.paper;
        let mut changed = false;
        for (y, row) in self.scratch.chunks_exact_mut(width).enumerate() {
            let rows = y.saturating_sub(1)..=(y + 1).min(height - 1);
            for (x, output) in row.iter_mut().enumerate() {
                let (left, right) = (x.saturating_sub(1), (x + 1).min(width - 1));
                let window = |ny: usize| &self.indices[ny * width + left..=ny * width + right];
                let live = rows
                    .clone()
                    .flat_map(window)
                    .copied()
                    .filter(|&i| i != paper);
                let current = self.indices[y * width + x];
                let alive = current != paper;
                *output = match (alive, live.clone().count() - usize::from(alive)) {
                    (true, 3 | 4 | 6 | 7 | 8) => current,
                    // A birth takes the median color of its live neighbors.
                    (false, 3 | 6 | 7 | 8) => {
                        let mut parents = [0; 8];
                        let mut len = 0;
                        for index in live {
                            parents[len] = index;
                            len += 1;
                        }
                        parents[..len].sort_unstable();
                        parents[len / 2]
                    }
                    _ => paper,
                };
                changed |= *output != current;
            }
        }
        std::mem::swap(&mut self.indices, &mut self.scratch);
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewport::{Viewport, Zoom, geometry};
    use ratatui::layout::Rect;

    // A 3-row board at In(1) maps one dot to one cell; `pan` moves the origin.
    fn preview(dither: &[u8], width: u32, paper: u8) -> Preview<'_> {
        let height = dither.len() as u32 / width;
        let viewport = Viewport {
            zoom: Zoom::In(1),
            ..Viewport::default()
        };
        let area = Rect::new(0, 0, width as u16, height.div_ceil(2) as u16);
        Preview {
            dithered: true,
            painting: false,
            covered: false,
            dither: Some((dither, 0)),
            paper,
            glyphs: Glyphs::Sextant,
            geometry: geometry(&viewport, (width, height), area, 2.0),
        }
    }

    fn running(dither: &[u8], width: u32, paper: u8) -> Life {
        let mut life = Life::default();
        life.toggle();
        life.sync(preview(dither, width, paper));
        life
    }

    fn step(life: &mut Life) -> bool {
        life.tick(life.deadline().expect("running board"))
    }

    fn cells(life: &Life) -> Vec<u8> {
        life.board().expect("visible board").0.to_vec()
    }

    #[test]
    fn births_take_the_median_neighbor_color_and_crowds_survive() {
        let mut life = running(&[0, 2, 1, 3, 3, 3, 3, 3, 3], 3, 3);
        assert!(step(&mut life));
        // Center has three live neighbors; the top middle has two and dies.
        assert_eq!(cells(&life), [3, 3, 3, 3, 1, 3, 3, 3, 3]);

        // A cell with eight live neighbors survives, unlike Conway.
        let mut life = running(&[0; 9], 3, 1);
        assert!(step(&mut life));
        assert_eq!(cells(&life)[4], 0);
    }

    #[test]
    fn stable_board_stops_ticking() {
        let mut life = running(&[0, 0, 1, 0, 0, 1, 1, 1, 1], 3, 1);
        assert!(!life.tick(Instant::now()));
        assert!(step(&mut life));
        assert_eq!(life.deadline(), None);
    }

    #[test]
    fn follows_the_preview_overlay_brush_view_and_reseeds_on_change() {
        let dither = [1, 0, 1, 1, 0, 1, 1, 0, 1];
        let mut life = running(&dither, 3, 1);
        assert_eq!(cells(&life), dither);
        assert!(step(&mut life));
        let advanced = cells(&life);

        // Covered: paused and hidden, kept for when the overlay closes.
        life.sync(Preview {
            covered: true,
            ..preview(&dither, 3, 1)
        });
        assert!(life.board().is_none() && life.deadline().is_none());
        assert!(!life.tick(Instant::now() + LIFE_INTERVAL * 4));
        life.sync(preview(&dither, 3, 1));
        assert_eq!(cells(&life), advanced);

        // Painting drops the board and reseeds after.
        life.sync(Preview {
            painting: true,
            ..preview(&dither, 3, 1)
        });
        assert!(life.is_on() && life.board().is_none());
        life.sync(preview(&dither, 3, 1));
        assert_eq!(cells(&life), dither);

        // A new dither version reseeds.
        assert!(step(&mut life));
        life.sync(Preview {
            dither: Some((&dither, 1)),
            ..preview(&dither, 3, 1)
        });
        assert_eq!(cells(&life), dither);

        // Leaving Dithered turns it off for good.
        life.sync(Preview {
            dithered: false,
            ..preview(&dither, 3, 1)
        });
        life.sync(preview(&dither, 3, 1));
        assert!(!life.is_on() && life.board().is_none());
    }
}
