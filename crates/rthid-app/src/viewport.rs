//! Preview geometry in display units and grid dots.

/// Rectangle in frontend display units with exclusive right and bottom edges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Area {
    /// Left edge.
    pub x: u16,
    /// Top edge.
    pub y: u16,
    /// Horizontal extent.
    pub width: u16,
    /// Vertical extent.
    pub height: u16,
}

impl Area {
    /// Clips extents to the coordinate range.
    pub fn new(x: u16, y: u16, width: u16, height: u16) -> Self {
        Self {
            x,
            y,
            width: x.saturating_add(width) - x,
            height: y.saturating_add(height) - y,
        }
    }

    /// Exclusive horizontal limit.
    pub fn right(self) -> u16 {
        self.x.saturating_add(self.width)
    }

    /// Exclusive vertical limit.
    pub fn bottom(self) -> u16 {
        self.y.saturating_add(self.height)
    }

    /// Whether either dimension is zero.
    pub fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// Tests a position in the same display coordinates.
    pub fn contains(self, (x, y): (u16, u16)) -> bool {
        (self.x..self.right()).contains(&x) && (self.y..self.bottom()).contains(&y)
    }
}

/// Measurements used to project dots onto the preview.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplayUnits {
    /// Display unit height divided by its width at sampled zoom levels.
    pub aspect: f64,
    /// Native dot counts per unit at 100 percent. Enlarged dots follow this discrete
    /// layout while sampled zoom levels use the measured physical aspect.
    pub native_dots: (u16, u16),
}

impl Default for DisplayUnits {
    fn default() -> Self {
        Self {
            aspect: 1.0,
            native_dots: (1, 1),
        }
    }
}

/// Frontend measurements for one preview layout.
#[derive(Clone, Copy, Debug)]
pub struct PreviewSurface {
    /// Available display coordinates.
    pub area: Area,
    /// Shape and resolution of a display unit.
    pub units: DisplayUnits,
    /// Maximum map dimensions inside its border, absent when overlays are unavailable.
    pub minimap: Option<(u16, u16)>,
    /// Inset on each edge of the minimap.
    pub border: u16,
    /// Display units per wheel movement.
    pub wheel_step: u16,
    /// Display units per keyboard pan.
    pub key_step: u16,
    /// Board samples per display unit at sampled zoom levels.
    pub life_samples: (u32, u32),
}

/// Largest extent in display units inside `area` that keeps the grid shape when a display unit is
/// `aspect` times taller than wide. Each is at least 1 unless `area` is empty.
pub(crate) fn fit_aspect(w: u32, h: u32, area: Area, aspect: f64) -> (u16, u16) {
    if area.is_empty() {
        return (0, 0);
    }
    let scale =
        (f64::from(area.width) / f64::from(w)).min(f64::from(area.height) * aspect / f64::from(h));
    (
        (f64::from(w) * scale).floor().max(1.0) as u16,
        (f64::from(h) * scale / aspect).floor().max(1.0) as u16,
    )
}

/// Preview scale, ordered from the fitted image to enlarged dots.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zoom {
    /// Fits the whole grid within the available area.
    #[default]
    Fit,
    /// Samples two to four dot columns per display unit.
    Out(u8),
    /// Enlarges the native dot size by a factor of one to four.
    In(u8),
}

impl Zoom {
    /// Horizontal display units per dot at the current scale.
    pub fn scale(self, grid: (u32, u32), area: Area, units: DisplayUnits) -> f64 {
        match self {
            Self::Fit => {
                if grid.0 == 0 || grid.1 == 0 || area.is_empty() {
                    return 0.0;
                }
                (f64::from(area.width) / f64::from(grid.0))
                    .min(f64::from(area.height) * units.aspect / f64::from(grid.1))
            }
            Self::Out(n) => 1.0 / f64::from(n),
            Self::In(k) => f64::from(k) / f64::from(units.native_dots.0),
        }
    }

