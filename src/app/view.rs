//! Preview cache synchronization, viewport clamping, center remapping, and displayed pixels.

use super::{App, Source};
use crate::{
    cells::Glyphs,
    grid::GridCache,
    life::{Life, Preview},
    print::Placement,
    view::{Pixels, View},
    viewport::{
        CELL_ASPECT, PreviewGeometry, Viewport, Zoom, default_minimap_inner, geometry_with_minimap,
    },
};
use ratatui::layout::{Rect, Size};
use rthid_dither::dither::PaletteColor;

/// Composition placement that the stored viewport coordinates reference, absent without a source.
pub(super) type ViewportBasis = Option<Placement>;

/// Ephemeral terminal and layout runtime state for the preview pane (excluded from sessions).
pub(crate) struct PreviewRuntime {
    /// Glyph set for sampled Dithered cells and the minimap.
    pub(crate) glyphs: Glyphs,
    /// Largest minimap map inside its border, or the area-based default when None.
    pub(crate) minimap_inner: Option<Size>,
    /// Whether the renderer draws Original at Fit with native terminal graphics.
    graphics: bool,
    /// Terminal cell height divided by its width.
    cell_aspect: f64,
    /// Composition placement that the stored viewport coordinates reference.
    basis: ViewportBasis,
    /// Preview area used by settings edits between draws.
    area: Rect,
    /// Whether the last synced preview has a visible minimap.
    minimap_visible: bool,
    /// Easter egg Life animation on the dithered preview.
    pub(crate) life: Life,
}

impl Default for PreviewRuntime {
    fn default() -> Self {
        Self {
            glyphs: Glyphs::default(),
            minimap_inner: None,
            graphics: false,
            cell_aspect: CELL_ASPECT,
            basis: None,
            area: Rect::default(),
            minimap_visible: false,
            life: Life::default(),
        }
    }
}

impl PreviewRuntime {
    pub(super) fn area(&self) -> Rect {
        self.area
    }

    pub(super) fn minimap_visible(&self) -> bool {
        self.minimap_visible
    }

    pub(super) fn set_basis(&mut self, basis: ViewportBasis) {
        self.basis = basis;
    }

    /// Uses the renderer's detected font aspect and native graphics support.
    pub(crate) fn set_terminal(&mut self, cell_aspect: f64, graphics: bool) {
        self.cell_aspect = cell_aspect;
        self.graphics = graphics;
    }

    /// Updates the stored placement basis and remaps every live/snapshot viewport when the
    /// grid dimensions, rotation, or flip changed. Returns whether the basis changed.
    pub(super) fn remap_viewports<'a>(
        &mut self,
        new: ViewportBasis,
        area: Rect,
        source: (u32, u32),
        viewports: impl Iterator<Item = &'a mut Viewport>,
    ) -> bool {
        let old = self.basis;
        self.basis = new;

        // Only grid size, rotation and flip move stored coordinates; composition pan and zoom do not.
        let key = |basis: ViewportBasis| basis.map(|p| ((p.width, p.height), p.rotation, p.flip));
        if key(old) == key(new) {
            return false;
        }

        // An empty grid has no viewport position to carry over.
        if let (Some(old), Some(new)) = (old, new) {
            let aspect = self.cell_aspect;
            for viewport in viewports {
                viewport.resize_grid(
                    (old.width, old.height),
                    (new.width, new.height),
                    area,
                    aspect,
                    |point| remap_center(point, old, new, source),
                );
            }
        }
        true
    }
}

impl App {
    /// Whether the visible minimap uses mass study pixels.
    pub(crate) fn mass_inset_shown(&self, geometry: &PreviewGeometry) -> bool {
        self.view.mass_inset_shown(geometry)
    }

    /// Whether the current view can show a separate mass minimap.
    pub(crate) fn mass_map_available(&self, geometry: &PreviewGeometry) -> bool {
        self.view.mass_map_available(geometry)
    }

    /// Card grid dimensions, known before the next cache refresh.
    pub fn grid_size(&self) -> (u32, u32) {
        self.grid_cache
            .placement(&self.settings)
            .map_or((0, 0), |p| (p.width, p.height))
    }

    /// Rebuilds the grid and requested preview pixels, sends a new dither to the
    /// companion PNG and clamps the viewport to the preview area. Call before each draw.
    /// Returns whether the grid, dither or mass study was rebuilt.
    pub fn sync(&mut self, preview: Rect) -> bool {
        let versions = |cache: &GridCache| {
            (
                cache.grid.version(),
                cache.dithered.version(),
                cache.mass_version(),
                cache.screen.version(),
            )
        };
        let before = versions(&self.grid_cache);
        self.preview.area = preview;
        self.resize_viewports(preview);
        let inset_mass = self.view.mass_minimap && self.geometry(preview).minimap.is_some();
        self.refresh(inset_mass);
        self.clamp_viewport(preview);
        let geometry = self.geometry(preview);
        self.preview.minimap_visible = geometry.minimap.is_some();
        let version = self.grid_cache.dithered.version();
        let dither = self
            .grid_cache
            .dithered()
            .map(|dither| (dither.as_slice(), version));
        let glyphs = self.preview.glyphs;
        let mode = self.view.mode;
        let painting = self.brush.active;
        let covered = self.overlay_open();
        let paper = (self.settings.palette.colors().len() - 1) as u8;
        self.preview.life.sync(Preview {
            dithered: mode == View::Dithered,
            painting,
            covered,
            dither,
            paper,
            glyphs,
            geometry,
        });
        before != versions(&self.grid_cache)
    }

