//! Easter egg: G animates the dithered preview as a cellular automaton.
//!
//! The board is sampled from what the preview shows, one cell per display sample, or
//! per dot at In(k), and runs Day & Night (B3678/S34678) rather than Conway's
//! B3/S23. Conway decays any dense seed to about 3% live cells, so a dither
//! loses most of its dots within a few generations. Day & Night treats ink and
//! paper symmetrically, keeping solid regions while their edges move.
//!
//! App owns one [`Life`](crate::life::Life), toggles it, feeds it a [`Preview`](crate::life::Preview) after each sync, and
//! the event loop ticks it. Everything else about the animation stays here.

use std::time::{Duration, Instant};

use crate::{
    memo::Memo,
    viewport::{PreviewGeometry, Zoom, overview_dot},
};

const LIFE_INTERVAL: Duration = Duration::from_millis(250);

/// Preview state the animation follows, gathered once per App sync.
#[derive(Clone, Copy)]
pub(crate) struct Preview<'a> {
    /// Leaving the Dithered view turns the animation off.
    pub dithered: bool,
    /// Painting drops the board. It reseeds once painting stops.
    pub painting: bool,
    /// A dialog or key overlay pauses and hides the board without dropping it,
    /// since some dialogs preview edits live.
    pub covered: bool,
    /// Dither indices and their version, when built.
    pub dither: Option<(&'a [u8], u64)>,
    /// Palette index for an empty board site.
    pub paper: u8,
    /// Board samples per display unit.
    pub samples: (u32, u32),
    /// Visible portion of the dither used to seed the board.
    pub geometry: PreviewGeometry,
}

/// Whether the animation is on, and its board while it can run.
#[derive(Default)]
pub(crate) struct Life {
    on: bool,
    covered: bool,
    /// Keyed by the dither version and preview geometry it was sampled from.
    /// Empty when nothing is visible.
    board: Memo<(u64, PreviewGeometry, (u32, u32)), Option<Board>>,
}

impl Life {
    /// Switches the animation on or off.
    pub(crate) fn toggle(&mut self) {
        self.on = !self.on;
    }

    /// Follows the preview: turns off outside Dithered, drops the board while
    /// painting, and reseeds when the dither, zoom, pan or size changes.
    pub(crate) fn sync(&mut self, preview: Preview<'_>) {
        self.on &= preview.dithered;
        self.covered = preview.covered;
        match preview.dither {
            Some((dither, version)) if self.on && !preview.painting => {
                let key = (version, preview.geometry, preview.samples);
                self.board.update(key, || Board::new(dither, &preview));
            }
            _ => self.board.clear(),
        }
    }

    /// When the next generation is due, or None while stopped or covered.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.visible().and_then(|board| board.next_at)
    }

    /// Advances one generation when due and reports whether it did.
    pub(crate) fn tick(&mut self, now: Instant) -> bool {
        let board = self.board.get_mut().and_then(Option::as_mut);
        !self.covered && board.is_some_and(|board| board.tick(now))
    }

    /// Board indices and the geometry that draws them, None while covered.
    pub(crate) fn board(&self) -> Option<(&[u8], &PreviewGeometry)> {
        self.visible()
            .map(|board| (board.indices.as_slice(), &board.geometry))
    }

    fn visible(&self) -> Option<&Board> {
        self.board.get()?.as_ref().filter(|_| !self.covered)
    }
}

/// Samples the visible region of an indexed grid at the resolution the preview
/// draws. Each display sample at Fit and Out(n), or dot at In(k), becomes one board cell.
/// The board uses that same projection without a minimap.
fn sample_board(
    indices: &[u8],
    samples: (u32, u32),
    geometry: &PreviewGeometry,
) -> (Vec<u8>, PreviewGeometry) {
    let (board, (w, h), zoom) = if let Zoom::In(_) = geometry.zoom {
        let (w, h) = geometry.drawn;
        let (ox, oy) = geometry.origin;
        let board = (oy..oy + h)
            .flat_map(|y| {
                let start = (y * geometry.grid.0 + ox) as usize;
                indices[start..start + w as usize].iter().copied()
            })
            .collect();
        (board, (w, h), geometry.zoom)
    } else {
        let (cols, rows) = samples;
        let w = u32::from(geometry.target.width) * cols;
        let h = u32::from(geometry.target.height) * rows;
        let board = (0..h)
            .flat_map(|sy| {
                (0..w).map(move |sx| indices[overview_dot(geometry, (cols, rows), sx, sy)])
            })
            .collect();
        // Fit maps display sample n to board dot n.
        (board, (w, h), Zoom::Fit)
    };
    let board_geometry = PreviewGeometry {
        grid: (w, h),
        zoom,
        visible: (w, h),
        drawn: (w, h),
        origin: (0, 0),
        minimap: None,
        ..*geometry
    };
    (board, board_geometry)
}

struct Board {
    /// Draws the board one cell per display sample, or per dot at In(k).
    geometry: PreviewGeometry,
    paper: u8,
    next_at: Option<Instant>,
    indices: Vec<u8>,
    scratch: Vec<u8>,
}

impl Board {
    /// Samples the visible dither at screen resolution, or None when nothing is visible.
    fn new(dither: &[u8], preview: &Preview<'_>) -> Option<Self> {
        if preview.geometry.target.is_empty() {
            return None;
        }
        let (indices, geometry) = sample_board(dither, preview.samples, &preview.geometry);
        if indices.is_empty() {
            return None;
        }
        Some(Self {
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
            for (x, output) in row.iter_mut().enumerate() {
                let mut neighbors = [0; 8];
                let mut len = 0;
                for ny in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                    for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                        let index = self.indices[ny * width + nx];
                        if (nx, ny) != (x, y) && index != paper {
                            neighbors[len] = index;
                            len += 1;
                        }
                    }
                }
                let current = self.indices[y * width + x];
                *output = match (current != paper, len) {
                    (true, 3 | 4 | 6 | 7 | 8) => current,
                    // A birth takes the median color of its live neighbors.
                    (false, 3 | 6 | 7 | 8) => {
                        neighbors[..len].sort_unstable();
                        neighbors[len / 2]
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
    use crate::viewport::Area as Rect;
    use crate::viewport::{Viewport, Zoom, geometry};

    // In(1) maps one dot to one board cell.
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
            samples: (2, 3),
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
        // Center has three live neighbors. The top middle has two and dies.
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
    fn pauses_when_covered_drops_while_painting_and_reseeds_on_a_new_dither() {
        let dither = [1, 0, 1, 1, 0, 1, 1, 0, 1];
        let base = preview(&dither, 3, 1);
        let mut life = running(&dither, 3, 1);
        assert_eq!(cells(&life), dither);
        assert!(step(&mut life));
        let advanced = cells(&life);

        life.sync(Preview {
            covered: true,
            ..base
        });
        assert!(life.board().is_none() && life.deadline().is_none());
        assert!(!life.tick(Instant::now() + LIFE_INTERVAL * 4));
        life.sync(base);
        assert_eq!(cells(&life), advanced);

        life.sync(Preview {
            painting: true,
            ..base
        });
        assert!(life.board().is_none());
        life.sync(base);
        assert_eq!(cells(&life), dither);

        assert!(step(&mut life));
        life.sync(Preview {
            dither: Some((&dither, 1)),
            ..base
        });
        assert_eq!(cells(&life), dither);
    }
}