    /// Next scale in the chosen direction, skipping scales no larger than Fit.
    pub fn step(self, inward: bool, grid: (u32, u32), area: Area, units: DisplayUnits) -> Self {
        let mut steps = [
            Self::Out(4),
            Self::Out(3),
            Self::Out(2),
            Self::In(1),
            Self::In(2),
            Self::In(3),
            Self::In(4),
        ];
        steps.sort_by(|a, b| {
            a.scale(grid, area, units)
                .total_cmp(&b.scale(grid, area, units))
        });
        let fit = Self::Fit.scale(grid, area, units);
        let current = self.scale(grid, area, units);
        if inward {
            steps
                .into_iter()
                .find(|s| s.scale(grid, area, units) > current.max(fit))
                .unwrap_or(self)
        } else {
            steps
                .into_iter()
                .rev()
                .find(|s| {
                    let scale = s.scale(grid, area, units);
                    scale < current && scale > fit
                })
                .unwrap_or(Self::Fit)
        }
    }

    /// Dot span of one display unit on each axis.
    pub(crate) fn dots_per_unit(
        self,
        grid: (u32, u32),
        area: Area,
        units: DisplayUnits,
    ) -> (f64, f64) {
        match self {
            Self::In(k) => (
                f64::from(units.native_dots.0) / f64::from(k),
                f64::from(units.native_dots.1) / f64::from(k),
            ),
            _ => {
                let dots = 1.0 / self.scale(grid, area, units);
                (dots, dots * units.aspect)
            }
        }
    }
}

/// User controlled zoom, minimap visibility and dot origin.
#[derive(Default, Clone, Copy, Debug)]
pub struct Viewport {
    /// Current preview scale.
    pub zoom: Zoom,
    /// Whether the user has hidden the minimap.
    pub hide_minimap: bool,
    /// Leftmost grid column before clamping.
    pub x: u32,
    /// Topmost grid row before clamping.
    pub y: u32,
    /// Precise relative center retained across grid resizes, but not persisted.
    pub(crate) center: Option<RelativeCenter>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct RelativeCenter {
    point: (f64, f64),
    origin: (u32, u32),
    zoom: Zoom,
    area: Area,
    units: DisplayUnits,
}

// The in memory center is a rounding aid, not part of the saved view.
impl PartialEq for Viewport {
    fn eq(&self, other: &Self) -> bool {
        let Self {
            zoom,
            hide_minimap,
            x,
            y,
            center: _,
        } = self;
        (*zoom, *hide_minimap, *x, *y) == (other.zoom, other.hide_minimap, other.x, other.y)
    }
}

/// Preview coordinates shared by input and rendering without mutating the model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewGeometry {
    /// Grid dimensions in dots after scaling and rotation.
    pub grid: (u32, u32),
    /// Display coordinates available for the preview.
    pub area: Area,
    /// Current preview scale.
    pub zoom: Zoom,
    /// Projection used for navigation and sampling.
    pub units: DisplayUnits,
    /// Display units per wheel movement.
    pub wheel_step: u16,
    /// Display units per keyboard pan.
    pub key_step: u16,
    /// Fully visible dot dimensions used for navigation, status and overflow.
    pub visible: (u32, u32),
    /// Dot dimensions to paint, which at In(k) also include the partially visible edge dot.
    pub drawn: (u32, u32),
    /// Clamped dot origin of the visible region.
    pub origin: (u32, u32),
    /// Display coordinates occupied by the visible region.
    pub target: Area,
    /// Whether the minimap can be toggled in this layout.
    pub minimap_available: bool,
    /// Visible minimap and its highlighted region.
    pub minimap: Option<Minimap>,
}

impl PreviewGeometry {
    /// Resolves a preview position with the minimap above the image.
    pub fn region_at(&self, position: (u16, u16)) -> Option<crate::app::Region> {
        use crate::app::Region;
        if self.area.contains(position) {
            if let Some(map) = self.minimap {
                if map.map.contains(position) {
                    return Some(Region::Minimap);
                }
                if map.frame.contains(position) {
                    return Some(Region::MinimapBorder);
                }
            }
            Some(Region::Preview)
        } else {
            None
        }
    }

    /// Grid dot under a display unit center inside the preview target.
    /// Integer coordinates are dot centers. A trailing partial display unit maps to the
    /// last dot it draws.
    pub(crate) fn dot_at(&self, x: u16, y: u16) -> Option<(f64, f64)> {
        if !self.target.contains((x, y)) {
            return None;
        }
        let (dx, dy) = if self.zoom == Zoom::Fit {
            (
                f64::from(self.grid.0) / f64::from(self.target.width),
                f64::from(self.grid.1) / f64::from(self.target.height),
            )
        } else {
            self.zoom.dots_per_unit(self.grid, self.area, self.units)
        };
        let last = |len: u32| f64::from(len.saturating_sub(1));
        Some((
            (f64::from(self.origin.0) + (f64::from(x - self.target.x) + 0.5) * dx - 0.5)
                .clamp(0.0, last(self.grid.0)),
            (f64::from(self.origin.1) + (f64::from(y - self.target.y) + 0.5) * dy - 0.5)
                .clamp(0.0, last(self.grid.1)),
        ))
    }