    /// Coordinates shared by preview input and rendering.
    pub fn geometry(&self, area: Rect) -> PreviewGeometry {
        // The terminal image covers the whole preview, so no minimap fits over it.
        let minimap = (!self.image_mode()).then(|| {
            self.preview
                .minimap_inner
                .unwrap_or_else(|| default_minimap_inner(area))
        });
        geometry_with_minimap(
            &self.view.viewport,
            self.grid_size(),
            area,
            self.preview.cell_aspect,
            minimap,
        )
    }

    /// Whether the preview shows Original at Fit as a native terminal image instead of glyphs.
    pub(crate) fn image_mode(&self) -> bool {
        self.preview.graphics
            && !self.overlay_open()
            && !self.brush.active
            && self.view.mode == View::Original
            && self.view.viewport.zoom == Zoom::Fit
    }

    /// Keeps the viewport within the current grid and preview area.
    pub fn clamp_viewport(&mut self, area: Rect) {
        if !self.grid_cache.has_source() {
            return;
        }
        self.preview.area = area;
        let (w, h) = self.grid_size();
        self.resize_viewports(area);
        let aspect = self.preview.cell_aspect;
        // Snapshots share the live clamp so a resize (or a grid-shrinking edit) never dirties.
        for viewport in self.viewports_mut() {
            viewport.clamp(w, h, area, aspect);
        }
    }

    /// Snapshots use live-grid coordinates so reverted edits compare clean. A save job
    /// has already captured its manifest, so disk keeps the integer viewport from save time.
    fn viewports_mut(&mut self) -> impl Iterator<Item = &mut Viewport> {
        std::iter::once(&mut self.view.viewport).chain(self.sessions.viewports_mut())
    }

    pub(super) fn current_viewport_basis(&self) -> ViewportBasis {
        self.grid_cache.placement(&self.settings)
    }

    pub(super) fn resize_viewports(&mut self, area: Rect) {
        let new = self.current_viewport_basis();
        let source = self.source_size();
        let viewports =
            std::iter::once(&mut self.view.viewport).chain(self.sessions.viewports_mut());
        if self.preview.remap_viewports(new, area, source, viewports) {
            self.pointer.clear_preview();
        }
    }

    pub(super) fn mass_colors(&self) -> [PaletteColor; 4] {
        self.view.mass_colors(self.settings.palette.colors())
    }

    /// Refreshes grid/dither/mass caches and queues updated companion exports.
    pub(super) fn refresh(&mut self, inset_mass: bool) {
        let need_dither = self.view.mode == View::Dithered || self.exports.has_png();
        let need_mass = self.view.mode == View::Mass || inset_mass || self.exports.has_mass();
        let tones = need_mass.then(|| self.mass_colors());
        self.grid_cache.refresh(
            &self.document,
            &self.settings,
            need_dither,
            &self.view.mass,
            tones.as_ref(),
        );
        if let Some(paths) = self.exports.select_card(self.settings.card)
            && self.notice.as_ref().is_some_and(
                |notice| matches!(&notice.source, Source::Export(path) if paths.contains(path)),
            )
        {
            self.notice = None;
        }
        let original = self.source.as_ref().and_then(|s| s.original()).cloned();
        self.exports.sync_companion(
            &self.grid_cache,
            &self.document,
            &self.settings,
            original,
            tones,
            &self.view.mass,
            &mut self.outbox,
        );
    }

    /// Selected preview pixels after sync, or None without a source.
    ///
    /// Panics if the selected processed view was never built.
    pub fn displayed(&self) -> Option<Pixels<'_>> {
        let grid = self.grid_cache.grid()?;
        Some(match self.view.mode {
            View::Original => Pixels::Rgb {
                image: grid,
                version: self.grid_cache.grid_version(),
                view: View::Original,
            },
            View::Dithered if let Some(dots) = self.grid_cache.blurred() => Pixels::Blurred {
                dots,
                version: self.grid_cache.screen.version(),
            },
            View::Dithered => Pixels::Indexed {
                indices: self.grid_cache.dithered().expect("dithered grid"),
                palette: self.settings.palette.colors(),
            },
            View::Mass => Pixels::Rgb {
                image: self.grid_cache.mass().expect("mass grid"),
                version: self.grid_cache.mass_version(),
                view: View::Mass,
            },
        })
    }

    /// Minimap pixels after sync, or None without a source.
    pub fn inset(&self) -> Option<Pixels<'_>> {
        if self.view.mass_minimap
            && let Some(image) = self.grid_cache.mass()
        {
            return Some(Pixels::Rgb {
                image,
                version: self.grid_cache.mass_version(),
                view: View::Mass,
            });
        }
        self.displayed()
    }
}

/// Maps a relative grid point to the same source point after a rotation or flip.
fn remap_center(
    point: (f64, f64),
    old: Placement,
    new: Placement,
    source: (u32, u32),
) -> (f64, f64) {
    if old.rotation == new.rotation && old.flip == new.flip {
        return point;
    }
    let dot = (
        point.0 * f64::from(old.width),
        point.1 * f64::from(old.height),
    );
    if new.sw > 0
        && new.sh > 0
        && let Some(source_point) = old.source_point(dot, source)
    {
        let dot = new.dot_point(source_point, source);
        return (dot.0 / f64::from(new.width), dot.1 / f64::from(new.height));
    }
    remap_grid_center(point, old, new)
}

/// Maps uncovered paper by normalized grid coordinates.
fn remap_grid_center(mut point: (f64, f64), old: Placement, new: Placement) -> (f64, f64) {
    if old.flip {
        point.0 = 1.0 - point.0;
    }
    let turns = (360 + new.rotation.degrees() - old.rotation.degrees()) / 90 % 4;
    for _ in 0..turns {
        point = (1.0 - point.1, point.0);
    }
    if new.flip {
        point.0 = 1.0 - point.0;
    }
    point
}
