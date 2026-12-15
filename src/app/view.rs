//! Preview cache synchronization, viewport clamping, center remapping, and displayed pixels.

use super::{App, Source};
use crate::{
    cells::{Pixels, View},
    export,
    grid::GridCache,
    life::Preview,
    print::Placement,
    viewport::{PreviewGeometry, Viewport},
};
use ratatui::layout::Rect;
use rthid_dither::{dither::PaletteColor, mass};

/// Composition placement that the stored viewport coordinates reference, absent without a source.
pub(super) type ViewportBasis = Option<Placement>;

impl App {
    /// Whether the visible minimap uses mass study pixels.
    pub(crate) fn mass_inset_shown(&self, geometry: &PreviewGeometry) -> bool {
        self.mass_minimap && self.mass_map_available(geometry)
    }

    /// Whether the current view can show a separate mass minimap.
    pub(crate) fn mass_map_available(&self, geometry: &PreviewGeometry) -> bool {
        geometry.minimap.is_some() && self.view != View::Mass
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
        self.preview_area = preview;
        self.resize_viewports(preview);
        let inset_mass = self.mass_minimap && self.geometry(preview).minimap.is_some();
        self.refresh(inset_mass);
        self.clamp_viewport(preview);
        let geometry = self.geometry(preview);
        self.minimap_visible = geometry.minimap.is_some();
        let version = self.grid_cache.dithered.version();
        let dither = self
            .grid_cache
            .dithered()
            .map(|dither| (dither.as_slice(), version));
        self.life.sync(Preview {
            dithered: self.view == View::Dithered,
            painting: self.brush_on,
            covered: self.overlay_open(),
            dither,
            paper: (self.settings.palette.colors().len() - 1) as u8,
            glyphs: self.glyphs,
            geometry,
        });
        before != versions(&self.grid_cache)
    }

    /// Coordinates shared by preview input and rendering.
    pub fn geometry(&self, area: Rect) -> PreviewGeometry {
        crate::viewport::geometry(&self.viewport, self.grid_size(), area, self.cell_aspect)
    }

    /// Uses the detected terminal font dimensions for preview geometry.
    pub(crate) fn set_cell_aspect(&mut self, cell_aspect: f64) {
        self.cell_aspect = cell_aspect;
    }

    /// Keeps the viewport within the current grid and preview area.
    pub fn clamp_viewport(&mut self, area: Rect) {
        if !self.grid_cache.has_source() {
            return;
        }
        self.preview_area = area;
        let (w, h) = self.grid_size();
        self.resize_viewports(area);
        let aspect = self.cell_aspect;
        // Snapshots share the live clamp so a resize (or a grid-shrinking edit) never dirties.
        for viewport in self.viewports_mut() {
            viewport.clamp(w, h, area, aspect);
        }
    }

    /// Snapshots use live-grid coordinates so reverted edits compare clean. A save job
    /// has already captured its manifest, so disk keeps the integer viewport from save time.
    fn viewports_mut(&mut self) -> impl Iterator<Item = &mut Viewport> {
        std::iter::once(&mut self.viewport)
            .chain(self.saved.iter_mut().map(|saved| &mut saved.view.viewport))
            .chain(
                self.saving
                    .iter_mut()
                    .map(|save| &mut save.state.view.viewport),
            )
            .chain(
                self.open_request
                    .iter_mut()
                    .map(|request| &mut request.state.view.viewport),
            )
    }

    pub(super) fn current_viewport_basis(&self) -> ViewportBasis {
        self.grid_cache.placement(&self.settings)
    }

    pub(super) fn resize_viewports(&mut self, area: Rect) {
        let old = self.viewport_basis;
        let new = self.current_viewport_basis();
        self.viewport_basis = new;
        // Only grid size, rotation and flip move stored coordinates; composition pan and zoom do not.
        let key = |basis: ViewportBasis| basis.map(|p| ((p.width, p.height), p.rotation, p.flip));
        if key(old) == key(new) {
            return;
        }
        self.last_drag = None;
        // An empty grid has no viewport position to carry over.
        let (Some(old), Some(new)) = (old, new) else {
            return;
        };
        let aspect = self.cell_aspect;
        let source = self.source_size();
        for viewport in self.viewports_mut() {
            viewport.resize_grid(
                (old.width, old.height),
                (new.width, new.height),
                area,
                aspect,
                |point| remap_center(point, old, new, source),
            );
        }
    }

    pub(super) fn mass_colors(&self) -> [PaletteColor; 4] {
        self.mass_tones
            .unwrap_or_else(|| mass::tones_from_palette(self.settings.palette.colors(), &self.mass))
    }

    /// Refreshes grid/dither/mass caches and queues updated companion exports.
    pub(super) fn refresh(&mut self, inset_mass: bool) {
        let need_dither = self.view == View::Dithered || self.has_export();
        let need_mass = self.view == View::Mass || inset_mass || self.mass_export.is_some();
        let tones = need_mass.then(|| self.mass_colors());
        self.grid_cache.refresh(
            &self.document,
            &self.settings,
            need_dither,
            &self.mass,
            tones.as_ref(),
        );
        if let Some(export) = &mut self.export
            && export.select_card(self.settings.card)
            && self.notice.as_ref().is_some_and(|notice| matches!(&notice.source, Source::Export(path) if export.paths().contains(path)))
        {
            self.notice = None;
        }
        if let Some(placement) = self.grid_cache.placement(&self.settings)
            && let Some(export) = &mut self.export
            && let Some(job) = export.sync(
                &self.grid_cache,
                &self.document,
                &self.settings,
                placement,
                self.original.clone(),
            )
        {
            self.outbox.push((job, export::COMPANION_TAG));
        }
        if let (Some(export), Some(tones)) = (&mut self.mass_export, tones) {
            let version = self.grid_cache.mass_version();
            if let (Some(preview), Some(geometry)) =
                (self.grid_cache.grid(), self.grid_cache.mass_geometry())
            {
                if let Some(job) = export.sync(
                    version,
                    preview,
                    geometry,
                    tones.map(|tone| tone.rgb),
                    &self.mass,
                ) {
                    self.outbox.push((job, export::COMPANION_TAG));
                }
            } else if let Some((_, error)) = self.grid_cache.mass_error() {
                export.fail(version, error);
            }
        }
    }

    /// Selected preview pixels after sync, or None without a source.
    ///
    /// Panics if the selected processed view was never built.
    pub fn displayed(&self) -> Option<Pixels<'_>> {
        let grid = self.grid_cache.grid()?;
        Some(match self.view {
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
        if self.mass_minimap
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