    /// Whether any image dots lie outside the visible region.
    pub fn overflows(&self) -> bool {
        self.grid.0 > self.visible.0 || self.grid.1 > self.visible.1
    }

    /// Whole dot distance for a keyboard step on each axis.
    pub(crate) fn pan_step(&self) -> (u32, u32) {
        if self.zoom == Zoom::Fit || self.target.is_empty() {
            return (1, 1);
        }
        let (x, y) = self.zoom.dots_per_unit(self.grid, self.area, self.units);
        (
            (x * f64::from(self.key_step)).round().max(1.0) as u32,
            (y * f64::from(self.key_step)).round().max(1.0) as u32,
        )
    }
}

/// Minimap placement in the upper right of the preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Minimap {
    /// Inset including its border.
    pub frame: Area,
    /// Display units occupied by the fitted image inside the border.
    pub map: Area,
    /// Map units covering the visible dots, which stay undimmed.
    pub viewport: Area,
}

#[cfg(test)]
impl From<Area> for PreviewSurface {
    fn from(area: Area) -> Self {
        Self {
            area,
            units: DisplayUnits {
                aspect: 2.25,
                native_dots: (1, 2),
            },
            minimap: Some((
                (area.width / 3).min(18).saturating_sub(2),
                (area.height / 3).min(10).saturating_sub(2),
            )),
            border: 1,
            wheel_step: 6,
            key_step: 1,
            life_samples: (2, 3),
        }
    }
}

/// [`PreviewGeometry::new`] with the default minimap size.
#[cfg(test)]
pub(crate) fn geometry(
    viewport: &Viewport,
    grid: (u32, u32),
    area: impl Into<Area>,
    aspect: f64,
) -> PreviewGeometry {
    let area = area.into();
    let mut surface = PreviewSurface::from(area);
    surface.units.aspect = aspect;
    PreviewGeometry::new(viewport, grid, surface)
}

impl PreviewGeometry {
    /// Projects the viewport and optional inset into display coordinates.
    pub fn new(viewport: &Viewport, grid: (u32, u32), surface: PreviewSurface) -> Self {
        let PreviewSurface {
            area,
            units,
            minimap,
            border,
            ..
        } = surface;
        let (w, h) = grid;
        let mut viewport = *viewport;
        viewport.clamp(w, h, area, units);
        let visible = viewport.visible(w, h, area, units);
        // In(k) paints the partial edge dot as well, capped by the grid remaining from the origin
        // so painting never reads past the image. Other zooms paint exactly the visible region.
        let drawn = if let Zoom::In(k) = viewport.zoom {
            let k = u32::from(k);
            (
                (w - viewport.x)
                    .min((u32::from(area.width) * u32::from(units.native_dots.0)).div_ceil(k)),
                (h - viewport.y)
                    .min((u32::from(area.height) * u32::from(units.native_dots.1)).div_ceil(k)),
            )
        } else {
            visible
        };
        let (cw, ch) = if area.is_empty() || w == 0 || h == 0 {
            (0, 0)
        } else if viewport.zoom == Zoom::Fit {
            fit_aspect(w, h, area, units.aspect)
        } else {
            let (dx, dy) = viewport.zoom.dots_per_unit(grid, area, units);
            (
                ((f64::from(drawn.0) / dx).ceil() as u16).min(area.width),
                ((f64::from(drawn.1) / dy).ceil() as u16).min(area.height),
            )
        };
        let target = if viewport.zoom == Zoom::Fit {
            Area::new(
                area.x + (area.width - cw).div_ceil(2),
                area.y + (area.height - ch).div_ceil(2),
                cw,
                ch,
            )
        } else {
            Area::new(area.x, area.y, cw, ch)
        };
        let edges = border.saturating_mul(2);
        let inner = minimap
            .map(|(width, height)| {
                Area::new(
                    0,
                    0,
                    width.min(area.width.saturating_sub(edges)),
                    height.min(area.height.saturating_sub(edges)),
                )
            })
            .filter(|inner| w > 0 && h > 0 && inner.width >= 3 && inner.height >= 3);
        let minimap_available = inner.is_some();
        let minimap = inner.filter(|_| !viewport.hide_minimap).map(|inner| {
            let (mw, mh) = fit_aspect(w, h, inner, units.aspect);
            let frame = Area::new(area.right() - mw - edges, area.y, mw + edges, mh + edges);
            let map = Area::new(frame.x + border, frame.y + border, mw, mh);
            Minimap {
                frame,
                map,
                viewport: viewport.viewport_rect(w, h, visible, map),
            }
        });
        PreviewGeometry {
            grid,
            area,
            wheel_step: surface.wheel_step,
            key_step: surface.key_step,
            zoom: viewport.zoom,
            units,
            visible,
            drawn,
            origin: (viewport.x, viewport.y),
            target,
            minimap_available,
            minimap,
        }
    }
}
impl Viewport {
    fn relative_center(&self, grid: (u32, u32), area: Area, units: DisplayUnits) -> (f64, f64) {
        if let Some(center) = self.center
            && center.origin == (self.x, self.y)
            && center.zoom == self.zoom
            && center.area == area
            && center.units == units
        {
            return center.point;
        }
        let visible = self.visible(grid.0, grid.1, area, units);
        (
            (f64::from(self.x) + f64::from(visible.0) / 2.0) / f64::from(grid.0),
            (f64::from(self.y) + f64::from(visible.1) / 2.0) / f64::from(grid.1),
        )
    }

    fn remember_center(&mut self, grid: (u32, u32), area: Area, units: DisplayUnits) {
        if grid.0 == 0 || grid.1 == 0 {
            self.center = None;
            return;
        }
        self.center = Some(RelativeCenter {
            point: self.relative_center(grid, area, units),
            origin: (self.x, self.y),
            zoom: self.zoom,
            area,
            units,
        });
    }

    /// Flips visibility when the current preview supports a minimap.
    pub(crate) fn toggle_minimap(&mut self, geometry: &PreviewGeometry) {
        if geometry.minimap_available {
            self.hide_minimap = !self.hide_minimap;
        }
    }

    /// Whole dots that fit. A clipped edge dot is excluded so it stays reachable by panning
    /// and the status line does not report it as shown.
    pub(crate) fn visible(&self, w: u32, h: u32, area: Area, units: DisplayUnits) -> (u32, u32) {
        if self.zoom == Zoom::Fit {
            return (w, h);
        }
        if area.is_empty() {
            return (0, 0);
        }
        let (dx, dy) = self.zoom.dots_per_unit((w, h), area, units);
        let count = |cells: u16, dots: f64| (f64::from(cells) * dots).floor() as u32;
        (w.min(count(area.width, dx)), h.min(count(area.height, dy)))
    }

    /// Keeps the visible region inside the grid.
    pub(crate) fn clamp(&mut self, w: u32, h: u32, area: Area, units: DisplayUnits) {
        let (vw, vh) = self.visible(w, h, area, units);
        self.x = self.x.min(w.saturating_sub(vw));
        self.y = self.y.min(h.saturating_sub(vh));
    }

    /// Keeps the visible center on the same relative image point after a grid resize.
    pub(crate) fn resize_grid(
        &mut self,
        old: (u32, u32),
        new: (u32, u32),
        area: Area,
        units: DisplayUnits,
        transform: impl FnOnce((f64, f64)) -> (f64, f64),
    ) {
        if old.0 == 0 || old.1 == 0 || new.0 == 0 || new.1 == 0 {
            return;
        }
        let center = transform(self.relative_center(old, area, units));
        let new_visible = self.visible(new.0, new.1, area, units);
        let origin = |center: f64, new: u32, visible: u32| {
            (center * f64::from(new) - f64::from(visible) / 2.0)
                .round()
                .max(0.0) as u32
        };
        self.x = origin(center.0, new.0, new_visible.0);
        self.y = origin(center.1, new.1, new_visible.1);
        self.clamp(new.0, new.1, area, units);
        self.center = Some(RelativeCenter {
            point: center,
            origin: (self.x, self.y),
            zoom: self.zoom,
            area,
            units,
        });
    }

    /// Changes scale around the visible center, then clamps to the grid.
    pub(crate) fn set_zoom(&mut self, zoom: Zoom, geometry: &PreviewGeometry) {
        self.zoom = zoom;
        let (w, h) = geometry.grid;
        let next = self.visible(w, h, geometry.area, geometry.units);
        self.x = (geometry.origin.0 + geometry.visible.0 / 2).saturating_sub(next.0 / 2);
        self.y = (geometry.origin.1 + geometry.visible.1 / 2).saturating_sub(next.1 / 2);
        self.clamp(w, h, geometry.area, geometry.units);
        self.remember_center((w, h), geometry.area, geometry.units);
    }

    /// Shifts the visible region by dots and clamps to the grid.
    pub(crate) fn pan(&mut self, dx: i64, dy: i64, geometry: &PreviewGeometry) {
        self.x = i64::from(geometry.origin.0)
            .saturating_add(dx)
            .clamp(0, i64::from(u32::MAX)) as u32;
        self.y = i64::from(geometry.origin.1)
            .saturating_add(dy)
            .clamp(0, i64::from(u32::MAX)) as u32;
        self.clamp(
            geometry.grid.0,
            geometry.grid.1,
            geometry.area,
            geometry.units,
        );
        self.remember_center(geometry.grid, geometry.area, geometry.units);
    }

    /// Centers the visible region on a display position inside the map.
    /// Does nothing without a minimap.
    pub(crate) fn center_on_minimap(&mut self, point: (u16, u16), geometry: &PreviewGeometry) {
        let Some(Minimap { map, .. }) = geometry.minimap else {
            return;
        };
        let (w, h) = geometry.grid;
        let (vw, vh) = geometry.visible;
        // Spreads map units over [0, dots], so the end units reach the grid edges and each
        // interior target stays inside its clicked unit. A single unit axis has no position to pick.
        let delta = |cell: u16, cells: u16, dots: u32, visible: u32, origin: u32| {
            if cells == 1 {
                return 0;
            }
            let center = (u64::from(cell) * u64::from(dots) / u64::from(cells - 1)) as i64;
            center - i64::from(visible / 2) - i64::from(origin)
        };
        self.pan(
            delta(point.0 - map.x, map.width, w, vw, geometry.origin.0),
            delta(point.1 - map.y, map.height, h, vh, geometry.origin.1),
            geometry,
        );
    }

    /// Map units covering the visible dots, at least one unit on each axis.
    fn viewport_rect(&self, w: u32, h: u32, visible: (u32, u32), map: Area) -> Area {
        let project = |start: u32, length: u32, total: u32, cells: u16| {
            let first = (u64::from(start) * u64::from(cells) / u64::from(total)) as u16;
            let end =
                (u64::from(start + length) * u64::from(cells)).div_ceil(u64::from(total)) as u16;
            (first.min(cells - 1), end.min(cells).max(first + 1) - first)
        };
        let (x, width) = project(self.x, visible.0, w, map.width);
        let (y, height) = project(self.y, visible.1, h, map.height);
        Area::new(map.x + x, map.y + y, width, height)
    }
}

/// Grid index of the dot sampled for sample (sx, sy) at Fit and Out(n).
pub fn overview_dot(
    geometry: &PreviewGeometry,
    (cols, rows): (u32, u32),
    sx: u32,
    sy: u32,
) -> usize {
    let (w, h) = geometry.visible;
    let (ox, oy) = geometry.origin;
    let (cw, ch) = (geometry.target.width, geometry.target.height);
    let (x, y) = if let Zoom::Out(n) = geometry.zoom {
        (
            ((f64::from(sx) + 0.5) * f64::from(n) / f64::from(cols)) as u32,
            ((f64::from(sy) + 0.5) * f64::from(n) * geometry.units.aspect / f64::from(rows)) as u32,
        )
    } else {
        (
            ((u64::from(sx) * 2 + 1) * u64::from(w) / (u64::from(cw) * u64::from(cols) * 2)) as u32,
            ((u64::from(sy) * 2 + 1) * u64::from(h) / (u64::from(ch) * u64::from(rows) * 2)) as u32,
        )
    };
    let (x, y) = (x.min(w - 1), y.min(h - 1));
    ((oy + y) * geometry.grid.0 + ox + x) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    const CELL_ASPECT: f64 = 2.25;
    fn terminal_units(aspect: f64) -> DisplayUnits {
        DisplayUnits {
            aspect,
            native_dots: (1, 2),
        }
    }

    const STEPS: [Zoom; 8] = [
        Zoom::Fit,
        Zoom::Out(4),
        Zoom::Out(3),
        Zoom::Out(2),
        Zoom::In(1),
        Zoom::In(2),
        Zoom::In(3),
        Zoom::In(4),
    ];

    #[test]
    fn pixel_surface_uses_square_dots_and_its_own_border() {
        let surface = PreviewSurface {
            area: Area::new(5, 7, 23, 17),
            units: DisplayUnits::default(),
            border: 2,
            minimap: Some((8, 8)),
            wheel_step: 6,
            key_step: 1,
            life_samples: (1, 1),
        };
        let viewport = Viewport {
            zoom: Zoom::In(2),
            ..Viewport::default()
        };
        let g = PreviewGeometry::new(&viewport, (64, 64), surface);
        assert_eq!(g.visible, (11, 8));
        assert_eq!(g.drawn, (12, 9));
        assert_eq!(g.dot_at(8, 10), Some((1.25, 1.25)));
        let inset = g.minimap.unwrap();
        assert_eq!(inset.frame, Area::new(16, 7, 12, 12));
        assert_eq!(inset.map, Area::new(18, 9, 8, 8));
    }

    #[test]
    fn cell_centers_map_to_dots_at_fit_out_and_in() {
        let area = Area::new(3, 5, 20, 10);
        for (zoom, target, first, second) in [
            (
                Zoom::Fit,
                Area::new(3, 6, 20, 8),
                (2.0, 5.125),
                (7.0, 16.375),
            ),
            (Zoom::Out(2), area, (12.5, 9.75), (14.5, 14.25)),
            (Zoom::In(2), area, (11.75, 8.0), (12.25, 9.0)),
        ] {
            let viewport = Viewport {
                zoom,
                x: 12,
                y: 8,
                ..Viewport::default()
            };
            let g = geometry(&viewport, (100, 90), area, CELL_ASPECT);
            assert_eq!(g.target, target);
            assert_eq!(g.dot_at(target.x, target.y), Some(first));
            assert_eq!(g.dot_at(target.x + 1, target.y + 1), Some(second));
            assert_eq!(g.dot_at(target.x - 1, target.y), None);
            assert_eq!(g.dot_at(target.right(), target.y), None);
            assert_eq!(g.dot_at(target.x, target.bottom()), None);
        }
    }

    #[test]
    fn trailing_partial_cells_map_to_the_last_dot() {
        let viewport = Viewport {
            zoom: Zoom::In(1),
            ..Viewport::default()
        };
        let area = Area::new(0, 0, 20, 10);
        for (grid, row, y) in [((10, 1), 0, 0.0), ((10, 3), 1, 2.0)] {
            let g = geometry(&viewport, grid, area, CELL_ASPECT);
            assert_eq!(g.dot_at(g.target.x, g.target.y + row), Some((0.0, y)));
        }
    }

    #[test]
    fn partial_edge_dots_remain_reachable() {
        for (zoom, area, visible, origin) in [
            // 47 columns at 3x clip the sixteenth column, while 23 rows at 3x and 31 rows at 4x clip the sixteenth row.
            (Zoom::In(3), Area::new(0, 0, 47, 24), (15, 16), (1, 0)),
            (Zoom::In(3), Area::new(0, 0, 48, 23), (16, 15), (0, 1)),
            (Zoom::In(4), Area::new(0, 0, 64, 31), (16, 15), (0, 1)),
        ] {
            let mut viewport = Viewport {
                zoom,
                ..Viewport::default()
            };
            let before = geometry(&viewport, (16, 16), area, CELL_ASPECT);
            assert_eq!(before.visible, visible);
            assert_eq!(before.drawn, (16, 16));
            assert_eq!(before.target, area);
            assert!(before.overflows());
            let map = before.minimap.unwrap();
            assert_eq!(
                map.viewport,
                viewport.viewport_rect(16, 16, visible, map.map)
            );
            viewport.pan(i64::MAX, i64::MAX, &before);
            let after = geometry(&viewport, (16, 16), area, CELL_ASPECT);
            assert_eq!(after.origin, origin);
            assert_eq!(after.drawn, visible);
            assert_eq!(
                (after.origin.0 + visible.0, after.origin.1 + visible.1),
                (16, 16)
            );
        }
    }

    #[test]
    fn zoom_step_table_and_limits() {
        let grid = (1000, 1000);
        let area = Area::new(2, 3, 48, 18);
        for (i, zoom) in STEPS.into_iter().enumerate() {
            assert_eq!(
                zoom.step(true, grid, area, terminal_units(CELL_ASPECT)),
                STEPS[(i + 1).min(7)]
            );
            assert_eq!(
                zoom.step(false, grid, area, terminal_units(CELL_ASPECT)),
                STEPS[i.saturating_sub(1)]
            );
        }
        assert_eq!(Zoom::default(), Zoom::Fit);
    }

    #[test]
    fn steps_no_larger_than_fit_are_skipped_in_both_directions() {
        let grid = (120, 1);
        for (width, first) in [
            (20, Zoom::Out(4)),
            (30, Zoom::Out(3)),
            (40, Zoom::Out(2)),
            (60, Zoom::In(1)),
            (120, Zoom::In(2)),
            (240, Zoom::In(3)),
            (360, Zoom::In(4)),
            (480, Zoom::Fit),
            (600, Zoom::Fit),
        ] {
            let area = Area::new(0, 0, width, 100);
            assert_eq!(
                Zoom::Fit.step(true, grid, area, terminal_units(CELL_ASPECT)),
                first,
                "width {width}"
            );
            assert_eq!(
                first.step(false, grid, area, terminal_units(CELL_ASPECT)),
                Zoom::Fit,
                "width {width}"
            );
        }
    }

    #[test]
    fn visible_regions_targets_and_clamps_at_every_zoom() {
        let area = Area::new(2, 3, 48, 18);
        let grid = (1000, 1000);
        for (zoom, visible) in [
            (Zoom::Fit, grid),
            (Zoom::Out(4), (192, 162)),
            (Zoom::Out(3), (144, 121)),
            (Zoom::Out(2), (96, 81)),
            (Zoom::In(1), (48, 36)),
            (Zoom::In(2), (24, 18)),
            (Zoom::In(3), (16, 12)),
            (Zoom::In(4), (12, 9)),
        ] {
            let mut viewport = Viewport {
                zoom,
                x: 9999,
                y: 9999,
                ..Viewport::default()
            };
            let g = geometry(&viewport, grid, area, CELL_ASPECT);
            assert_eq!(g.zoom, zoom);
            assert_eq!(g.visible, visible);
            assert_eq!(g.origin, (1000 - visible.0, 1000 - visible.1));
            assert_eq!((viewport.x, viewport.y), (9999, 9999));
            assert_eq!(
                g.target,
                if zoom == Zoom::Fit {
                    Area::new(6, 3, 40, 18)
                } else {
                    area
                }
            );
            viewport.pan(i64::MAX, i64::MAX, &g);
            assert_eq!((viewport.x, viewport.y), g.origin);
            viewport.pan(
                i64::MIN,
                i64::MIN,
                &geometry(&viewport, grid, area, CELL_ASPECT),
            );
            assert_eq!((viewport.x, viewport.y), (0, 0));
            viewport.pan(1, 1, &geometry(&viewport, grid, area, CELL_ASPECT));
            assert_eq!(
                (viewport.x, viewport.y),
                if zoom == Zoom::Fit { (0, 0) } else { (1, 1) }
            );
        }
    }

    #[test]
    fn zoom_preserves_the_center_dot_and_clamps_at_edges() {
        let area = Area::new(0, 0, 48, 18);
        let grid = (1000, 1000);
        let mut viewport = Viewport::default();
        for zoom in STEPS.into_iter().chain(STEPS.into_iter().rev()) {
            let before = geometry(&viewport, grid, area, CELL_ASPECT);
            let center = (
                before.origin.0 + before.visible.0 / 2,
                before.origin.1 + before.visible.1 / 2,
            );
            viewport.set_zoom(zoom, &before);
            let after = geometry(&viewport, grid, area, CELL_ASPECT);
            assert_eq!(
                (
                    after.origin.0 + after.visible.0 / 2,
                    after.origin.1 + after.visible.1 / 2
                ),
                center
            );
        }
        viewport.zoom = Zoom::In(4);
        viewport.set_zoom(Zoom::Out(4), &geometry(&viewport, grid, area, CELL_ASPECT));
        assert_eq!((viewport.x, viewport.y), (0, 0));
    }

    #[test]
    fn minimap_corner_clicks_reach_grid_edges() {
        let mut viewport = Viewport {
            zoom: Zoom::In(4),
            ..Default::default()
        };
        let area = Area::new(2, 3, 60, 30);
        let grid = (1000, 1000);
        let g = geometry(&viewport, grid, area, CELL_ASPECT);
        let map = g.minimap.unwrap().map;
        viewport.center_on_minimap((map.right() - 1, map.bottom() - 1), &g);
        assert_eq!(
            (viewport.x, viewport.y),
            (grid.0 - g.visible.0, grid.1 - g.visible.1)
        );
        let g = geometry(&viewport, grid, area, CELL_ASPECT);
        viewport.center_on_minimap((map.x, map.y), &g);
        assert_eq!((viewport.x, viewport.y), (0, 0));
    }

    #[test]
    fn minimap_requires_grid_space_and_user_visibility() {
        let area = Area::new(2, 3, 48, 18);
        for zoom in STEPS {
            for hidden in [false, true] {
                for grid in [(120, 120), (1, 1), (0, 0)] {
                    let viewport = Viewport {
                        zoom,
                        hide_minimap: hidden,
                        ..Viewport::default()
                    };
                    let g = geometry(&viewport, grid, area, CELL_ASPECT);
                    assert_eq!(g.minimap.is_some(), !hidden && grid.0 > 0 && grid.1 > 0);
                    assert!(
                        geometry(&viewport, grid, Area::new(0, 0, 10, 5), CELL_ASPECT)
                            .minimap
                            .is_none()
                    );
                }
            }
        }
        let viewport = Viewport {
            zoom: Zoom::In(1),
            x: 72,
            y: 84,
            ..Viewport::default()
        };
        assert_eq!(
            geometry(&viewport, (120, 120), area, CELL_ASPECT).minimap,
            Some(Minimap {
                frame: Area::new(39, 3, 11, 6),
                map: Area::new(40, 4, 9, 4),
                viewport: Area::new(45, 6, 4, 2),
            })
        );
    }

    #[test]
    fn minimap_frame_hugs_wide_map_at_top_right() {
        let area = Area::new(2, 3, 48, 18);
        let viewport = Viewport {
            zoom: Zoom::In(1),
            ..Viewport::default()
        };
        assert_eq!(
            geometry(&viewport, (480, 120), area, CELL_ASPECT)
                .minimap
                .map(|m| (m.frame, m.map)),
            Some((Area::new(34, 3, 16, 3), Area::new(35, 4, 14, 1)))
        );
    }

    #[test]
    fn minimap_click_keeps_one_cell_axis_in_place() {
        let area = Area::new(2, 3, 48, 18);
        let grid = (480, 120);
        for y in [0, 120] {
            let mut viewport = Viewport {
                zoom: Zoom::In(1),
                y,
                ..Viewport::default()
            };
            let g = geometry(&viewport, grid, area, CELL_ASPECT);
            let map = g.minimap.unwrap().map;
            assert_eq!(map.height, 1);
            assert!(g.visible.1 < grid.1);
            viewport.center_on_minimap((map.right() - 1, map.y), &g);
            assert_eq!(viewport.x, grid.0 - g.visible.0);
            assert_eq!(viewport.y, g.origin.1);
        }
    }

    #[test]
    fn empty_previews_and_aspect_fit() {
        for zoom in STEPS {
            let viewport = Viewport {
                zoom,
                ..Viewport::default()
            };
            for area in [
                Area::default(),
                Area::new(2, 3, 0, 5),
                Area::new(2, 3, 5, 0),
            ] {
                let g = geometry(&viewport, (100, 100), area, CELL_ASPECT);
                assert!(g.target.is_empty());
                assert!(g.minimap.is_none());
            }
        }
        assert_eq!(
            fit_aspect(120, 120, Area::new(0, 0, 60, 40), CELL_ASPECT),
            (60, 26)
        );
        assert_eq!(
            fit_aspect(120, 120, Area::new(0, 0, 20, 5), CELL_ASPECT),
            (11, 5)
        );
        assert_eq!(
            fit_aspect(1, 1000, Area::new(0, 0, 1, 1), CELL_ASPECT),
            (1, 1)
        );
    }
}
