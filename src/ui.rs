//! Screen layout and per frame drawing of the preview, control blocks, help line
//! and status line.
//!
//! Drawing borrows App immutably. Renderer retains preview caches and terminal
//! graphics along with list scroll positions and text cursors.

#[cfg(test)]
mod app_tests;
mod fields;
mod lists;
mod modal;
#[cfg(test)]
mod modal_tests;
pub(crate) mod terminal;
use crate::selection::{Row, Selection};
use crate::{
    brush::BrushRow,
    cells,
    modal::Modal,
    print,
    view::{Pixels, View},
    viewport,
};
pub(crate) use fields::TextFields;
use lists::Lists;
use modal::{confirm_lines, modal_hints, modal_layout};
use modal::{dropdown_rows, editor_prefix, editor_rows, preset_rows, swatch_span, template_rows};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout as Split, Margin, Position, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use rthid_graphics::Graphics;
use rthid_widgets::{Dialog, Hint, KeyHelp, ListRender, ListView, TextInput, hint_line};

use crate::{
    app::{App, Focus, Region},
    settings::{GROUP_LENS, GROUPS, Setting},
};

type KeySection = (&'static str, &'static [Hint]);

const PARAMETERS_KEYS: KeySection = (
    "Parameters",
    &[
        ListView::MOVE,
        Hint::new("Left/Right h/l", "change/fold"),
        Hint::new("Enter", "list/seed/toggle"),
        Hint::new("d", "reset"),
    ],
);
const BRUSH_KEYS: KeySection = (
    "Brush",
    &[
        ListView::MOVE,
        Hint::new("Left/Right h/l", "change"),
        Hint::new("d", "reset"),
    ],
);
const PREVIEW_KEYS: KeySection = (
    "Preview",
    &[Hint::new("hjkl/arrows", "pan"), Hint::new("HJKL", "page")],
);
const NEW_LAYER: Hint = Hint::new("n", "new layer");
const UNDO_PAINT: Hint = Hint::new("Ctrl+Z", "undo paint");
const REDO_PAINT: Hint = Hint::new("Ctrl+Y", "redo paint");
const UNDO_PAINT_KEYS: Hint = Hint::new("Ctrl+Z / u", "undo paint");
const REDO_PAINT_KEYS: Hint = Hint::new("Ctrl+Y / U", "redo paint");
const TARGET_LAYER: Hint = Hint::new("Enter", "target");
const SHOW_LAYER: Hint = Hint::new("v", "show/hide");
const DELETE_LAYER: Hint = Hint::new("x", "delete");
const MOVE_LAYER: Hint = Hint::new("[ ]", "move");
const BRUSH_TOGGLE: Hint = Hint::new("b", "brush");
const BRUSH_MODE: Hint = Hint::new("B", "dodge/burn");
const PAINT_DRAG: Hint = Hint::new("left drag", "paint");
const TOGGLE_VIEW: Hint = Hint::new("Space", "original/dither");
const EXIT_PREVIEW: Hint = Hint::new("Esc", "parameters");
const LAYERS_KEYS: KeySection = (
    "Layers",
    &[
        ListView::MOVE,
        TARGET_LAYER,
        SHOW_LAYER,
        DELETE_LAYER,
        MOVE_LAYER,
    ],
);
const PREVIEW_MOUSE: KeySection = (
    "Mouse: preview",
    &[
        Hint::new("minimap click/drag", "center view"),
        Hint::new("drag on preview", "move image"),
        PAINT_DRAG,
        Hint::new("wheel", "pan"),
    ],
);
const PANEL_MOUSE: KeySection = (
    "Mouse: panel",
    &[
        Hint::new("click row", "focus/select"),
        Hint::new("click again", "list"),
        Hint::new("click header", "collapse/expand"),
        Hint::new("wheel", "focus/select"),
    ],
);
const BRUSH_MOUSE: KeySection = (
    "Mouse: brush",
    &[
        PAINT_DRAG,
        Hint::new("click row", "focus/select"),
        Hint::new("wheel", "focus/select"),
    ],
);
const LAYERS_MOUSE: KeySection = (
    "Mouse: layers",
    &[
        Hint::new("layer click", "focus/select"),
        Hint::new("click again", "target on/off"),
        Hint::new("click on mark", "show/hide"),
        Hint::new("layer drag", "reorder"),
        Hint::new("wheel", "focus/select"),
    ],
);
const GENERAL_KEYS: KeySection = (
    "General",
    &[
        Hint::new("Tab/BackTab", "focus"),
        EXIT_PREVIEW,
        Hint::new("?", "keys"),
        BRUSH_TOGGLE,
        BRUSH_MODE,
        Hint::new("q/Ctrl+C", "quit"),
        Hint::new("o", "open"),
        Hint::new("E", "export"),
        Hint::new("Ctrl+S", "save"),
        Hint::new("P", "presets"),
        Hint::new("T", "templates"),
    ],
);
const LIFE: Hint = Hint::new("G", "Life");
const DITHERED_KEYS: KeySection = ("Dithered", &[LIFE]);
const IMAGE_KEYS: KeySection = (
    "Image",
    &[
        TOGGLE_VIEW,
        Hint::new("a", "mass study"),
        Hint::new("r/R", "rotate"),
        Hint::new("f", "flip"),
        Hint::new("+/=/- 0", "zoom/fit"),
        Hint::new("m/M", "map/mass map"),
    ],
);
const KEY_HELP_REGIONS: &[(Focus, &str, &[KeySection])] = &[
    (
        Focus::Preview,
        "Keys · Preview",
        &[PREVIEW_KEYS, PREVIEW_MOUSE],
    ),
    (
        Focus::Parameters,
        "Keys · Parameters",
        &[PARAMETERS_KEYS, PANEL_MOUSE],
    ),
    (Focus::Brush, "Keys · Brush", &[BRUSH_KEYS, BRUSH_MOUSE]),
    (Focus::Layers, "Keys · Layers", &[LAYERS_KEYS, LAYERS_MOUSE]),
];
const KEY_HELP_GLOBAL: &[KeySection] = &[
    GENERAL_KEYS,
    DITHERED_KEYS,
    IMAGE_KEYS,
    (
        "Layer history",
        &[NEW_LAYER, UNDO_PAINT_KEYS, REDO_PAINT_KEYS],
    ),
];
const KEY_HELP_LEFT: &[KeySection] = &[
    PARAMETERS_KEYS,
    BRUSH_KEYS,
    IMAGE_KEYS,
    (
        "Layers",
        &[
            NEW_LAYER,
            UNDO_PAINT_KEYS,
            REDO_PAINT_KEYS,
            ListView::MOVE,
            TARGET_LAYER,
            SHOW_LAYER,
            DELETE_LAYER,
            MOVE_LAYER,
        ],
    ),
    PREVIEW_KEYS,
];
const KEY_HELP_RIGHT: &[KeySection] = &[
    GENERAL_KEYS,
    DITHERED_KEYS,
    (
        "Mouse: blocks/preview",
        &[
            Hint::new("minimap click/drag", "center view"),
            Hint::new("drag on preview", "move image"),
            PAINT_DRAG,
            Hint::new("click row", "focus/select"),
            Hint::new("panel click again", "list"),
            Hint::new("click again", "target on/off"),
            Hint::new("click header", "fold/unfold"),
            Hint::new("click on mark", "show/hide"),
            Hint::new("layer drag", "reorder"),
            Hint::new("wheel", "select/pan"),
        ],
    ),
    (
        "Mouse: dialogs",
        &[ListView::CLICK, ListView::CLICK_AGAIN, ListView::WHEEL],
    ),
];

fn zoom_hint(app: &App, geometry: &viewport::PreviewGeometry) -> Option<Hint> {
    let can_zoom_in =
        app.view
            .viewport
            .zoom
            .step(true, geometry.grid, geometry.area, geometry.units)
            != app.view.viewport.zoom;
    let can_zoom_out =
        app.view
            .viewport
            .zoom
            .step(false, geometry.grid, geometry.area, geometry.units)
            != app.view.viewport.zoom;
    let key = match (can_zoom_in, can_zoom_out) {
        (true, true) => "+/-",
        (true, false) => "+",
        (false, true) => "-",
        (false, false) => return None,
    };
    Some(Hint::new(key, "zoom"))
}

fn hints(scroll: u16, app: &App, geometry: &viewport::PreviewGeometry) -> Vec<Hint> {
    if app.overlay_open() || app.source_path().is_none() {
        return main_hints(scroll, app, geometry);
    }

    // Priority: focus controls, layer actions, brush toggle, history, generic hints.
    let mut result = focus_hints(app, geometry);
    let layer_focus = app.focused_layer().is_some();
    if layer_focus {
        result.extend([SHOW_LAYER, DELETE_LAYER]);
        if app.document.layers().len() > 1 {
            result.push(TARGET_LAYER);
            result.push(MOVE_LAYER);
        }
        result.push(NEW_LAYER);
    }
    let brush_first = matches!(app.focus, Focus::Brush | Focus::Layers);
    if brush_first {
        result.extend(brush_hints(app));
    }
    if app.can_paint()
        && let Some(index) = app.document.target()
    {
        if app.document.can_undo(index) {
            result.push(UNDO_PAINT);
        }
        if app.document.can_redo(index) {
            result.push(REDO_PAINT);
        }
    }
    if !brush_first {
        result.extend(brush_hints(app));
    }
    if !layer_focus {
        result.push(NEW_LAYER);
    }
    if app.can_toggle_life() {
        result.push(LIFE);
    }
    result.extend(generic_main_hints(app, geometry));
    result
}

fn brush_hints(app: &App) -> Vec<Hint> {
    [
        Some(BRUSH_TOGGLE),
        app.brush.active.then_some(BRUSH_MODE),
        (app.brush.active && app.can_paint()).then_some(PAINT_DRAG),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn main_hints(scroll: u16, app: &App, geometry: &viewport::PreviewGeometry) -> Vec<Hint> {
    if let Some(keys) = &app.keys {
        let max = key_help_scroll_max(app, geometry.area.height);
        let offset = scroll.min(max);
        let mut hints = vec![
            Hint::new("Esc", "close"),
            Hint::new("?", if keys.all { "this region" } else { "all keys" }),
        ];
        if offset > 0 {
            hints.push(Hint::new("Up/k", "scroll up"));
        }
        if offset < max {
            hints.push(Hint::new("Down/j", "scroll down"));
        }
        return hints;
    }
    if let Some(modal) = &app.modal {
        return modal_hints(modal, &app.modal_ctx());
    }
    let mut result = focus_hints(app, geometry);
    result.extend(generic_main_hints(app, geometry));
    result
}

fn focus_hints(app: &App, geometry: &viewport::PreviewGeometry) -> Vec<Hint> {
    let reset = app
        .selected_setting()
        .is_some_and(|setting| app.settings.is_changed(setting, &app.library.palettes));
    if app.focus == Focus::Preview {
        if app.source_path().is_none() {
            return Vec::new();
        }
        let overflowing = geometry.overflows();
        let zoomed = app.view.viewport.zoom != viewport::Zoom::Fit;
        let mass_map = app.mass_map_available(geometry);
        return [
            overflowing.then_some(Hint::new("hjkl/arrows", "pan")),
            overflowing.then_some(Hint::new("HJKL", "page")),
            zoom_hint(app, geometry),
            zoomed.then_some(Hint::new("0", "fit")),
            geometry.minimap_available.then_some(Hint::new("m", "map")),
            mass_map.then_some(Hint::new("M", "mass map")),
        ]
        .into_iter()
        .flatten()
        .collect();
    }
    let mut result = if app.focus == Focus::Layers && app.document.layers().len() <= 1 {
        Vec::new()
    } else {
        vec![ListView::MOVE]
    };
    match app.focus {
        Focus::Parameters => match app.panel.selected(&GROUP_LENS) {
            Some(Row::Header(_)) => result.extend_from_slice(header_hints(&app.panel, &GROUP_LENS)),
            Some(Row::Item(i)) => {
                let setting = Setting::ALL[i];
                if setting.is_active(&app.settings) {
                    result.push(Hint::new("Left/Right h/l", "change"));
                    if setting.list_title().is_some() {
                        result.push(Hint::new("Enter", "list"));
                    }
                    if app.settings.can_reseed(setting) {
                        result.push(Hint::new("Enter", "new seed"));
                    }
                    if reset {
                        result.push(Hint::new("d", "reset"));
                    }
                }
            }
            None => {}
        },
        Focus::Brush => {
            result.push(Hint::new("Left/Right h/l", "change"));
            if app
                .selected_brush_row()
                .is_some_and(|row| row.changed(app.brush.controls))
            {
                result.push(Hint::new("d", "reset"));
            }
        }
        _ => {}
    }
    result
}

fn header_hints(outline: &crate::selection::Outline, lens: &[usize]) -> &'static [Hint] {
    match outline.selected(lens) {
        Some(Row::Header(group)) if outline.is_collapsed(group) => {
            &[ListView::EXPAND, ListView::TOGGLE]
        }
        Some(Row::Header(_)) => &[ListView::COLLAPSE, ListView::TOGGLE],
        _ => &[],
    }
}

fn generic_main_hints(app: &App, geometry: &viewport::PreviewGeometry) -> Vec<Hint> {
    let image = app.source_path().is_some();
    if app.focus == Focus::Preview {
        return if image {
            vec![
                TOGGLE_VIEW,
                Hint::new("a", "mass study"),
                Hint::new("Tab", "focus"),
                EXIT_PREVIEW,
                Hint::new("q", "quit"),
                Hint::new("r/R", "rotate"),
                Hint::new("f", "flip"),
                Hint::new("o", "open"),
                Hint::new("E", "export"),
                Hint::new("Ctrl+S", "save"),
                Hint::new("P", "presets"),
                Hint::new("T", "templates"),
            ]
        } else {
            vec![
                Hint::new("o", "open"),
                Hint::new("E", "export"),
                Hint::new("Tab", "focus"),
                EXIT_PREVIEW,
                Hint::new("q", "quit"),
                Hint::new("P", "presets"),
                Hint::new("T", "templates"),
            ]
        };
    }
    let zoomed = app.view.viewport.zoom != viewport::Zoom::Fit;
    let mass_map = app.mass_map_available(geometry);
    [
        Some(Hint::new("Tab", "focus")),
        Some(Hint::new("q", "quit")),
        Some(Hint::new("o", "open")),
        Some(Hint::new("E", "export")),
        image.then_some(Hint::new("Ctrl+S", "save")),
        image.then_some(TOGGLE_VIEW),
        image.then_some(Hint::new("a", "mass study")),
        image.then(|| zoom_hint(app, geometry)).flatten(),
        (image && zoomed).then_some(Hint::new("0", "fit")),
        (image && geometry.minimap_available).then_some(Hint::new("m", "map")),
        (image && mass_map).then_some(Hint::new("M", "mass map")),
        Some(Hint::new("P", "presets")),
        Some(Hint::new("T", "templates")),
        image.then_some(Hint::new("r/R", "rotate")),
        image.then_some(Hint::new("f", "flip")),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn more_hint(app: &App) -> Option<Hint> {
    (!app.overlay_open()).then_some(Hint::new("?", "keys"))
}

/// Terminal regions shared by input handling and rendering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// Full terminal rectangle for modal placement.
    pub screen: Rect,
    /// Preview border and title.
    pub preview_block: Rect,
    /// Preview content inside the border, the area passed to App::sync and
    /// App::geometry.
    pub preview: Rect,
    /// Parameter list including its border.
    pub parameters: Rect,
    /// Brush list including its border.
    pub brush: Rect,
    /// Layer list including its border.
    pub layers: Rect,
    /// Key bindings below the body.
    pub help: Rect,
    /// Preview and export status.
    pub status: Rect,
}

/// Reserves Brush and Layers rows beside the preview, with remaining height for Parameters.
pub fn layout(screen: impl Into<Rect>, layer_count: usize) -> Layout {
    let screen = screen.into();
    let [body, help, status] = Split::vertical([
        Constraint::Min(0),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(screen);
    let [preview_block, panel] =
        Split::horizontal([Constraint::Min(0), Constraint::Length(29)]).areas(body);
    let brush_height = (BrushRow::ALL.len() as u16 + 2).min(panel.height.saturating_sub(2));
    let layers_height =
        (layer_count.clamp(1, 8) as u16 + 2).min(panel.height.saturating_sub(2 + brush_height));
    let [parameters, brush, layers] = Split::vertical([
        Constraint::Min(0),
        Constraint::Length(brush_height),
        Constraint::Length(layers_height),
    ])
    .areas(panel);
    Layout {
        screen,
        preview_block,
        preview: Block::bordered().inner(preview_block),
        parameters,
        brush,
        layers,
        help,
        status,
    }
}

/// Default cell height relative to its width.
pub(crate) const CELL_ASPECT: f64 = 2.25;

/// Enlarged dots use the two halves of a terminal cell.
pub(crate) fn terminal_units(aspect: f64) -> viewport::DisplayUnits {
    viewport::DisplayUnits {
        aspect,
        native_dots: (1, 2),
    }
}

/// Converts terminal cell bounds to display coordinates.
pub(crate) fn area(r: Rect) -> viewport::Area {
    viewport::Area::new(r.x, r.y, r.width, r.height)
}

/// Converts projected display coordinates back to terminal cells.
pub(crate) fn rect(r: viewport::Area) -> Rect {
    Rect::new(r.x, r.y, r.width, r.height)
}

/// Drawing state that lives across frames, so draw can update caches while App
/// stays borrowed immutably. Holds terminal graphics and RGB overview caches.
#[derive(Default)]
pub struct Renderer {
    cell_aspect: Option<f64>,
    /// Glyphs used for sampled previews.
    pub(crate) glyphs: cells::Glyphs,
    /// Requested maximum inset size.
    pub(crate) minimap_inner: Option<ratatui::layout::Size>,
    lists: Lists,
    fields: TextFields,
    help_scroll: u16,
    graphics: Option<Graphics>,
    overviews: cells::OverviewCaches,
}

impl Renderer {
    /// Drawn parameter row for terminal interaction tests.
    #[cfg(test)]
    pub(crate) fn panel_anchor(&self, app: &App, area: Rect) -> Option<Rect> {
        self.lists.panel_anchor(app, area)
    }
    /// First visible layer in terminal interaction tests.
    #[cfg(test)]
    pub(crate) fn layer_offset(&self) -> usize {
        self.lists.layers.view.offset()
    }

    /// Pass None to draw every view with cell glyphs.
    pub fn new(graphics: Option<Graphics>) -> Self {
        Self {
            cell_aspect: graphics.as_ref().and_then(Graphics::cell_aspect),
            graphics,
            ..Self::default()
        }
    }

    /// Measures the available preview and inset in terminal cells.
    pub(crate) fn preview_surface(&self, app: &App, area: Rect) -> viewport::PreviewSurface {
        self.surface(area, self.image_mode(app))
    }

    fn image_mode(&self, app: &App) -> bool {
        self.graphics.is_some()
            && !app.overlay_open()
            && !app.brush.active
            && app.view.mode == View::Original
            && app.view.viewport.zoom == viewport::Zoom::Fit
    }

    /// Describes sampling and the space available for a minimap.
    pub(super) fn surface(&self, area: Rect, image: bool) -> viewport::PreviewSurface {
        let aspect = self.cell_aspect.unwrap_or(CELL_ASPECT);
        let minimap = (!image).then(|| {
            self.minimap_inner.unwrap_or_else(|| {
                let frame = Rect::new(0, 0, (area.width / 3).min(18), (area.height / 3).min(10));
                Block::bordered().inner(frame).as_size()
            })
        });
        viewport::PreviewSurface {
            area: crate::ui::area(area),
            units: terminal_units(aspect),
            border: 1,
            minimap: minimap.map(|size| (size.width, size.height)),
            wheel_step: 6,
            key_step: 1,
            life_samples: self.glyphs.subcells(),
        }
    }
}

/// What the preview draw showed, for the status line.
enum PreviewReport {
    /// Cell glyphs, approximate when a sampled cell used more than two palette colors.
    Glyphs { approximate: bool },
    /// A native terminal image and the last error its protocol reported.
    Image {
        protocol: &'static str,
        error: Option<String>,
    },
}

impl Default for PreviewReport {
    fn default() -> Self {
        Self::Glyphs { approximate: false }
    }
}

/// Writes a minimap record for RTHID_DEBUG_LOG. After a header line, each minimap
/// cell is logged as drawn next to the same cell of an undimmed overview.
///
/// Only the header is written when no minimap is shown.
pub fn log_minimap(
    glyphs: cells::Glyphs,
    app: &App,
    log: &mut impl std::io::Write,
    frame: &ratatui::CompletedFrame<'_>,
    geometry: &viewport::PreviewGeometry,
) -> std::io::Result<()> {
    let (w, h) = geometry.grid;
    writeln!(
        log,
        "[minimap] frame={} grid={w}x{h} view={:?} area={:?}",
        frame.count,
        app.view.viewport,
        crate::ui::rect(geometry.area)
    )?;
    if let Some(viewport::Minimap {
        frame: inset,
        map,
        viewport,
    }) = geometry.minimap
        && let Some(pixels) = app.inset()
    {
        let mut overview = Buffer::empty(crate::ui::rect(geometry.area));
        cells::render_minimap(
            pixels,
            glyphs,
            geometry,
            &mut overview,
            &mut cells::OverviewCache::default(),
        );
        writeln!(
            log,
            "inset={:?} map={:?} viewport={:?}",
            crate::ui::rect(inset),
            crate::ui::rect(map),
            crate::ui::rect(viewport)
        )?;
        for pos in crate::ui::rect(inset).positions() {
            writeln!(
                log,
                "{},{} displayed={:?} overview={:?}",
                pos.x, pos.y, frame.buffer[pos], overview[pos]
            )?;
        }
    }
    log.flush()
}

fn brush_group(app: &App) -> (Line<'_>, Vec<Line<'_>>) {
    let changed = BrushRow::ALL
        .into_iter()
        .filter(|row| row.changed(app.brush.controls))
        .count();
    let title = if changed > 0 {
        Line::from(vec![
            Span::raw("Brush"),
            Span::styled(
                format!("  {changed} changed"),
                Style::default().fg(Color::DarkGray),
            ),
        ])
    } else {
        Line::raw("Brush")
    };
    let items = BrushRow::ALL
        .into_iter()
        .map(|row| Line::raw(row.label(app.brush.controls)))
        .collect();
    (title, items)
}

impl Layout {
    /// Resolves preview overlays before the preview body and control panels.
    pub(crate) fn region_at(
        &self,
        position: Position,
        geometry: &viewport::PreviewGeometry,
    ) -> Option<Region> {
        if let Some(region) = geometry.region_at(position.into()) {
            Some(region)
        } else if self.parameters.contains(position) {
            Some(Region::Parameters)
        } else if self.brush.contains(position) {
            Some(Region::Brush)
        } else if self.layers.contains(position) {
            // The visibility mark follows the panel border and ListView's two column prefix.
            Some(if position.x - self.layers.x == 3 {
                Region::LayerVisibility
            } else {
                Region::Layers
            })
        } else {
            None
        }
    }
}

fn layer_group(app: &App) -> (Line<'_>, Vec<Line<'_>>) {
    let doc = &app.document;
    let dim = Style::default().fg(Color::DarkGray);
    let title = Line::from(vec![
        Span::raw("Layers"),
        Span::styled(format!("  {}", doc.layers().len()), dim),
    ]);
    let items = doc
        .layers()
        .iter()
        .enumerate()
        .rev()
        .map(|(index, layer)| {
            let line = Line::raw(format!(
                "{} {}{}",
                if layer.visible { "●" } else { "○" },
                layer.name,
                if doc.target() == Some(index) {
                    " *"
                } else {
                    ""
                }
            ));
            if layer.visible { line } else { line.style(dim) }
        })
        .collect();
    (title, items)
}

/// Draws using a shared App borrow and retains the panel scroll offset.
/// Expects App::sync to have run for this layout.
pub fn draw(frame: &mut Frame, app: &App, layout: &Layout, renderer: &mut Renderer) {
    let focus_style =
        |focused| Style::default().fg(if focused { Color::Cyan } else { Color::Reset });
    let block = Block::bordered()
        .title(if app.brush.active {
            format!("rthid · Brush: {}", app.brush.controls.mode.name())
        } else {
            "rthid".into()
        })
        .border_style(focus_style(app.focus == Focus::Preview));
    let geometry = app.geometry(renderer.preview_surface(app, layout.preview));
    let report = draw_preview(frame, app, &geometry, renderer);
    frame.render_widget(block, layout.preview_block);
    let mut first = 0;
    let groups = GROUPS.iter().enumerate().map(|(group, &(title, len))| {
        let settings = &Setting::ALL[first..first + len];
        first += len;
        let items = settings.iter().map(|&setting| {
            let label = Line::raw(setting.label(&app.settings, &app.library.palettes));
            if setting.is_active(&app.settings) {
                label
            } else {
                label.style(Style::default().fg(Color::DarkGray))
            }
        });
        let changed = settings
            .iter()
            .filter(|&&setting| app.settings.is_changed(setting, &app.library.palettes));
        let title = if app.panel.is_collapsed(group)
            && let changed @ 1.. = changed.count()
        {
            Line::from(vec![
                Span::raw(title),
                Span::styled(
                    format!("  {changed} changed"),
                    Style::default().fg(Color::DarkGray),
                ),
            ])
        } else {
            Line::raw(title)
        };
        (title, items, app.panel.is_collapsed(group))
    });
    let block = Block::bordered()
        .title("Parameters")
        .border_style(focus_style(app.focus == Focus::Parameters));
    let highlight = Style::default().fg(Color::Black).bg(Color::Cyan);
    rthid_widgets::render_outline(
        renderer.lists.panel.prepare(&app.panel.cursor),
        app.panel.cursor.index(),
        groups,
        ListRender {
            block: Some(block),
            highlight,
            area: layout.parameters,
            buf: frame.buffer_mut(),
        },
    );
    for (cache, picker, (title, rows), area, focus) in [
        (
            &renderer.lists.brush,
            &app.brush.cursor,
            brush_group(app),
            layout.brush,
            Focus::Brush,
        ),
        (
            &renderer.lists.layers,
            &app.layers,
            layer_group(app),
            layout.layers,
            Focus::Layers,
        ),
    ] {
        cache.prepare(picker).render(
            picker.index(),
            rows,
            ListRender {
                block: Some(
                    Block::bordered()
                        .title(title)
                        .border_style(focus_style(app.focus == focus)),
                ),
                highlight,
                area,
                buf: frame.buffer_mut(),
            },
        );
    }
    frame.render_widget(
        Paragraph::new(hint_line(
            &hints(renderer.help_scroll, app, &geometry),
            more_hint(app),
            layout.help.width,
        )),
        layout.help,
    );
    frame.render_widget(
        Paragraph::new(status(renderer.glyphs, app, &geometry, report)),
        layout.status,
    );
    if app.keys.is_some() {
        draw_key_help(frame, app, layout, renderer.help_scroll);
    } else if app.modal.is_some() {
        renderer.fields.sync(app);
        draw_modal(frame, app, layout, renderer);
    }
}

fn key_help(app: &App) -> (KeyHelp<'static>, KeyHelp<'static>) {
    let (left, right) = if app.keys.as_ref().is_some_and(|keys| keys.all) {
        (KEY_HELP_LEFT, KEY_HELP_RIGHT)
    } else {
        let (_, _, sections) = KEY_HELP_REGIONS
            .iter()
            .find(|row| row.0 == app.focus)
            .unwrap();
        (*sections, KEY_HELP_GLOBAL)
    };
    (KeyHelp { sections: left }, KeyHelp { sections: right })
}

fn key_help_dialog(app: &App) -> Dialog<'static> {
    Dialog {
        title: if app.keys.as_ref().is_some_and(|keys| keys.all) {
            "Keys · All"
        } else {
            KEY_HELP_REGIONS
                .iter()
                .find(|row| row.0 == app.focus)
                .unwrap()
                .1
        },
        min_width: 28,
    }
}

const KEY_HELP_GAP: u16 = 2;
fn key_help_area(app: &App, layout: &Layout) -> Rect {
    let help = key_help(app);
    let (left, right) = (help.0.size(), help.1.size());
    let body = Rect {
        height: layout.help.y.saturating_sub(layout.screen.y),
        ..layout.screen
    };
    key_help_dialog(app).area(
        layout.preview,
        body,
        (
            left.0.saturating_add(KEY_HELP_GAP).saturating_add(right.0),
            left.1.max(right.1),
        ),
    )
}

impl Renderer {
    /// Dispatches a cell hit using the last displayed list positions.
    pub(crate) fn pointer(
        &self,
        app: &mut App,
        mouse: crate::input::Pointer,
        geometry: &viewport::PreviewGeometry,
        layout: &Layout,
    ) -> bool {
        self.lists.pointer(app, mouse, geometry, layout)
    }

    /// Applies a paste to the current editor before handling a dropped image.
    pub(crate) fn paste(&mut self, app: &mut App, text: &str) -> bool {
        let edited = app
            .text_field()
            .map(|field| self.fields.pasted(field, text));
        app.paste(text, edited)
    }
    /// Dispatches a key to the active field and its enclosing dialog.
    pub(crate) fn handle_key(
        &mut self,
        app: &mut App,
        key: crate::input::Key,
        geometry: &viewport::PreviewGeometry,
    ) -> bool {
        use crate::input::KeyCode;
        if app.keys.is_none() && self.fields.key(app, key) {
            return true;
        }
        if app.keys.is_none() {
            self.help_scroll = 0;
        } else if key.kind != crate::input::KeyKind::Release {
            let max = key_help_scroll_max(app, geometry.area.height);
            self.help_scroll = self.help_scroll.min(max);
            if !(key.modifiers.control || key.modifiers.alt) {
                self.help_scroll = match key.code {
                    KeyCode::Char('?') => 0,
                    KeyCode::Up | KeyCode::Char('k') => self.help_scroll.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.help_scroll.saturating_add(1).min(max)
                    }
                    _ => self.help_scroll,
                };
            }
        }
        let redraw = app.handle_key(key, geometry);
        self.fields.sync(app);
        redraw
    }
}

/// Maximum key reference offset for the available content height.
fn key_help_scroll_max(app: &App, height: u16) -> u16 {
    let (left, right) = key_help(app);
    left.size().1.max(right.size().1).saturating_sub(height)
}

fn draw_key_help(frame: &mut Frame, app: &App, layout: &Layout, scroll: u16) {
    let (left, right) = key_help(app);
    let area = key_help_area(app, layout);
    let inner = key_help_dialog(app).render(area, frame.buffer_mut());
    let content = inner.inner(Margin::new(1, 0));
    let height = left.size().1.max(right.size().1);
    let max = key_help_scroll_max(app, content.height);
    let offset = scroll.min(max);
    let mut buffer = Buffer::empty(Rect::new(0, 0, content.width, height));
    left.render(buffer.area, &mut buffer);
    let right_offset = left.size().0.saturating_add(KEY_HELP_GAP);
    if content.width > right_offset {
        right.render(
            Rect::new(right_offset, 0, content.width - right_offset, height),
            &mut buffer,
        );
    }
    for y in 0..content.height {
        for x in 0..content.width {
            frame.buffer_mut()[(content.x + x, content.y + y)] = buffer[(x, y + offset)].clone();
        }
    }
    for (visible, y, label) in [
        (offset > 0, area.y, "↑ more"),
        (offset < max, area.bottom().saturating_sub(1), "↓ more"),
    ] {
        if visible && area.width >= 8 && area.height > 0 {
            frame.buffer_mut().set_string(
                area.right() - 8,
                y,
                label,
                Style::default().fg(Color::DarkGray),
            );
        }
    }
}

struct ModalContent<'a> {
    title: &'a str,
    rows: Vec<Line<'static>>,
    picker: Option<&'a Selection>,
}

struct Editing<'a> {
    input: &'a TextInput,
    prefix: String,
    invalid: bool,
    swatch: Option<[u8; 3]>,
}

fn draw_modal(frame: &mut Frame, app: &App, screen_layout: &Layout, renderer: &mut Renderer) {
    let modal = app.modal.as_ref().unwrap();
    let anchor = if matches!(modal, Modal::Dropdown(_)) {
        renderer
            .lists
            .panel_anchor(app, screen_layout.parameters)
            .unwrap_or(screen_layout.parameters)
    } else {
        screen_layout.preview
    };
    let layout = modal_layout(
        modal,
        anchor,
        screen_layout.screen,
        &app.modal_ctx(),
        &renderer.lists.modal.view,
    );
    let mut editing = None;
    let ModalContent {
        title,
        rows,
        picker,
    } = match modal {
        Modal::Dropdown(dropdown) => ModalContent {
            title: dropdown.setting.list_title().unwrap(),
            rows: dropdown_rows(dropdown),
            picker: Some(&dropdown.cursor),
        },
        Modal::Confirm { question, .. }
        | Modal::Presets {
            confirm: Some((question, _)),
            ..
        }
        | Modal::Templates {
            confirm: Some((question, _)),
            ..
        } => ModalContent {
            title: question.message(),
            rows: confirm_lines(question),
            picker: None,
        },
        Modal::OpenFile(picker) => {
            let rows: Vec<_> = picker
                .entries
                .iter()
                .enumerate()
                .map(|(index, entry)| {
                    Line::raw(format!(
                        "{}{}",
                        entry.name,
                        if picker.sessions[index] {
                            " [session]"
                        } else if entry.dir {
                            "/"
                        } else {
                            ""
                        }
                    ))
                })
                .collect();
            Dialog {
                title: if picker.export.is_some() {
                    "Export"
                } else {
                    "Open image"
                },
                min_width: 28,
            }
            .render(layout.dialog, frame.buffer_mut());
            let field = layout.field.unwrap();
            let entries = layout.list.unwrap();
            let mut cursor = if picker.export.is_none() || picker.typed {
                renderer
                    .fields
                    .primary()
                    .render("", Style::default(), field, frame.buffer_mut())
            } else {
                None
            };
            if let Some(export) = &picker.export {
                if let Some(path) = picker.export_placeholder(export) {
                    frame.render_widget(Paragraph::new(path.display().to_string()), field);
                }
                let options = Rect {
                    y: field.y.saturating_add(1),
                    height: field.height.saturating_sub(1),
                    ..field
                };
                let label = match export.format {
                    crate::Format::Png => "PNG composite",
                    crate::Format::Zip => "ZIP separations",
                    crate::Format::Svg => "SVG mass study",
                };
                if export.format == crate::Format::Svg {
                    frame.render_widget(Paragraph::new(label), options);
                } else {
                    let prefix = format!("{label}   DPI: ");
                    let dpi_cursor = renderer.fields.dpi().render(
                        &prefix,
                        Style::default(),
                        options,
                        frame.buffer_mut(),
                    );
                    if export.editing_dpi {
                        cursor = dpi_cursor;
                    } else if export.dpi.is_empty() {
                        frame.render_widget(Paragraph::new(format!("{prefix}preview")), options);
                    }
                }
            }
            if let Some(cursor) = cursor {
                frame.set_cursor_position(cursor);
            }
            renderer.lists.modal.prepare(&picker.cursor).render(
                picker.cursor.index(),
                rows,
                ListRender {
                    highlight: Style::default().bg(Color::DarkGray),
                    ..ListRender::new(entries, frame.buffer_mut())
                },
            );
            return;
        }
        Modal::Templates {
            cursor: list,
            prompt,
            confirm,
        } => {
            let title = confirm
                .as_ref()
                .map(|(question, _)| question.message())
                .unwrap_or(if prompt.is_some() {
                    "Save template"
                } else {
                    "Templates"
                });
            if let Some(input) = prompt {
                editing = Some(Editing {
                    input: renderer.fields.primary(),
                    prefix: "Name: ".to_owned(),
                    invalid: false,
                    swatch: None,
                });
                ModalContent {
                    title,
                    rows: vec![Line::raw(format!("Name: {input}"))],
                    picker: None,
                }
            } else {
                let rows = template_rows(&app.modal_ctx());
                ModalContent {
                    title,
                    rows,
                    picker: Some(list),
                }
            }
        }
        Modal::Presets {
            cursor: list,
            confirm,
        } => {
            let rows = preset_rows(&app.modal_ctx());
            ModalContent {
                title: confirm
                    .as_ref()
                    .map_or("Presets", |(question, _)| question.message()),
                rows,
                picker: Some(list),
            }
        }
        Modal::Editor(editor) => {
            if editor.input.is_some()
                && let Some(row) = editor.selected_row()
            {
                editing = Some(Editing {
                    input: renderer.fields.primary(),
                    prefix: editor_prefix(row),
                    invalid: editor.invalid_hex(),
                    swatch: editor.swatch_rgb(row),
                });
            }
            ModalContent {
                title: "Preset editor",
                rows: editor_rows(editor),
                picker: Some(&editor.cursor),
            }
        }
    };
    let dialog = Dialog {
        title,
        min_width: 28,
    };
    dialog.render(layout.dialog, frame.buffer_mut());
    let highlight = Style::default().bg(Color::DarkGray);
    if let Some(picker) = picker {
        renderer.lists.modal.prepare(picker).render(
            picker.index(),
            rows,
            ListRender {
                highlight,
                ..ListRender::new(layout.list.unwrap(), frame.buffer_mut())
            },
        );
    } else if editing.is_none() {
        frame.render_widget(Paragraph::new(rows), Block::bordered().inner(layout.dialog));
    }
    if let Some(Editing {
        input,
        prefix,
        invalid,
        swatch,
    }) = editing
        && let Some(text_area) = modal_layout(
            modal,
            screen_layout.preview,
            screen_layout.screen,
            &app.modal_ctx(),
            &renderer.lists.modal.view,
        )
        .field
    {
        frame.render_widget(Paragraph::new("").style(highlight), text_area);
        let style = highlight.fg(if invalid { Color::Red } else { Color::Reset });
        if let Some(cursor) = input.render(&prefix, style, text_area, frame.buffer_mut()) {
            frame.set_cursor_position(cursor);
        }
        let width = Line::raw(format!("{prefix}{}", input.text())).width();
        if let Some(rgb) = swatch
            && width + 4 <= usize::from(text_area.width)
        {
            frame.render_widget(
                Paragraph::new(swatch_span(rgb, highlight)),
                Rect::new(text_area.x + width as u16, text_area.y, 4, 1),
            );
        }
    }
}

// Chooses the nearest fixed xterm color to shorten Original preview output during dragging.
fn rgb_to_ansi256(rgb: [u8; 3]) -> u8 {
    let levels: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let cube = rgb.map(|v| match v {
        0..=47 => 0,
        48..=114 => 1,
        _ => 2 + (v - 115) / 40,
    });
    let sum: i32 = rgb.into_iter().map(i32::from).sum();
    let gray = ((sum - 24 + 15) / 30).clamp(0, 23) as u8;
    let mut cube_distance = 0;
    let mut gray_distance = 0;
    for channel in 0..3 {
        cube_distance +=
            (i32::from(rgb[channel]) - i32::from(levels[usize::from(cube[channel])])).pow(2);
        gray_distance += (i32::from(rgb[channel]) - i32::from(8 + 10 * gray)).pow(2);
    }
    if gray_distance < cube_distance {
        232 + gray
    } else {
        16 + 36 * cube[0] + 6 * cube[1] + cube[2]
    }
}

// Uses terminal graphics only for Original at Fit with the brush off.
fn draw_preview(
    frame: &mut Frame,
    app: &App,
    geometry: &viewport::PreviewGeometry,
    renderer: &mut Renderer,
) -> PreviewReport {
    let Some(pixels) = app.displayed() else {
        if let Some(graphics) = &mut renderer.graphics {
            graphics.hide(frame.buffer_mut());
        }
        draw_no_image(frame, crate::ui::rect(geometry.area));
        return PreviewReport::default();
    };
    let image_mode = renderer.image_mode(app) && !geometry.area.is_empty();
    match (&mut renderer.graphics, image_mode) {
        (Some(graphics), true) => show_image(frame.buffer_mut(), app, geometry, graphics),
        (graphics, _) => {
            let buffer = frame.buffer_mut();
            let approximate = draw_glyphs(
                renderer.glyphs,
                buffer,
                app,
                pixels,
                geometry,
                &mut renderer.overviews,
            );
            if let Some(graphics) = graphics {
                graphics.hide(buffer);
            }
            PreviewReport::Glyphs { approximate }
        }
    }
}

fn draw_no_image(frame: &mut Frame, area: Rect) {
    let hint = area.centered(Constraint::Percentage(100), Constraint::Length(2));
    frame.render_widget(
        Paragraph::new("No image\no: open file | drop an image file here").centered(),
        hint,
    );
}

fn show_image(
    buffer: &mut Buffer,
    app: &App,
    geometry: &viewport::PreviewGeometry,
    graphics: &mut Graphics,
) -> PreviewReport {
    graphics.show(
        buffer,
        app.grid_cache.grid_version(),
        crate::ui::rect(geometry.target),
        app.grid_cache.grid().expect("processed grid"),
    );
    PreviewReport::Image {
        protocol: graphics.name(),
        error: graphics.error().map(str::to_owned),
    }
}

/// Paints the main view (or the Life board over it) and the minimap with cell glyphs.
/// Returns whether sampled cells were approximated.
fn draw_glyphs(
    glyphs: cells::Glyphs,
    buffer: &mut Buffer,
    app: &App,
    pixels: Pixels<'_>,
    geometry: &viewport::PreviewGeometry,
    caches: &mut cells::OverviewCaches,
) -> bool {
    let inset = geometry.minimap.and_then(|_| app.inset()).unwrap_or(pixels);
    let palette = app.settings.palette.colors();
    let approximate = match app.life_board() {
        Some((indices, board)) => {
            let board_pixels = Pixels::Indexed { indices, palette };
            let approximate = cells::render(board_pixels, inset, glyphs, board, buffer, caches);
            // The board geometry has no minimap, so the dither minimap is drawn after it.
            cells::draw_minimap(inset, glyphs, geometry, buffer, &mut caches.inset);
            approximate
        }
        None => cells::render(pixels, inset, glyphs, geometry, buffer, caches),
    };
    let rgb = matches!(pixels, Pixels::Rgb { .. } | Pixels::Blurred { .. });
    if app.dragging() && rgb {
        index_colors_outside_minimap(buffer, geometry);
    }
    approximate
}

/// Maps true colors to the 256-color palette while dragging, leaving the minimap as drawn.
fn index_colors_outside_minimap(buffer: &mut Buffer, geometry: &viewport::PreviewGeometry) {
    let outside = |&pos: &Position| {
        !geometry
            .minimap
            .is_some_and(|map| map.frame.contains(pos.into()))
    };
    cells::map_rgb_colors(
        buffer,
        crate::ui::rect(geometry.target).positions().filter(outside),
        |rgb| Color::Indexed(rgb_to_ansi256(rgb)),
    );
}

/// Notices replace the status line, then a graphics error replaces the fields.
/// The modified marker leads so narrow terminals keep it.
fn status(
    glyphs: cells::Glyphs,
    app: &App,
    geometry: &viewport::PreviewGeometry,
    report: PreviewReport,
) -> String {
    if let Some(message) = app.notice() {
        return message.to_owned();
    }
    let Some(placement) = app.grid_cache.placement(&app.settings) else {
        return "No image".into();
    };
    let text = match report {
        PreviewReport::Image {
            error: Some(error), ..
        } => format!("Graphics: {error}"),
        report => status_fields(glyphs, app, geometry, placement.aw == 0, &report).join(" | "),
    };
    if app.modified() {
        format!("modified | {text}")
    } else {
        text
    }
}

/// Print fields lead so an 80 column terminal clips navigation, not them.
fn status_fields(
    glyphs: cells::Glyphs,
    app: &App,
    geometry: &viewport::PreviewGeometry,
    no_image_area: bool,
    report: &PreviewReport,
) -> Vec<String> {
    let settings = &app.settings;
    let (gw, gh) = geometry.grid;
    [
        Some(card_field(app)),
        Some(format!(
            "Dots {gw}x{gh} @{:.2}mm",
            f64::from(settings.dot) / 100.0
        )),
        Some(format!(
            "Rot {}°{}",
            settings.rotation.degrees(),
            if settings.flip { " Flip" } else { "" }
        )),
        png_field(app),
        no_image_area.then(|| "no image area".into()),
        Some(match report {
            PreviewReport::Image { protocol, .. } => format!("Original ({protocol})"),
            PreviewReport::Glyphs { .. } => app.view.mode.name().into(),
        }),
        Some(zoom_field(glyphs, app, geometry, report)),
        app.brush.active.then(|| brush_field(app)),
        app.mass_inset_shown(geometry).then(|| "map Mass".into()),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn card_field(app: &App) -> String {
    let settings = &app.settings;
    let dimensions = settings
        .dimensions(app.source_size())
        .expect("valid placement");
    let (w, h) = dimensions.card_mm;
    let bleed = if settings.bleed > 0 && settings.card.size_mm.is_some() {
        format!("+{}", settings.bleed)
    } else {
        String::new()
    };
    format!("Card {w}x{h}{bleed}mm")
}

fn png_field(app: &App) -> Option<String> {
    let dpi = app.export_dpi()?;
    let (w, h) = print::png_size(&app.settings, app.source_size(), dpi).ok()?;
    Some(format!("PNG {w}x{h} @{dpi}dpi"))
}

/// Fit names its glyphs; other zooms give the scale and the inclusive, one based dot ranges.
fn zoom_field(
    glyphs: cells::Glyphs,
    app: &App,
    geometry: &viewport::PreviewGeometry,
    report: &PreviewReport,
) -> String {
    if geometry.zoom == viewport::Zoom::Fit {
        let half_block = app.view.mode == View::Dithered
            && app.settings.rgb_blur > 0
            && app.life_board().is_none();
        let glyphs = if half_block {
            "half block"
        } else {
            glyphs.name()
        };
        let approximate = matches!(report, PreviewReport::Glyphs { approximate: true });
        return format!(
            "Fit ({glyphs}){}",
            if approximate { " approximate" } else { "" }
        );
    }
    let scale = geometry
        .zoom
        .scale(geometry.grid, geometry.area, geometry.units);
    let percent = (scale * 100.0).round() as u32;
    match geometry.visible {
        (0, _) | (_, 0) => format!("{percent}% empty"),
        (w, h) => {
            let (x, y) = geometry.origin;
            format!("{percent}% x {}-{} y {}-{}", x + 1, x + w, y + 1, y + h)
        }
    }
}

fn brush_field(app: &App) -> String {
    let controls = &app.brush.controls;
    format!(
        "Brush {} {}px {}%",
        controls.mode.name(),
        controls.radius,
        controls.strength
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{Key, KeyCode, Modifiers, PointerButton, PointerKind};
    use crate::test_support::TestApp;
    use crate::{
        app::KeyOverlay,
        settings::{BUSINESS_CARD, Dither, Preset, Template},
        test_support::{click, drag, key, test_layout},
    };
    use image::RgbaImage;
    use ratatui::{
        Terminal, TerminalOptions, Viewport, backend::TestBackend, crossterm::style::Colored,
    };
    use std::io::{self, BufWriter, Write};

    fn status(
        app: &TestApp,
        geometry: &viewport::PreviewGeometry,
        report: PreviewReport,
    ) -> String {
        super::status(cells::Glyphs::default(), app, geometry, report)
    }

    #[test]
    fn fit_target_matches_terminal_centering() {
        for width in 0..9 {
            for height in 0..9 {
                let area = Rect::new(3, 5, width, height);
                for grid in [(0, 0), (1, 1), (12, 7), (3, 20)] {
                    let g = crate::test_support::geometry(
                        &viewport::Viewport::default(),
                        grid,
                        area,
                        CELL_ASPECT,
                    );
                    let target = crate::ui::rect(g.target);
                    assert_eq!(
                        target,
                        area.centered(
                            Constraint::Length(target.width),
                            Constraint::Length(target.height)
                        ),
                        "{area:?} {grid:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn g_starts_life_from_the_visible_dither_and_space_turns_it_off() {
        let mut app = TestApp::builtin(RgbaImage::from_pixel(4, 4, image::Rgba([255; 4])), None);
        let layer = app.document.test_add_layer("Burn".into());
        app.document
            .test_stroke(layer, 1, 1, -8 * rthid_app::document::STOP);
        app.settings.palette = crate::settings::Palette::custom(&["#000", "#fff"]);
        app.view.mode = View::Dithered;
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let mut renderer = Renderer::default();
        let (dither, ..) = draw_snapshot(&mut app, &mut terminal, &mut renderer);
        let preview = layout(terminal.size().unwrap(), 0).preview;
        let geometry = app.geometry(preview);
        app.handle_key(key(KeyCode::Char('G')), &geometry);
        let (seeded, .., running) = draw_snapshot(&mut app, &mut terminal, &mut renderer);
        assert!(running);
        assert_eq!(seeded, dither);
        let deadline = app.next_deadline().unwrap();
        assert!(app.tick(deadline, None));

        let space = key(KeyCode::Char(' '));
        app.handle_key(space, &geometry);
        app.sync(preview);
        app.handle_key(space, &geometry);
        app.sync(preview);
        assert!(app.life_board().is_none());
        assert!(app.next_deadline().is_none());
    }

    #[test]
    fn parameter_dropdowns_draw_at_the_selected_row_with_list_hints() {
        for (setting, choice) in [
            (Setting::Dither, "Floyd-Steinberg"),
            (Setting::Card, "Postcard 100x148"),
            (Setting::Mode, "color"),
        ] {
            let mut app = TestApp::builtin(RgbaImage::new(4, 4), None);
            let index = Setting::ALL
                .iter()
                .position(|item| *item == setting)
                .unwrap();
            app.panel.test_select(Row::Item(index), &GROUP_LENS);
            let mut terminal = Terminal::new(TestBackend::new(100, 45)).unwrap();
            let mut renderer = Renderer::default();
            let screen = layout(Rect::new(0, 0, 100, 45), 0);
            let text = draw_text(&mut terminal, &app, &mut renderer);
            assert!(text.contains("Enter: list"));
            let anchor = renderer
                .lists
                .panel_anchor(&app, screen.parameters)
                .unwrap();
            app.handle_key(key(KeyCode::Enter), &app.geometry(screen.preview));
            let modal = app.modal.as_ref().unwrap();
            let popup = modal_layout(
                modal,
                anchor,
                screen.screen,
                &app.modal_ctx(),
                &renderer.lists.modal.view,
            )
            .dialog;
            assert_eq!(popup.y, anchor.bottom());
            let text = draw_text(&mut terminal, &app, &mut renderer);
            let buffer = terminal.backend().buffer();
            let rows: Vec<String> = popup
                .rows()
                .map(|row| {
                    row.columns()
                        .map(|column| buffer[(column.x, row.y)].symbol())
                        .collect()
                })
                .collect();
            let top = &rows[0];
            assert!(top.starts_with('┌') && top.ends_with('┐'), "{top}");
            assert!(top.contains(setting.list_title().unwrap()), "{top}");
            assert!(
                rows.iter()
                    .any(|row| row.trim_matches(['│', ' ']).trim_start_matches("> ") == choice),
                "{choice}: {rows:?}"
            );
            assert!(text.contains("> "));
            if setting == Setting::Dither {
                for header in ["Diffusion", "Ordered", "Noise"] {
                    assert!(text.contains(header));
                }
            }
        }
    }

    #[test]
    fn brush_title_tracks_active_mode() {
        let mut app = TestApp::builtin(RgbaImage::new(16, 16), None);
        let mut terminal = Terminal::new(TestBackend::new(100, 40)).unwrap();
        let mut renderer = Renderer::default();
        let screen = test_layout(100, 40, 0);
        let geometry = app.geometry(screen.preview);
        app.brush.active = true;
        app.handle_key(
            Key::new(
                KeyCode::Char('B'),
                Modifiers {
                    shift: true,
                    ..Modifiers::NONE
                },
            ),
            &geometry,
        );
        assert!(draw_text(&mut terminal, &app, &mut renderer).contains("rthid · Brush: Burn"));
        app.brush.active = false;
        assert!(!draw_text(&mut terminal, &app, &mut renderer).contains("Brush: Burn"));
    }

    #[test]
    fn discard_choices_are_inside_the_dialog() {
        let mut app = TestApp::builtin(RgbaImage::new(16, 16), None);
        let mut terminal = Terminal::new(TestBackend::new(100, 40)).unwrap();
        let mut renderer = Renderer::default();
        let screen = test_layout(100, 40, 0);
        let geometry = app.geometry(screen.preview);
        app.document.test_add_layer("Layer 1".into());
        app.handle_key(key(KeyCode::Char('q')), &geometry);
        draw_text(&mut terminal, &app, &mut renderer);
        let area = modal_layout(
            app.modal.as_ref().unwrap(),
            screen.preview,
            screen.screen,
            &app.modal_ctx(),
            &renderer.lists.modal.view,
        )
        .dialog;
        let inner = Block::bordered().inner(area);
        let buffer = terminal.backend().buffer();
        let body: String = inner
            .rows()
            .flat_map(|row| {
                row.columns()
                    .map(move |cell| buffer[(cell.x, cell.y)].symbol())
            })
            .collect();
        assert!(body.contains("Edits since the last Ctrl+S will be lost."));
        assert!(body.contains("y  discard changes"));
        assert!(body.contains("Esc / any other key"));
        assert_eq!(
            modal_hints(app.modal.as_ref().unwrap(), &app.modal_ctx())[0],
            Hint::new("y", "discard changes")
        );
    }

    #[test]
    fn independent_blocks_keep_their_titles_and_only_focus_has_a_cyan_border() {
        let mut app = TestApp::builtin(RgbaImage::new(4, 4), None);
        for index in 0..12 {
            app.document.test_add_layer(format!("Layer {}", index + 1));
        }
        let mut terminal = Terminal::new(TestBackend::new(100, 40)).unwrap();
        let mut renderer = Renderer::default();
        let regions = test_layout(100, 40, 12);
        for focus in [
            Focus::Preview,
            Focus::Parameters,
            Focus::Brush,
            Focus::Layers,
        ] {
            app.focus = focus;
            let text = draw_text(&mut terminal, &app, &mut renderer);
            for title in ["Parameters", "Brush", "Layers  12"] {
                assert!(text.contains(title));
            }
            for (area, region) in [
                (regions.preview_block, Focus::Preview),
                (regions.parameters, Focus::Parameters),
                (regions.brush, Focus::Brush),
                (regions.layers, Focus::Layers),
            ] {
                assert_eq!(
                    terminal.backend().buffer()[(area.x, area.y)].fg,
                    if focus == region {
                        Color::Cyan
                    } else {
                        Color::Reset
                    }
                );
            }
        }
        app.layers.test_select(11);
        draw_text(&mut terminal, &app, &mut renderer);
        assert!(renderer.lists.layers.view.offset() > 0);
        let buffer = terminal.backend().buffer();
        let rows: Vec<String> = Block::bordered()
            .inner(regions.layers)
            .rows()
            .map(|row| {
                row.columns()
                    .map(|column| buffer[(column.x, row.y)].symbol())
                    .collect()
            })
            .collect();
        assert!(rows.iter().any(|row| row.trim_end().ends_with("Layer 1")));
        assert!(!rows.iter().any(|row| row.trim_end().ends_with("Layer 12")));
    }

    #[test]
    fn layer_visibility_hit_follows_the_rendered_mark() {
        let mut app = TestApp::builtin(RgbaImage::new(4, 4), None);
        app.document.test_add_layer("Ink".into());
        let layout = test_layout(100, 40, 1);
        let geometry = app.geometry(layout.preview);
        let mut terminal = Terminal::new(TestBackend::new(100, 40)).unwrap();
        draw_text(&mut terminal, &app, &mut Renderer::default());
        let row = Block::bordered().inner(layout.layers);
        let mark = row
            .positions()
            .find(|&p| terminal.backend().buffer()[p].symbol() == "●")
            .unwrap();
        assert_eq!(
            layout.region_at(mark, &geometry),
            Some(Region::LayerVisibility)
        );
        assert_eq!(
            layout.region_at((mark.x + 1, mark.y).into(), &geometry),
            Some(Region::Layers)
        );
    }

    #[test]
    fn brush_panel_changed_count_status_and_hints() {
        let mut app = TestApp::builtin(RgbaImage::new(120, 120), None);
        let (title, rows) = brush_group(&app);
        assert_eq!(title.to_string(), "Brush");
        assert_eq!(
            rows.iter().map(ToString::to_string).collect::<Vec<_>>(),
            ["Mode  Dodge", "Radius  16 px", "Strength  20%"]
        );
        app.focus = Focus::Brush;
        let geometry = app.geometry(test_layout(100, 40, 0).preview);
        assert_eq!(brush_group(&app).0.to_string(), "Brush");
        app.brush.controls.radius = 24;
        app.brush.controls.strength = 25;
        let (title, rows) = brush_group(&app);
        assert_eq!(title.to_string(), "Brush  2 changed");
        assert_eq!(title.spans[1].style.fg, Some(Color::DarkGray));
        // The brush list always shows all controls.
        assert_eq!(rows.len(), BrushRow::ALL.len());
        app.brush.active = true;
        assert!(status(&app, &geometry, PreviewReport::default()).contains("Brush Dodge 24px 25%"));
        let actual = hints(0, &app, &geometry);
        let position = |hint| {
            actual
                .iter()
                .position(|candidate| *candidate == hint)
                .unwrap()
        };
        assert!(position(BRUSH_TOGGLE) < position(BRUSH_MODE));
        assert!(position(BRUSH_MODE) < position(PAINT_DRAG));
        assert!(position(PAINT_DRAG) < position(Hint::new("n", "new layer")));
        app.brush.cursor.test_select(1);
        assert!(hints(0, &app, &geometry).contains(&Hint::new("d", "reset")));
        app.brush.active = false;
        assert!(!hints(0, &app, &geometry).contains(&PAINT_DRAG));
    }

    #[test]
    fn layer_block_renders_top_first_visibility_target_and_count() {
        let mut app = hint_fixture(HintState::Layer);
        app.document.test_set_visible(1, false);
        let (_, items) = layer_group(&app);
        assert_eq!(
            items.iter().map(ToString::to_string).collect::<Vec<_>>(),
            ["● Layer 3", "○ Layer 2 *", "● Layer 1"]
        );
        assert_eq!(items[1].style.fg, Some(Color::DarkGray));
        let mut terminal = Terminal::new(TestBackend::new(100, 40)).unwrap();
        let mut renderer = Renderer::default();
        let text = draw_text(&mut terminal, &app, &mut renderer);
        assert!(text.contains("● Layer 3"));
        assert!(text.contains("○ Layer 2 *"));
        app.focus = Focus::Layers;
        let (title, _) = layer_group(&app);
        assert_eq!(title.to_string(), "Layers  3");
        assert_eq!(title.spans[1].style.fg, Some(Color::DarkGray));
        let text = draw_text(&mut terminal, &app, &mut renderer);
        assert!(text.contains("Layers  3"));
        assert!(text.contains("Layer 2"));
    }

    #[test]
    fn layer_hints_follow_source_history_row_and_modal_state() {
        let mut app = hint_fixture(HintState::LayerRedo);
        let geometry = app.geometry(test_layout(100, 40, 0).preview);
        for focus in [
            Focus::Preview,
            Focus::Parameters,
            Focus::Brush,
            Focus::Layers,
        ] {
            app.focus = focus;
            let hints = hints(0, &app, &geometry);
            for expected in [Hint::new("n", "new layer"), UNDO_PAINT, REDO_PAINT] {
                assert!(hints.contains(&expected), "{expected:?}");
            }
            for expected in [TARGET_LAYER, SHOW_LAYER, DELETE_LAYER, MOVE_LAYER] {
                assert_eq!(hints.contains(&expected), focus == Focus::Layers);
            }
        }
        app.modal = Some(Modal::test_templates());
        assert!(!hints(0, &app, &geometry).contains(&Hint::new("n", "new layer")));
        let app = TestApp::empty();
        assert!(!hints(0, &app, &geometry).contains(&Hint::new("n", "new layer")));
    }

    #[test]
    fn rendered_hint_line_prioritizes_current_state_actions() {
        fn before(hints: &[Hint], first: &str, second: &str) {
            let position = |key| hints.iter().position(|hint| hint.key == key).unwrap();
            assert!(
                position(first) < position(second),
                "{first} should precede {second}"
            );
        }

        for state in [HintState::Brush, HintState::BrushOn, HintState::Layer] {
            let app = hint_fixture(state);
            let screen = layout(Rect::new(0, 0, 120, 40), app.document.layers().len());
            before(
                &hints(0, &app, &app.geometry(screen.preview)),
                "b",
                "Ctrl+Z",
            );
        }

        let hint_row = |app: &TestApp| {
            let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
            draw_text(&mut terminal, app, &mut Renderer::default());
            let screen = layout(terminal.size().unwrap(), app.document.layers().len());
            let buffer = terminal.backend().buffer();
            screen
                .help
                .columns()
                .map(|cell| buffer[(cell.x, screen.help.y)].symbol())
                .collect::<String>()
        };
        let mut layers = hint_fixture(HintState::Layer);
        layers.brush.active = true;
        let line = hint_row(&layers);
        assert!(line.contains("b: brush"), "120: {line}");

        let brush = hint_fixture(HintState::BrushOn);
        let line = hint_row(&brush);
        assert!(line.contains("b: brush"), "120: {line}");
    }

    #[test]
    fn layer_move_hint_requires_multiple_layers() {
        for (state, shown) in [
            (HintState::LayersEmpty, false),
            (HintState::LayerOne, false),
            (HintState::Layer, true),
        ] {
            let app = hint_fixture(state);
            let screen = test_layout(100, 40, app.document.layers().len());
            assert_eq!(
                hints(0, &app, &app.geometry(screen.preview)).contains(&ListView::MOVE),
                shown,
                "{state:?}"
            );
        }
    }

    #[test]
    fn ansi256_uses_nearest_cube_or_gray() {
        for (rgb, expected) in [
            ([0, 0, 0], 16),
            ([255, 255, 255], 231),
            ([255, 0, 0], 196),
            ([0, 255, 0], 46),
            ([0, 0, 255], 21),
            ([128, 128, 128], 244),
            ([95, 135, 175], 67),
            ([8, 8, 8], 232),
            ([238, 238, 238], 255),
        ] {
            assert_eq!(rgb_to_ansi256(rgb), expected, "{rgb:?}");
        }
    }

    fn draw_text(
        terminal: &mut Terminal<TestBackend>,
        app: &TestApp,
        renderer: &mut Renderer,
    ) -> String {
        terminal
            .draw(|frame| {
                draw(
                    frame,
                    app,
                    &layout(frame.area(), app.document.layers().len()),
                    renderer,
                )
            })
            .unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect()
    }

    #[derive(Clone, Copy, Debug)]
    enum HintState {
        EmptyPanel,
        EmptyPreview,
        FitPanel,
        Layer,
        LayerRedo,
        LayersEmpty,
        LayerOne,
        Brush,
        BrushOn,
        HiddenTarget,
        FitPreview,
        SmallFitPreview,
        DitheredPreview,
        OverflowPreview,
        Seed,
        SeedPreview,
        Header,
        CollapsedHeader,
        DiffusionSkip,
        InactiveRow,
        Keys,
        OpenFile,
        Presets,
        PresetsConfirm,
        TemplatesEmpty,
        Templates,
        TemplatesPrompt,
        TemplatesConfirm,
        EditorColor,
        EditorMode,
        EditorInput,
    }

    fn hint_fixture(state: HintState) -> TestApp {
        use crate::modal::Confirm;
        use crate::modal::{Editor, OnYes};

        let mut app = match state {
            HintState::EmptyPanel | HintState::EmptyPreview | HintState::OpenFile => {
                TestApp::empty()
            }
            HintState::SmallFitPreview => TestApp::builtin(RgbaImage::new(10, 10), None),
            _ => TestApp::builtin(RgbaImage::new(120, 120), None),
        };
        let add_templates = |app: &mut TestApp| {
            for (name, seed) in [("One", 1), ("Two", 2), ("Three", 3)] {
                let mut settings = app.settings.clone();
                settings.seed = seed;
                app.library
                    .templates
                    .test_upsert(Template::test_capture(name.into(), &settings))
                    .unwrap();
            }
        };
        let row = |setting| Setting::ALL.iter().position(|s| *s == setting).unwrap();
        match state {
            HintState::EmptyPanel => app
                .panel
                .test_select(Row::Item(row(Setting::Zoom)), &GROUP_LENS),
            HintState::EmptyPreview | HintState::FitPreview | HintState::SmallFitPreview => {
                app.focus = Focus::Preview
            }
            HintState::DitheredPreview => {
                app.focus = Focus::Preview;
                app.view.mode = View::Dithered;
            }
            HintState::Layer
            | HintState::LayerRedo
            | HintState::Brush
            | HintState::BrushOn
            | HintState::HiddenTarget => {
                for _ in 0..3 {
                    let name = format!("Layer {}", app.document.layers().len() + 1);
                    app.document.test_add_layer(name);
                }
                app.document.test_select(Some(1));
                app.document.test_stroke(1, 0, 0, 256);
                app.document.test_stroke(1, 0, 0, 256);
                if matches!(state, HintState::LayerRedo) {
                    app.document.test_undo(1);
                }
                app.focus = if matches!(state, HintState::Brush | HintState::BrushOn) {
                    app.brush.cursor.test_select(1);
                    Focus::Brush
                } else {
                    Focus::Layers
                };
                app.brush.active = matches!(state, HintState::BrushOn | HintState::HiddenTarget);
                if matches!(state, HintState::HiddenTarget) {
                    app.document.test_set_visible(1, false);
                }
                app.layers.test_select(1);
            }
            HintState::LayersEmpty => app.focus = Focus::Layers,
            HintState::LayerOne => {
                app.document.test_add_layer("Layer 1".into());
                app.focus = Focus::Layers;
                app.layers.test_select(0);
            }
            HintState::FitPanel => {
                app.panel
                    .test_select(Row::Item(row(Setting::Brightness)), &GROUP_LENS);
                app.settings.tone.brightness = 0.1;
            }
            HintState::OverflowPreview => {
                app.focus = Focus::Preview;
                app.view.viewport.zoom = viewport::Zoom::In(1);
            }
            HintState::Seed | HintState::SeedPreview => {
                app.panel
                    .test_select(Row::Item(row(Setting::Seed)), &GROUP_LENS);
                app.settings.dither = Dither::Noise;
                app.settings.seed = 7;
                app.focus = if matches!(state, HintState::SeedPreview) {
                    Focus::Preview
                } else {
                    Focus::Parameters
                };
            }
            HintState::Header | HintState::CollapsedHeader => {
                app.panel.test_select(Row::Header(1), &GROUP_LENS);
                if matches!(state, HintState::CollapsedHeader) {
                    let _ = app.panel.test_handle_key(key(KeyCode::Enter), &GROUP_LENS);
                }
            }
            HintState::DiffusionSkip => {
                app.panel
                    .test_select(Row::Item(row(Setting::Serpentine)), &GROUP_LENS);
            }
            HintState::InactiveRow => app
                .panel
                .test_select(Row::Item(row(Setting::Seed)), &GROUP_LENS),
            HintState::Keys => app.keys = Some(KeyOverlay::default()),
            HintState::OpenFile => {
                app.modal = Some(Modal::test_open_file("/images".into(), 1));
                app.test_set_listing(
                    "/images".into(),
                    (0..3)
                        .map(|i| rthid_io::dir::Entry {
                            file_name: format!("image{i}.png").into(),
                            name: format!("image{i}.png"),
                            dir: false,
                        })
                        .collect(),
                );
                if let Some(Modal::OpenFile(picker)) = &mut app.modal {
                    picker.cursor.test_select(1);
                    picker.input = "/images/abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz.png".into();
                }
            }
            HintState::Presets => {
                app.modal = Some(Modal::test_presets(&app.settings, &app.library.palettes));
                if let Some(Modal::Presets { cursor: list, .. }) = &mut app.modal {
                    list.test_select(2);
                }
            }
            HintState::PresetsConfirm => {
                app.modal = Some(Modal::Presets {
                    cursor: Selection::test_new(2),
                    confirm: Some((
                        Confirm::test_question("Delete preset?", "delete", None),
                        OnYes::RemovePreset("Warm".into()),
                    )),
                });
            }
            HintState::TemplatesEmpty => app.modal = Some(Modal::test_templates()),
            HintState::Templates => {
                add_templates(&mut app);
                app.modal = Some(Modal::Templates {
                    cursor: Selection::test_new(1),
                    prompt: None,
                    confirm: None,
                });
            }
            HintState::TemplatesPrompt => {
                app.modal = Some(Modal::Templates {
                    cursor: Selection::test_new(0),
                    prompt: Some("abcdefghijklmnopqrstuvwxyzabcdef".into()),
                    confirm: None,
                });
            }
            HintState::TemplatesConfirm => {
                add_templates(&mut app);
                app.modal = Some(Modal::Templates {
                    cursor: Selection::test_new(1),
                    prompt: Some("Two".into()),
                    confirm: Some((
                        Confirm::test_question("Overwrite template?", "overwrite", None),
                        OnYes::OverwriteTemplate("Two".into()),
                    )),
                });
            }
            HintState::EditorColor | HintState::EditorMode | HintState::EditorInput => {
                let mut editor = Editor::test_new(
                    &app.modal_ctx(),
                    Preset {
                        name: "Draft".into(),
                        colors: vec!["#000000".into(), "#888888".into(), "#ffffff".into()],
                        mode: None,
                        builtin: false,
                    },
                );
                editor.cursor.test_select(match state {
                    HintState::EditorMode => 4,
                    HintState::EditorInput => 0,
                    _ => 2,
                });
                if matches!(state, HintState::EditorInput) {
                    editor.input = Some("abcdefghijklmnopqrstuvwxyzabcdef".into());
                }
                app.modal = Some(Modal::Editor(Box::new(editor)));
            }
        }
        app
    }

    fn named_keys(text: &str) -> Vec<Key> {
        let key = |code| key(code);
        if text == "any other key" {
            return vec![key(KeyCode::Esc)];
        }
        if text.contains("drag") {
            return Vec::new();
        }
        text.split_whitespace()
            .flat_map(|group| group.split('/'))
            .flat_map(|token| match token {
                "Enter" => vec![key(KeyCode::Enter)],
                "Esc" => vec![key(KeyCode::Esc)],
                "Tab" => vec![key(KeyCode::Tab)],
                "BackTab" => vec![key(KeyCode::BackTab)],
                "Space" => vec![key(KeyCode::Char(' '))],
                "Up" => vec![key(KeyCode::Up)],
                "Down" => vec![key(KeyCode::Down)],
                "Left" => vec![key(KeyCode::Left)],
                "Right" => vec![key(KeyCode::Right)],
                "Home" => vec![key(KeyCode::Home)],
                "End" => vec![key(KeyCode::End)],
                "Ctrl+C" => vec![Key::new(KeyCode::Char('c'), Modifiers::CONTROL)],
                "Ctrl+Z" => vec![Key::new(KeyCode::Char('z'), Modifiers::CONTROL)],
                "Ctrl+Y" => vec![Key::new(KeyCode::Char('y'), Modifiers::CONTROL)],
                "Ctrl+S" => vec![Key::new(KeyCode::Char('s'), Modifiers::CONTROL)],
                "arrows" => [KeyCode::Up, KeyCode::Down, KeyCode::Left, KeyCode::Right]
                    .into_iter()
                    .map(key)
                    .collect(),
                token => token.chars().map(|c| key(KeyCode::Char(c))).collect(),
            })
            .collect()
    }

    const HINT_STATES: &[HintState] = &[
        HintState::EmptyPanel,
        HintState::EmptyPreview,
        HintState::FitPanel,
        HintState::Layer,
        HintState::LayerRedo,
        HintState::LayersEmpty,
        HintState::LayerOne,
        HintState::Brush,
        HintState::BrushOn,
        HintState::HiddenTarget,
        HintState::FitPreview,
        HintState::SmallFitPreview,
        HintState::DitheredPreview,
        HintState::OverflowPreview,
        HintState::Seed,
        HintState::SeedPreview,
        HintState::Header,
        HintState::CollapsedHeader,
        HintState::DiffusionSkip,
        HintState::InactiveRow,
        HintState::Keys,
        HintState::OpenFile,
        HintState::Presets,
        HintState::PresetsConfirm,
        HintState::TemplatesEmpty,
        HintState::Templates,
        HintState::TemplatesPrompt,
        HintState::TemplatesConfirm,
        HintState::EditorColor,
        HintState::EditorMode,
        HintState::EditorInput,
    ];

    fn state_hints(app: &TestApp, screen: &Layout) -> Vec<Hint> {
        let mut result = hints(0, app, &app.geometry(screen.preview));
        result.extend(more_hint(app));
        result
    }

    fn key_changes(state: HintState, key: Key) -> bool {
        let mut app = hint_fixture(state);
        let mut terminal = Terminal::new(TestBackend::new(80, 30)).unwrap();
        let mut renderer = Renderer::default();
        let screen = test_layout(80, 30, 0);
        app.sync(screen.preview);
        if matches!(state, HintState::OverflowPreview) {
            let geometry = app.geometry(screen.preview);
            app.view.viewport.x = (geometry.grid.0 - geometry.visible.0) / 2;
            app.view.viewport.y = (geometry.grid.1 - geometry.visible.1) / 2;
        }
        if matches!(key.code, KeyCode::Right | KeyCode::End) && app.text_field().is_some() {
            renderer.fields.key(
                &mut app,
                crate::test_support::key(if key.code == KeyCode::Right {
                    KeyCode::Left
                } else {
                    KeyCode::Home
                }),
            );
        }
        app.record_saved();
        let before = draw_snapshot(&mut app, &mut terminal, &mut renderer);
        let geometry = app.geometry(screen.preview);
        renderer.handle_key(&mut app, key, &geometry);
        app.record_saved();
        before != draw_snapshot(&mut app, &mut terminal, &mut renderer)
    }

    fn draw_snapshot(
        app: &mut TestApp,
        terminal: &mut Terminal<TestBackend>,
        renderer: &mut Renderer,
    ) -> (Buffer, bool, bool, bool) {
        let screen = layout(terminal.size().unwrap(), app.document.layers().len());
        app.sync(screen.preview);
        terminal
            .draw(|frame| draw(frame, app, &screen, renderer))
            .unwrap();
        // Controls can change while their status and hints are clipped.
        (
            terminal.backend().buffer().clone(),
            app.quit,
            app.brush.active,
            app.life_board().is_some(),
        )
    }

    #[test]
    fn every_advertised_key_changes_the_representative_state() {
        for &state in HINT_STATES {
            let mut source = hint_fixture(state);
            let screen = test_layout(80, 30, 0);
            source.sync(screen.preview);
            let state_hints = state_hints(&source, &screen);
            for hint in state_hints {
                for key in named_keys(hint.key) {
                    if matches!(state, HintState::EditorMode)
                        && matches!(key.code, KeyCode::Down | KeyCode::Char('j'))
                    {
                        continue;
                    }
                    assert!(key_changes(state, key), "{state:?}: {} ({key:?})", hint.key);
                }
            }
        }
    }

    #[test]
    fn export_is_advertised_in_help_and_each_main_focus() {
        let export = Hint::new("E", "export");
        assert!(GENERAL_KEYS.1.contains(&export));
        for focus in [
            Focus::Preview,
            Focus::Parameters,
            Focus::Brush,
            Focus::Layers,
        ] {
            let mut app = TestApp::builtin(image::RgbaImage::new(4, 4), None);
            app.focus = focus;
            assert!(
                hints(0, &app, &app.geometry(test_layout(80, 30, 0).preview)).contains(&export)
            );
        }
    }

    #[test]
    fn every_overlay_key_is_handled_in_a_representative_state() {
        for sections in [KEY_HELP_LEFT, KEY_HELP_RIGHT] {
            for &(section, section_hints) in sections {
                if section.starts_with("Mouse:") {
                    continue;
                }
                for hint in section_hints {
                    for key in named_keys(hint.key) {
                        assert!(
                            HINT_STATES.iter().copied().any(|state| {
                                hint_fixture(state).modal.is_none() && key_changes(state, key)
                            }),
                            "{section}: {} ({key:?})",
                            hint.key
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn changed_keys_are_advertised_outside_dialogs() {
        let keys = ('!'..='~')
            .map(|c| key(KeyCode::Char(c)))
            .chain(named_keys("Space Enter Esc Tab arrows"));
        for &state in HINT_STATES {
            let mut app = hint_fixture(state);
            if app.modal.is_some() {
                continue;
            }
            let screen = test_layout(80, 30, 0);
            app.sync(screen.preview);
            let advertised: Vec<_> = state_hints(&app, &screen)
                .iter()
                .flat_map(|hint| named_keys(hint.key))
                .collect();
            for key in keys.clone() {
                let allowed = match key.code {
                    KeyCode::Char('u') => {
                        !app.can_paint()
                            || !app
                                .document
                                .target()
                                .is_some_and(|index| app.document.can_undo(index))
                            || advertised.contains(&named_keys("Ctrl+Z")[0])
                    }
                    KeyCode::Char('U') => {
                        !app.can_paint()
                            || !app
                                .document
                                .target()
                                .is_some_and(|index| app.document.can_redo(index))
                            || advertised.contains(&named_keys("Ctrl+Y")[0])
                    }
                    KeyCode::Char('B') => !app.brush.active,
                    // = is the unshifted alias for the advertised + zoom binding.
                    KeyCode::Char('=') => true,
                    _ => false,
                };
                assert!(
                    !key_changes(state, key) || advertised.contains(&key) || allowed,
                    "{state:?}: changed without a hint: {key:?}"
                );
            }
        }
    }

    #[test]
    fn key_overlay_clips_on_a_tiny_screen_and_captures_input() {
        let mut app = hint_fixture(HintState::Keys);
        let mut renderer = Renderer::default();
        let mut terminal = Terminal::new(TestBackend::new(36, 6)).unwrap();
        let before = draw_text(&mut terminal, &app, &mut renderer);
        assert!(before.contains("Keys"));
        assert!(before.contains("Esc: close"));
        let geometry = app.geometry(layout(terminal.size().unwrap(), 0).preview);
        let view = app.view.mode;
        app.handle_key(key(KeyCode::Char(' ')), &geometry);
        assert_eq!(app.view.mode, view);
        assert_eq!(draw_text(&mut terminal, &app, &mut renderer), before);
        let screen_layout = test_layout(80, 30, 0);
        let screen = screen_layout.screen;
        let geometry = app.geometry(screen_layout.preview);
        app.focus = Focus::Preview;
        let selected = app.panel.selected(&GROUP_LENS);
        assert!(!click(
            &mut app,
            screen_layout.parameters.x + 2,
            screen_layout.parameters.y + 3,
            &geometry,
            screen
        ));
        assert_eq!(app.focus, Focus::Preview);
        assert_eq!(app.panel.selected(&GROUP_LENS), selected);
        assert!(app.keys.is_some());
        app.test_set_notice("notice".into());
        app.handle_key(key(KeyCode::Esc), &geometry);
        assert!(app.keys.is_none());
        assert!(app.notice().is_none());
    }

    fn key_overlay_rows(width: u16, height: u16) -> Vec<String> {
        let mut app = hint_fixture(HintState::Keys);
        app.keys.as_mut().unwrap().all = true;
        let mut renderer = Renderer::default();
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        draw_text(&mut terminal, &app, &mut renderer);
        let inner = Block::bordered().inner(key_help_area(
            &app,
            &layout(Rect::new(0, 0, width, height), 0),
        ));
        let buffer = terminal.backend().buffer();
        inner
            .rows()
            .map(|row| {
                row.columns()
                    .map(|column| buffer[(column.x, row.y)].symbol())
                    .collect()
            })
            .collect()
    }

    /// Returns the first section or `key  label` row the overlay does not show in full.
    fn key_overlay_missing(width: u16, height: u16) -> Option<String> {
        let rows = key_overlay_rows(width, height);
        let has = |key: &str, label: &str| {
            rows.iter().any(|row| {
                row.find(key)
                    .is_some_and(|start| row[start + key.len()..].contains(label))
            })
        };
        [KEY_HELP_LEFT, KEY_HELP_RIGHT]
            .into_iter()
            .flatten()
            .find_map(|&(section, hints)| {
                if !rows.iter().any(|row| row.contains(section)) {
                    return Some(section.to_string());
                }
                hints
                    .iter()
                    .find(|hint| !has(hint.key, hint.label))
                    .map(|hint| format!("{}  {}", hint.key, hint.label))
            })
    }

    #[test]
    fn key_overlay_fits_every_reference_row_at_71_by_36() {
        assert_eq!(key_overlay_missing(71, 36), None);
        assert!(key_overlay_missing(70, 36).is_some());
        assert!(key_overlay_missing(71, 35).is_some());
        assert_eq!(key_overlay_missing(80, 36), None);
        assert_eq!(key_overlay_missing(80, 37), None);
    }

    #[test]
    fn key_overlay_scroll_reaches_last_entry_in_all_view() {
        let mut app = hint_fixture(HintState::Keys);
        app.keys.as_mut().unwrap().all = true;
        let mut renderer = Renderer::default();
        let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
        let geometry = app.geometry(layout(Rect::new(0, 0, 120, 24), 0).preview);
        let before = draw_text(&mut terminal, &app, &mut renderer);
        assert!(before.contains("↓ more"));
        assert!(!before.contains("↑ more"));
        assert!(
            main_hints(renderer.help_scroll, &app, &geometry)
                .contains(&Hint::new("Down/j", "scroll down"))
        );
        assert!(
            !main_hints(renderer.help_scroll, &app, &geometry)
                .contains(&Hint::new("Up/k", "scroll up"))
        );
        for _ in 0..50 {
            renderer.handle_key(&mut app, key(KeyCode::Down), &geometry);
        }
        let after = draw_text(&mut terminal, &app, &mut renderer);
        assert!(after.contains("Mouse: dialogs"));
        assert!(after.contains(ListView::WHEEL.label));
        assert!(after.contains("↑ more"));
        assert!(!after.contains("↓ more"));
        assert!(
            !main_hints(renderer.help_scroll, &app, &geometry)
                .contains(&Hint::new("Down/j", "scroll down"))
        );
        assert!(
            main_hints(renderer.help_scroll, &app, &geometry)
                .contains(&Hint::new("Up/k", "scroll up"))
        );
        assert_eq!(
            renderer.help_scroll,
            key_help_scroll_max(&app, geometry.area.height)
        );
        renderer.handle_key(&mut app, key(KeyCode::Up), &geometry);
        assert_eq!(
            renderer.help_scroll,
            key_help_scroll_max(&app, geometry.area.height) - 1
        );
        for _ in 0..50 {
            renderer.handle_key(&mut app, key(KeyCode::Char('k')), &geometry);
        }
        assert_eq!(renderer.help_scroll, 0);
        renderer.handle_key(&mut app, key(KeyCode::Char('j')), &geometry);
        assert_eq!(renderer.help_scroll, 1);
        renderer.handle_key(&mut app, key(KeyCode::Char('?')), &geometry);
        renderer.handle_key(&mut app, key(KeyCode::Char('?')), &geometry);
        assert_eq!(renderer.help_scroll, 0);
        let large = app.geometry(layout(Rect::new(0, 0, 120, 70), 0).preview);
        assert_eq!(
            main_hints(renderer.help_scroll, &app, &large),
            vec![Hint::new("Esc", "close"), Hint::new("?", "this region")]
        );
    }

    #[test]
    fn key_overlay_selects_sections_and_titles_for_each_focus() {
        for (focus, title, expected) in [
            (
                Focus::Preview,
                "Keys · Preview",
                &["Preview", "Mouse: preview"][..],
            ),
            (
                Focus::Parameters,
                "Keys · Parameters",
                &["Parameters", "Mouse: panel"][..],
            ),
            (Focus::Brush, "Keys · Brush", &["Brush", "Mouse: brush"][..]),
            (
                Focus::Layers,
                "Keys · Layers",
                &["Layers", "Mouse: layers"][..],
            ),
        ] {
            let mut app = hint_fixture(HintState::Keys);
            app.focus = focus;
            let (left, right) = key_help(&app);
            assert_eq!(
                left.sections.iter().map(|s| s.0).collect::<Vec<_>>(),
                expected
            );
            assert_eq!(
                right.sections.iter().map(|s| s.0).collect::<Vec<_>>(),
                ["General", "Dithered", "Image", "Layer history"]
            );
            let keys: Vec<_> = right
                .sections
                .iter()
                .flat_map(|(_, hints)| hints.iter().flat_map(|hint| named_keys(hint.key)))
                .collect();
            for code in ['+', '=', '-', '0', 'm', 'M', 'n', 'u', 'U'] {
                assert!(keys.contains(&key(KeyCode::Char(code))), "{focus:?} {code}");
            }
            for key in named_keys("Ctrl+Z Ctrl+Y") {
                assert!(keys.contains(&key), "{focus:?} {key:?}");
            }
            assert!(!keys.contains(&Key::new(
                KeyCode::Char('Z'),
                Modifiers {
                    shift: true,
                    ..Modifiers::CONTROL
                },
            )));
            assert!(!keys.contains(&key(KeyCode::Left)));
            assert!(!keys.contains(&key(KeyCode::Char('H'))));
            let mut terminal = Terminal::new(TestBackend::new(120, 70)).unwrap();
            let text = draw_text(&mut terminal, &app, &mut Renderer::default());
            assert!(text.contains(title));
            assert!(text.contains("?: all keys"));
            if focus == Focus::Brush {
                assert!(text.contains("left drag"));
                assert!(text.contains("paint"));
            }
        }
    }

    #[test]
    fn key_overlay_toggles_views_resets_scroll_and_reopens_focused() {
        let mut app = hint_fixture(HintState::Keys);
        app.focus = Focus::Layers;
        let geometry = app.geometry(layout(Rect::new(0, 0, 120, 12), 0).preview);
        let mut terminal = Terminal::new(TestBackend::new(120, 12)).unwrap();
        let mut renderer = Renderer::default();
        let focused_area = key_help_area(&app, &layout(Rect::new(0, 0, 120, 70), 0));
        let focused_max = key_help_scroll_max(&app, geometry.area.height);
        for all in [true, false] {
            renderer.help_scroll = 3;
            renderer.handle_key(&mut app, key(KeyCode::Char('?')), &geometry);
            let keys = app.keys.as_ref().unwrap();
            assert_eq!(keys.all, all);
            assert_eq!(renderer.help_scroll, 0);
            assert_eq!(app.focus, Focus::Layers);
            let text = draw_text(&mut terminal, &app, &mut renderer);
            assert!(text.contains(if all { "Keys · All" } else { "Keys · Layers" }));
            assert!(text.contains(if all { "?: this region" } else { "?: all keys" }));
            if all {
                assert!(key_help_scroll_max(&app, geometry.area.height) >= focused_max);
                assert!(
                    key_help_area(&app, &layout(Rect::new(0, 0, 120, 70), 0)).height
                        >= focused_area.height
                );
                let (left, right) = key_help(&app);
                assert_eq!(left.sections, KEY_HELP_LEFT);
                assert_eq!(right.sections, KEY_HELP_RIGHT);
            }
        }
        renderer.handle_key(&mut app, key(KeyCode::Char('?')), &geometry);
        renderer.handle_key(&mut app, key(KeyCode::Esc), &geometry);
        assert!(app.keys.is_none());
        renderer.handle_key(&mut app, key(KeyCode::Char('?')), &geometry);
        let keys = app.keys.as_ref().unwrap();
        assert!(!keys.all);
        assert_eq!(renderer.help_scroll, 0);
    }

    #[test]
    fn paste_closes_key_overlay_and_opens_the_dropped_image() {
        let mut app = hint_fixture(HintState::Keys);
        app.handle_paste("'/tmp/My Photo.jpg'");
        assert!(app.keys.is_none());
        assert_eq!(app.notice(), Some("Loading My Photo.jpg"));
    }

    #[test]
    fn question_mark_stays_text_inside_a_dialog() {
        let mut app = hint_fixture(HintState::OpenFile);
        let screen = test_layout(80, 30, 0);
        let before = app.text_field().unwrap().value.to_owned();
        let geometry = app.geometry(screen.preview);
        app.handle_key(key(KeyCode::Char('?')), &geometry);
        assert!(app.keys.is_none());
        assert_eq!(app.text_field().unwrap().value, format!("{before}?"));
    }

    #[test]
    fn narrow_help_keeps_dialog_escape_and_panel_change() {
        let screen = test_layout(80, 30, 0);
        for state in [
            HintState::OpenFile,
            HintState::Presets,
            HintState::PresetsConfirm,
            HintState::TemplatesEmpty,
            HintState::Templates,
            HintState::TemplatesPrompt,
            HintState::TemplatesConfirm,
            HintState::EditorColor,
            HintState::EditorMode,
            HintState::EditorInput,
        ] {
            let mut app = hint_fixture(state);
            app.sync(screen.preview);
            let line =
                hint_line(&hints(0, &app, &app.geometry(screen.preview)), None, 80).to_string();
            assert!(
                line.contains("Esc") || line.contains("any other key"),
                "{state:?}: {line}"
            );
        }
        let mut app = hint_fixture(HintState::FitPanel);
        app.sync(screen.preview);
        let line = hint_line(&hints(0, &app, &app.geometry(screen.preview)), None, 80).to_string();
        assert!(line.contains("change"), "{line}");
    }

    #[derive(Default)]
    struct CountingWriter {
        bytes: usize,
        writes: usize,
    }

    impl Write for CountingWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.bytes += bytes.len();
            self.writes += 1;
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn panning_terminal_output_stays_within_budget() {
        const AREA: Rect = Rect::new(0, 0, 200, 55);
        const FRAMES: usize = 60;
        // See scripts/profile/results/2026-11-26.md for why bytes per frame bound pan speed.
        let cases = [
            (1, View::Original, 103_000),
            (1, View::Dithered, 56_000),
            (2, View::Original, 40_000),
            (2, View::Dithered, 25_500),
        ];
        let source = rthid_io::image::load_image(std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/crates/rthid-dither/tests/fixtures/pratt.png"
        )))
        .unwrap();
        assert_eq!(source.dimensions(), (569, 1024));
        // Override crossterm's process-wide NO_COLOR cache so counts do not depend on the environment.
        Colored::set_ansi_color_disabled(false);

        println!(
            "case                         first bytes   avg bytes/frame   budget   avg writes/frame"
        );
        for (k, view, budget) in cases {
            let zoom = viewport::Zoom::In(k);
            let mut app = TestApp::builtin(source.clone(), None);
            let mut renderer = Renderer::new(None);
            let mut terminal = Terminal::with_options(
                rthid_term::ElidingBackend::new(BufWriter::with_capacity(
                    1024 * 1024,
                    CountingWriter::default(),
                )),
                TerminalOptions {
                    viewport: Viewport::Fixed(AREA),
                },
            )
            .unwrap();
            let layout = layout(AREA, 0);
            let geometry = app.geometry(layout.preview);
            app.view.viewport.test_set_zoom(zoom, &geometry);
            app.view.mode = view;
            app.sync(layout.preview);

            let geometry = app.geometry(layout.preview);
            let start = (
                geometry.target.right() - 2,
                geometry.target.y + geometry.target.height / 2,
            );
            assert!(!click(&mut app, start.0, start.1, &geometry, layout.screen));
            let start_x = geometry.origin.0;
            // Frame 0 is the full first draw; the budget covers frames 1..=FRAMES.
            let (mut first_bytes, mut first_writes) = (0, 0);
            for frame in 0..=FRAMES {
                if frame > 0 {
                    let geometry = app.geometry(layout.preview);
                    assert!(drag(
                        &mut app,
                        start.0 - frame as u16 * u16::from(k),
                        start.1,
                        &geometry,
                        layout.screen
                    ));
                    assert_eq!(
                        app.geometry(layout.preview).origin.0,
                        start_x + frame as u32
                    );
                    app.sync(layout.preview);
                }
                rthid_term::synchronized_draw(&mut terminal, |terminal| {
                    terminal
                        .draw(|frame| draw(frame, &app, &layout, &mut renderer))
                        .map(|_| ())
                })
                .unwrap();
                if frame == 0 {
                    let writer = terminal.backend().writer().get_ref();
                    (first_bytes, first_writes) = (writer.bytes, writer.writes);
                }
            }

            let writer = terminal.backend().writer().get_ref();
            let bytes = writer.bytes - first_bytes;
            let writes = writer.writes - first_writes;
            let average = bytes.div_ceil(FRAMES);
            let name = format!("{} {:?}", view.name(), zoom);
            println!(
                "{name:<28} {first_bytes:>11} {average:>17} {budget:>8} {:>18.2}",
                writes as f64 / FRAMES as f64,
            );
            assert!(
                average <= budget,
                "{name}: measured {average} average bytes/frame exceeds budget {budget}; update the budget table if the increase is intended"
            );
        }
    }

    #[test]
    fn drag_colors_preserve_minimap_dithered_and_exact_cache() {
        let area = Rect::new(0, 0, 48, 18);
        let image = RgbaImage::from_fn(120, 120, |x, y| {
            image::Rgba([x as u8, y as u8, (x + y) as u8, 255])
        });
        let mut app = TestApp::builtin(image, None);
        let mut renderer = Renderer::default();
        let mut terminal = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
        for zoom in [
            viewport::Zoom::In(1),
            viewport::Zoom::Out(2),
            viewport::Zoom::Fit,
        ] {
            for original in [true, false] {
                app.view.viewport.zoom = viewport::Zoom::In(1);
                app.view.mode = if original {
                    View::Original
                } else {
                    View::Dithered
                };
                app.sync(area);
                let g = app.geometry(area);
                for (kind, column) in [
                    (PointerKind::Down(PointerButton::Left), 2),
                    (PointerKind::Drag(PointerButton::Left), 1),
                ] {
                    app.mouse_at(kind, column, 10, &g, area);
                }
                assert!(app.dragging());
                app.view.viewport.zoom = zoom;
                let g = app.geometry(area);
                terminal
                    .draw(|frame| {
                        draw_preview(frame, &app, &g, &mut renderer);
                    })
                    .unwrap();
                let dragging = terminal.backend().buffer().clone();
                let cache_version = renderer.overviews.full.version();
                assert!(app.mouse_at(PointerKind::Moved, 1, 10, &g, area));
                terminal
                    .draw(|frame| {
                        draw_preview(frame, &app, &g, &mut renderer);
                    })
                    .unwrap();
                assert_eq!(renderer.overviews.full.version(), cache_version);
                let released = terminal.backend().buffer();
                if !original {
                    assert_eq!(&dragging, released);
                    continue;
                }
                if let Some(map) = g.minimap {
                    for pos in crate::ui::rect(map.frame).positions() {
                        assert_eq!(dragging[pos], released[pos]);
                    }
                }
                let mut converted = 0;
                for pos in crate::ui::rect(g.target)
                    .positions()
                    .filter(|&pos| !g.minimap.is_some_and(|map| map.frame.contains(pos.into())))
                {
                    let mut expected = released[pos].clone();
                    for color in [&mut expected.fg, &mut expected.bg] {
                        if let Color::Rgb(r, g, b) = *color {
                            converted += 1;
                            *color = Color::Indexed(rgb_to_ansi256([r, g, b]));
                        }
                    }
                    assert_eq!(dragging[pos], expected);
                }
                assert!(converted > 0);
            }
        }
    }

    #[test]
    fn original_click_and_drag_end_keep_full_color() {
        let mut app = TestApp::drag_fixture();
        let mut renderer = Renderer::default();
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        let layout = layout(terminal.size().unwrap(), 0);
        let g = app.geometry(layout.preview);
        assert!(g.overflows());
        for kind in [
            PointerKind::Down(PointerButton::Left),
            PointerKind::Up(PointerButton::Left),
            PointerKind::Down(PointerButton::Left),
            PointerKind::Drag(PointerButton::Left),
            PointerKind::Moved,
            PointerKind::Up(PointerButton::Left),
        ] {
            app.mouse_at(
                kind,
                g.target.x + u16::from(matches!(kind, PointerKind::Down(_))),
                g.target.y,
                &g,
                layout.screen,
            );
            draw_text(&mut terminal, &app, &mut renderer);
            for pos in crate::ui::rect(g.target).positions() {
                let cell = &terminal.backend().buffer()[pos];
                assert_eq!(cell.symbol(), " ");
                assert_eq!(cell.fg, Color::Reset);
                assert!(match kind {
                    PointerKind::Drag(_) => matches!(cell.bg, Color::Indexed(_)),
                    _ => matches!(cell.bg, Color::Rgb(..)),
                });
            }
        }
    }

    #[test]
    fn empty_preview_draws_hint_and_logs_only_header() {
        let mut app = TestApp::empty();
        let mut renderer = Renderer::default();
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        let text = draw_text(&mut terminal, &app, &mut renderer);
        assert!(text.contains("No image"));
        assert!(text.contains("o: open file | drop an image file here"));
        let geometry = app.geometry(layout(terminal.size().unwrap(), 0).preview);
        assert_eq!(
            status(&app, &geometry, PreviewReport::default()),
            "No image"
        );
        let frame = terminal
            .draw(|frame| {
                draw(
                    frame,
                    &app,
                    &layout(frame.area(), app.document.layers().len()),
                    &mut renderer,
                )
            })
            .unwrap();
        let mut log = Vec::new();
        log_minimap(cells::Glyphs::default(), &app, &mut log, &frame, &geometry).unwrap();
        let log = String::from_utf8(log).unwrap();
        assert!(log.starts_with("[minimap]"));
        assert_eq!(log.lines().count(), 1);
        app.test_set_notice("Config notice".into());
        assert_eq!(
            status(&app, &geometry, PreviewReport::default()),
            "Config notice"
        );
    }

    #[test]
    fn preset_modal_draws_text_without_terminal_images() {
        let [graphics, ..] = Graphics::fakes();
        let mut renderer = Renderer::new(Some(graphics));
        let mut app = TestApp::builtin(RgbaImage::new(12, 12), None);

        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        draw_text(&mut terminal, &app, &mut renderer);
        app.modal = Some(Modal::test_presets(&app.settings, &app.library.palettes));
        let text = draw_text(&mut terminal, &app, &mut renderer);
        assert!(text.contains("(built-in)") && text.contains("Presets"));
        assert!(!text.contains(&format!(
            "Original ({})",
            renderer.graphics.as_ref().unwrap().name()
        )));
    }

    #[test]
    fn editor_modal_draws_swatches_errors_cursor_and_tiny_layouts() {
        use crate::{modal::Editor, settings::Preset};
        let mut renderer = Renderer::default();
        let mut app = TestApp::builtin(RgbaImage::new(12, 12), None);
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        app.modal = Some(Modal::Editor(Box::new(Editor::test_new(
            &app.modal_ctx(),
            Preset {
                name: "Paper".into(),
                colors: vec!["#000".into(), "#fff".into()],
                mode: None,
                builtin: false,
            },
        ))));
        let text = draw_text(&mut terminal, &app, &mut renderer);
        assert!(text.contains("Preset editor") && text.contains("Mode: keep"));
        assert!(
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .any(|cell| cell.symbol() == "█" && cell.fg == Color::Rgb(0, 0, 0))
        );
        if let Some(Modal::Editor(editor)) = &mut app.modal {
            editor.cursor = Selection::test_new(1);
            editor.input = Some("oops".into());
        }
        draw_text(&mut terminal, &app, &mut renderer);
        assert!(
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .any(|cell| cell.symbol() == "o" && cell.fg == Color::Red)
        );
        let layout = layout(terminal.size().unwrap(), 0);
        let inner = modal_layout(
            app.modal.as_ref().unwrap(),
            layout.preview,
            layout.screen,
            &app.modal_ctx(),
            &renderer.lists.modal.view,
        )
        .list
        .unwrap();
        assert_eq!(
            terminal.get_cursor_position().unwrap(),
            (inner.x + 2 + 3 + 4, inner.y + 1).into()
        );
        for (width, height) in [(0, 0), (1, 1), (20, 5), (60, 12)] {
            let mut tiny = Terminal::new(TestBackend::new(width, height)).unwrap();
            draw_text(&mut tiny, &app, &mut renderer);
        }
    }

    #[test]
    fn template_modal_draws_prompt_rows_and_cursor() {
        use crate::settings::Settings;
        let mut renderer = Renderer::default();
        let mut app = TestApp::builtin(RgbaImage::new(12, 12), None);
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        let layout = layout(terminal.size().unwrap(), 0);
        app.modal = Some(Modal::Templates {
            cursor: Selection::test_new(0),
            prompt: Some("Z".into()),
            confirm: None,
        });
        assert!(draw_text(&mut terminal, &app, &mut renderer).contains("Name: Z"));
        assert!(
            terminal
                .backend()
                .buffer()
                .area
                .contains(terminal.get_cursor_position().unwrap())
        );
        app.modal = Some(Modal::test_templates());
        app.library
            .templates
            .test_upsert(crate::settings::Template::test_capture(
                "Z".into(),
                &Settings::default(),
            ))
            .unwrap();
        assert!(
            draw_text(&mut terminal, &app, &mut renderer)
                .contains("Z | Black/white | tone | Atkinson | Image 0.20 mm")
        );
        let mut print = crate::settings::Template::test_capture("P".into(), &Settings::default());
        (print.card, print.dot, print.margin, print.bleed) =
            (rthid_app::test_util::POSTCARD, 12, 15, 3);
        app.library.templates.test_upsert(print).unwrap();
        assert!(
            template_rows(&app.modal_ctx()).iter().any(|row| row.to_string()
                == "P | Black/white | tone | Atkinson | Postcard 100x148 0.12 mm +1.5 mm margin +3 mm bleed")
        );
        let mut template = crate::settings::Template::test_capture(
            "A template with a long name".into(),
            &Settings::default(),
        );
        template.palette_name = "A palette with a long name".into();
        app.library.templates.test_upsert(template).unwrap();
        assert!(
            usize::from(
                modal_layout(
                    app.modal.as_ref().unwrap(),
                    layout.preview,
                    layout.screen,
                    &app.modal_ctx(),
                    &renderer.lists.modal.view
                )
                .list
                .unwrap()
                .width
            ) >= Line::raw("A template with a long name | A palette with a long name | tone")
                .width()
        );
    }

    #[test]
    fn editor_field_tracks_selected_row_after_resize() {
        use crate::{modal::Editor, settings::Preset};

        let mut app = TestApp::builtin(RgbaImage::new(12, 12), None);
        let mut editor = Editor::test_new(
            &app.modal_ctx(),
            Preset {
                name: "Paper".into(),
                colors: vec!["#000".into(); 8],
                mode: None,
                builtin: false,
            },
        );
        editor.cursor.test_select(8);
        editor.input = Some("oops".into());
        app.modal = Some(Modal::Editor(Box::new(editor)));
        let mut renderer = Renderer::new(None);
        for height in [24, 7, 24] {
            let mut terminal = Terminal::new(TestBackend::new(60, height)).unwrap();
            draw_text(&mut terminal, &app, &mut renderer);
            let modal = app.modal.as_ref().unwrap();
            let screen = layout(terminal.size().unwrap(), app.document.layers().len());
            let field = modal_layout(
                modal,
                screen.preview,
                screen.screen,
                &app.modal_ctx(),
                &renderer.lists.modal.view,
            )
            .field
            .unwrap();
            assert_eq!(terminal.get_cursor_position().unwrap().y, field.y);
            assert!(
                terminal
                    .backend()
                    .buffer()
                    .content
                    .iter()
                    .any(|cell| cell.symbol() == "o" && cell.fg == Color::Red)
            );
        }
    }

    #[test]
    fn status_excludes_partial_edge_dots_until_panned() {
        let mut app = TestApp::builtin(RgbaImage::new(16, 16), None);
        for (zoom, area, initial, panned) in [
            // 47 columns at 3x clip the sixteenth column and 31 rows at 4x clip the sixteenth row.
            (
                viewport::Zoom::In(3),
                Rect::new(0, 0, 47, 30),
                "300% x 1-15 y 1-16",
                "300% x 2-16 y 1-16",
            ),
            (
                viewport::Zoom::In(4),
                Rect::new(0, 0, 64, 31),
                "400% x 1-16 y 1-15",
                "400% x 1-16 y 2-16",
            ),
        ] {
            app.view.viewport = crate::test_support::at_zoom(zoom);
            let before =
                crate::test_support::geometry(&app.view.viewport, (16, 16), area, CELL_ASPECT);
            assert!(status(&app, &before, PreviewReport::default()).contains(initial));
            app.view.viewport.test_pan(i64::MAX, i64::MAX, &before);
            let after =
                crate::test_support::geometry(&app.view.viewport, (16, 16), area, CELL_ASPECT);
            assert!(status(&app, &after, PreviewReport::default()).contains(panned));
        }
    }

    #[test]
    fn status_uses_preview_report_and_prioritizes_notices() {
        let mut app = TestApp::builtin(RgbaImage::new(4, 6), None);
        let geometry = app.geometry(Rect::new(1, 1, 20, 10));
        assert!(
            status(&app, &geometry, PreviewReport::Glyphs { approximate: true },)
                .ends_with(" | Original | Fit (sextant) approximate")
        );
        assert!(
            status(
                &app,
                &geometry,
                PreviewReport::Image {
                    protocol: "kitty",
                    error: None,
                },
            )
            .ends_with(" | Original (kitty) | Fit (sextant)")
        );
        assert_eq!(
            status(
                &app,
                &geometry,
                PreviewReport::Image {
                    protocol: "kitty",
                    error: Some("denied".to_owned()),
                },
            ),
            "Graphics: denied"
        );
        let dir = tempfile::tempdir().unwrap();
        for with_export in [false, true] {
            if with_export {
                app = TestApp::builtin(RgbaImage::new(4, 6), Some(dir.path().to_path_buf()));
                app.sync(layout(Rect::new(0, 0, 80, 24), 0).preview);
                app.complete(rthid_io::io::Done::new(
                    0,
                    std::time::Duration::ZERO,
                    rthid_io::io::Outcome::Exported(Err(rthid_io::io::IoError {
                        op: rthid_io::io::Op::Encode,
                        path: dir.path().join("test-image.png"),
                        cause: rthid_io::io::Cause::Io(std::io::Error::other("denied")),
                    })),
                ));
                assert!(app.export_result().is_err());
            }
            app.test_set_notice("Config notice".into());
            assert_eq!(
                status(
                    &app,
                    &geometry,
                    PreviewReport::Image {
                        protocol: "kitty",
                        error: Some("failed".to_owned()),
                    },
                ),
                "Config notice",
            );
        }

        let mut renderer = Renderer::default();
        let mut app = TestApp::builtin(RgbaImage::new(8, 12), None);
        app.settings = crate::settings::Settings::for_pixels(8, 12);
        app.view.mode = View::Dithered;
        app.sync(layout(Rect::new(0, 0, 100, 24), 0).preview);
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        let text = draw_text(&mut terminal, &app, &mut renderer);
        assert!(text.contains("Dithered | Fit (sextant)"));
        renderer.glyphs = cells::Glyphs::Quadrant;
        let text = draw_text(&mut terminal, &app, &mut renderer);
        assert!(text.contains("Fit (quadrant)"));
        app.view.viewport.zoom = viewport::Zoom::In(1);
        app.focus = Focus::Preview;
        let text = draw_text(&mut terminal, &app, &mut renderer);
        let buffer = terminal.backend().buffer();
        assert!(text.contains("100% x 1-8 y 1-12"));
        assert_eq!(buffer[(0, 0)].fg, Color::Cyan);
        app.view.mode = View::Mass;
        app.sync(layout(Rect::new(0, 0, 100, 24), 0).preview);
        let text = draw_text(&mut terminal, &app, &mut renderer);
        assert!(text.contains("Mass | 100%"));
    }

    #[test]
    fn layout_preserves_regions_and_preview_border() {
        for screen in [
            Rect::new(0, 0, 100, 40),
            Rect::new(2, 3, 41, 9),
            Rect::new(0, 0, 20, 5),
            Rect::default(),
        ] {
            for count in [0, 1, 8, 12] {
                let regions = layout(screen, count);
                assert_eq!(
                    regions.preview,
                    Block::bordered().inner(regions.preview_block)
                );
                assert_eq!(regions.parameters.bottom(), regions.brush.y);
                assert_eq!(regions.brush.bottom(), regions.layers.y);
                assert_eq!(regions.layers.bottom(), regions.help.y);
                assert!(regions.parameters.height <= screen.height);
                if screen.height >= 20 {
                    assert_eq!(regions.brush.height, BrushRow::ALL.len() as u16 + 2);
                    assert_eq!(regions.layers.height, count.clamp(1, 8) as u16 + 2);
                }
            }
        }
    }

    fn minimap_log_fixture() -> (
        TestApp,
        Terminal<TestBackend>,
        Renderer,
        viewport::PreviewGeometry,
    ) {
        let renderer = Renderer::default();
        let mut app =
            TestApp::builtin(RgbaImage::from_pixel(180, 180, image::Rgba([255; 4])), None);
        app.settings = crate::settings::Settings::for_pixels(180, 180);
        app.view.mass_tones = Some(
            [rthid_dither::dither::PaletteColor {
                rgb: [80, 120, 160],
            }; 4],
        );
        app.view.viewport.zoom = viewport::Zoom::In(1);
        let terminal = Terminal::new(TestBackend::new(100, 40)).unwrap();
        let area = layout(terminal.size().unwrap(), 0).preview;
        app.sync(area);
        let geometry = app.geometry(area);
        (app, terminal, renderer, geometry)
    }

    #[test]
    fn minimap_status_reports_mass_inset_only_when_distinct_and_visible() {
        let (mut app, _, _, geometry) = minimap_log_fixture();
        assert!(matches!(
            app.inset(),
            Some(Pixels::Rgb {
                view: View::Mass,
                ..
            })
        ));
        let report = PreviewReport::default;
        assert!(status(&app, &geometry, report()).ends_with(" | map Mass"));
        app.view.mode = View::Mass;
        assert!(!status(&app, &geometry, report()).contains("map Mass"));
        app.view.mode = View::Original;
        app.view.mass_minimap = false;
        assert!(!status(&app, &geometry, report()).contains("map Mass"));
    }

    #[test]
    fn minimap_log_records_completed_cells_and_uncovered_reference() {
        let (mut app, mut terminal, mut renderer, geometry) = minimap_log_fixture();
        let mut log = Vec::new();
        app.view.mass_minimap = true;
        let frame = terminal
            .draw(|f| {
                draw(
                    f,
                    &app,
                    &layout(f.area(), app.document.layers().len()),
                    &mut renderer,
                );
            })
            .unwrap();
        log_minimap(cells::Glyphs::default(), &app, &mut log, &frame, &geometry).unwrap();
        let text = String::from_utf8(log).unwrap();
        assert!(text.starts_with("[minimap] frame=0 grid=180x180"));
        let viewport::Minimap {
            frame: inset, map, ..
        } = geometry.minimap.unwrap();
        assert_eq!(
            text.lines().count(),
            2 + crate::ui::rect(inset).area() as usize
        );
        let corner = text
            .lines()
            .find(|line| line.starts_with(&format!("{},{} ", map.x, map.y)))
            .unwrap();
        let (displayed, overview) = corner.split_once(" overview=").unwrap();
        for cell in [displayed, overview] {
            assert!(cell.contains("fg: Reset"));
            assert!(cell.contains("bg: Rgb(80, 120, 160)"));
        }
        assert_eq!(frame.buffer[(map.x, map.y)].symbol(), " ");
        let outside = text
            .lines()
            .find(|line| line.starts_with(&format!("{},{} ", map.right() - 1, map.bottom() - 1)))
            .unwrap();
        let (displayed, overview) = outside.split_once(" overview=").unwrap();
        assert!(displayed.contains("fg: Reset"));
        assert!(displayed.contains("bg: Rgb(40, 60, 80)"));
        assert!(overview.contains("fg: Reset"));
        assert!(overview.contains("bg: Rgb(80, 120, 160)"));
    }

    #[test]
    fn minimap_log_propagates_write_failures() {
        let (app, mut terminal, mut renderer, geometry) = minimap_log_fixture();
        let frame = terminal
            .draw(|f| {
                draw(
                    f,
                    &app,
                    &layout(f.area(), app.document.layers().len()),
                    &mut renderer,
                );
            })
            .unwrap();
        assert!(
            log_minimap(
                cells::Glyphs::default(),
                &app,
                &mut std::io::Cursor::new(&mut [0u8; 1][..]),
                &frame,
                &geometry,
            )
            .is_err()
        );
    }

    #[test]
    fn draws_settings_and_truecolor_backgrounds() {
        let mut renderer = Renderer::default();
        let mut app = TestApp::builtin(RgbaImage::from_pixel(3, 3, image::Rgba([255; 4])), None);
        app.settings.card = BUSINESS_CARD;
        app.sync(Rect::new(0, 0, 180, 30));
        assert_eq!(app.view.mode, View::Original);
        app.view.viewport.zoom = viewport::Zoom::In(1);
        let mut terminal = Terminal::new(TestBackend::new(180, 40)).unwrap();
        let text = draw_text(&mut terminal, &app, &mut renderer);
        let buffer = terminal.backend().buffer();
        let panel = layout(terminal.size().unwrap(), 0).parameters;
        assert_eq!(buffer[(panel.x + 1, panel.y + 1)].symbol(), "▾");
        assert_eq!(buffer[(panel.x + 1, panel.y + 2)].symbol(), ">");
        assert_eq!(buffer[(panel.x + 3, panel.y + 2)].symbol(), "C");
        for label in [
            "Card",
            "Dot:",
            "Margin:",
            "Bleed:",
            "Zoom:",
            "Pan X:",
            "Pan Y:",
            "Mode",
            "Palette",
            "Strength",
            "Serpentine",
            "Brightness",
            "Contrast",
            "Gamma: 1.00",
            "Black: 0.00",
            "White: 1.00",
            "Sharpen: 0.00",
            "Card 50x90mm | Dots 250x450 @0.20mm | Rot 0° | Original | 100%",
        ] {
            assert!(text.contains(label), "missing {label}");
        }
        let cell = buffer
            .content
            .iter()
            .find(|cell| cell.symbol() == " " && cell.bg == Color::Rgb(255, 255, 255))
            .unwrap();
        assert_eq!(cell.fg, Color::Reset);
        assert_eq!(cell.bg, Color::Rgb(255, 255, 255));
        // Tiny terminals must not panic.
        for (width, height) in [(1, 1), (20, 5), (60, 12)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal
                .draw(|frame| {
                    draw(
                        frame,
                        &app,
                        &layout(frame.area(), app.document.layers().len()),
                        &mut renderer,
                    );
                })
                .unwrap();
        }
    }

    #[test]
    fn collapsed_group_shows_changed_count_and_hides_items() {
        let mut renderer = Renderer::default();
        let mut app = TestApp::empty();
        app.settings.tone.brightness = 0.1;
        app.settings.tone.contrast = 0.1;
        app.panel.test_select(Row::Header(2), &GROUP_LENS);
        let _ = app.panel.test_handle_key(key(KeyCode::Enter), &GROUP_LENS);
        app.panel.test_select(Row::Item(0), &GROUP_LENS);
        let mut terminal = Terminal::new(TestBackend::new(80, 32)).unwrap();
        let text = draw_text(&mut terminal, &app, &mut renderer);
        assert!(text.contains("▸ Tone  2 changed"), "{text}");
        assert!(text.contains("> Card: Image"), "{text}");
        assert!(!text.contains("Brightness:"), "{text}");
    }

    #[test]
    fn modal_clicks_resolve_against_the_displayed_list() {
        let mut app = TestApp::empty();
        app.modal = Some(Modal::test_presets(&app.settings, &app.library.palettes));
        let mut renderer = Renderer::default();
        let screen = test_layout(80, 24, 0);
        let geometry = app.geometry(screen.preview);
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        draw_text(&mut terminal, &app, &mut renderer);
        let area = modal_layout(
            app.modal.as_ref().unwrap(),
            screen.preview,
            screen.screen,
            &app.modal_ctx(),
            &renderer.lists.modal.view,
        )
        .list
        .unwrap();
        let click = crate::input::Pointer {
            kind: PointerKind::Down(PointerButton::Left),
            x: area.x,
            y: area.y + 1,
            modifiers: Modifiers::NONE,
        };
        assert!(renderer.pointer(&mut app, click, &geometry, &screen));
        assert_eq!(
            app.modal
                .as_ref()
                .unwrap()
                .cursor()
                .unwrap()
                .selected(app.modal.as_ref().unwrap().row_count(&app.modal_ctx())),
            Some(1)
        );
        assert!(renderer.pointer(&mut app, click, &geometry, &screen));
        assert!(app.modal.is_none());
        app.modal = Some(Modal::test_presets(&app.settings, &app.library.palettes));
        assert!(!renderer.pointer(&mut app, click, &geometry, &screen));
        assert!(app.modal.is_some());
    }

    #[test]
    fn collapsed_group_header_click_expands_after_draw() {
        let mut renderer = Renderer::default();
        let mut app = TestApp::empty();
        for group in [1, 0] {
            app.panel.test_select(Row::Header(group), &GROUP_LENS);
            let _ = app.panel.test_handle_key(key(KeyCode::Enter), &GROUP_LENS);
            assert!(app.panel.is_collapsed(group));
        }
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        draw_text(&mut terminal, &app, &mut renderer);
        let screen: Rect = terminal.size().unwrap().into();
        let layout = layout(screen, 0);
        let geometry = app.geometry(layout.preview);
        renderer.pointer(
            &mut app,
            crate::input::Pointer {
                kind: PointerKind::Down(PointerButton::Left),
                x: layout.parameters.x + 2,
                y: layout.parameters.y + 1,
                modifiers: Modifiers::NONE,
            },
            &geometry,
            &layout,
        );
        assert!(!app.panel.is_collapsed(0));
    }
    #[test]
    fn export_picker_shows_and_submits_the_selected_file_after_pasting_dpi() {
        use rthid_io::dir::Entry;
        let mut app = TestApp::builtin(RgbaImage::new(4, 4), None);
        app.modal = Some(Modal::test_export_file(
            "/images".into(),
            1,
            "source.jpg".into(),
            app.settings.card,
        ));
        app.test_set_listing(
            "/images".into(),
            vec![Entry {
                file_name: "selected.png".into(),
                name: "selected.png".into(),
                dir: false,
            }],
        );
        let geometry = app.geometry(Rect::new(0, 0, 80, 24));
        app.handle_paste("stale.png");
        for code in [KeyCode::Down, KeyCode::F(2)] {
            app.handle_key(key(code), &geometry);
        }
        app.handle_paste("300");
        assert_eq!(app.text_field().unwrap().value, "300");
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let text = draw_text(&mut terminal, &app, &mut Renderer::default());
        assert!(text.contains("/images/selected.png"));
        assert!(!text.contains("stale.png"));
        app.handle_key(key(KeyCode::Enter), &geometry);
        assert!(app.take_jobs().iter().any(|(job,_)| matches!(job,rthid_io::io::Job::Export{path,..} if path == std::path::Path::new("/images/selected.png"))));
    }

    #[test]
    fn open_dialog_keeps_path_above_scrolled_entries() {
        use rthid_io::dir::Entry;
        let mut app = TestApp::empty();
        app.modal = Some(Modal::test_open_file("/images".into(), 1));
        app.test_set_listing(
            "/images".into(),
            (0..30)
                .map(|i| Entry {
                    file_name: format!("folder{i:02}_with_a_very_long_name").into(),
                    name: format!("folder{i:02}_with_a_very_long_name"),
                    dir: true,
                })
                .collect(),
        );
        let mut renderer = Renderer::default();
        for (width, height) in [(60, 12), (1, 1), (20, 5)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let layout = layout(terminal.size().unwrap(), 0);
            for _ in 0..20 {
                app.handle_key(key(KeyCode::Down), &app.geometry(layout.preview));
            }
            terminal
                .draw(|frame| draw(frame, &app, &layout, &mut renderer))
                .unwrap();
            if width == 60 {
                assert!(renderer.lists.modal.view.offset() > 0);
                let cursor = terminal.get_cursor_position().unwrap();
                let buffer = terminal.backend().buffer();
                let text: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
                assert!(text.contains("Open image"));
                assert!(text.contains("/images"));
                assert!(text.contains("folder20_with_a_very_long_name/"));
                assert!(cursor.y < buffer.area.height);
                assert_eq!(buffer[(cursor.x - 1, cursor.y)].symbol(), "/");
            }
        }
    }

    #[test]
    fn setting_list_keeps_scroll_offset_when_moving_within_visible_rows() {
        let mut renderer = Renderer::default();
        let mut app = TestApp::builtin(RgbaImage::new(4, 4), None);
        let mut terminal = Terminal::new(TestBackend::new(60, 15)).unwrap();
        for _ in 0..16 {
            app.handle_key(
                key(KeyCode::Down),
                &app.geometry(layout(terminal.size().unwrap(), 0).preview),
            );
            terminal
                .draw(|frame| {
                    draw(
                        frame,
                        &app,
                        &layout(frame.area(), app.document.layers().len()),
                        &mut renderer,
                    );
                })
                .unwrap();
        }
        assert_eq!(app.panel.selected(&GROUP_LENS), Some(Row::Item(15)));
        let panel = layout(terminal.size().unwrap(), 0).parameters;
        let first_panel_row = |terminal: &Terminal<TestBackend>| {
            (panel.x + 1..panel.right() - 1)
                .map(|x| terminal.backend().buffer()[(x, panel.y + 1)].symbol())
                .collect::<String>()
                .trim()
                .to_owned()
        };
        assert_eq!(first_panel_row(&terminal), "▾ Tone");
        app.handle_key(
            key(KeyCode::Up),
            &app.geometry(layout(terminal.size().unwrap(), 0).preview),
        );
        let text = draw_text(&mut terminal, &app, &mut renderer);
        assert_eq!(app.panel.selected(&GROUP_LENS), Some(Row::Item(14)));
        assert_eq!(first_panel_row(&terminal), "▾ Tone");
        for label in ["Tone", "Brightness", "Contrast"] {
            assert!(text.contains(label), "missing {label}: {text}");
        }
    }

    #[test]
    fn leaving_graphics_repaints_the_previous_image_in_one_draw() {
        use ratatui::buffer::CellDiffOption;
        for (view, zoom, brush_on) in [
            (View::Dithered, viewport::Zoom::Fit, false),
            (View::Original, viewport::Zoom::In(1), false),
            (View::Original, viewport::Zoom::Fit, true),
        ] {
            let [_, iterm2, _] = Graphics::fakes();
            let mut app = TestApp::builtin(RgbaImage::new(12, 12), None);
            let mut renderer = Renderer::new(Some(iterm2));

            let geometry = app.core.geometry(
                renderer
                    .preview_surface(&app, layout(ratatui::layout::Size::new(100, 40), 0).preview),
            );
            let old = geometry.target;
            let mut terminal = Terminal::new(TestBackend::new(100, 40)).unwrap();
            terminal
                .draw(|frame| {
                    crate::ui::draw(
                        frame,
                        &app,
                        &layout(frame.area(), app.document.layers().len()),
                        &mut renderer,
                    );
                })
                .unwrap();
            app.view.mode = view;
            app.view.viewport.zoom = zoom;
            app.brush.active = brush_on;
            app.core
                .sync(renderer.preview_surface(&app, layout(terminal.size().unwrap(), 0).preview));
            let completed = terminal
                .draw(|frame| {
                    crate::ui::draw(
                        frame,
                        &app,
                        &layout(frame.area(), app.document.layers().len()),
                        &mut renderer,
                    );
                })
                .unwrap();
            assert_eq!(
                completed.buffer[(old.x, old.y)].diff_option,
                CellDiffOption::AlwaysUpdate
            );
            let mut glyphs = Renderer {
                cell_aspect: renderer.cell_aspect,
                ..Renderer::default()
            };
            let mut baseline = Terminal::new(TestBackend::new(100, 40)).unwrap();
            baseline
                .draw(|frame| {
                    crate::ui::draw(
                        frame,
                        &app,
                        &layout(frame.area(), app.document.layers().len()),
                        &mut glyphs,
                    );
                })
                .unwrap();
            for pos in completed.buffer.area.positions() {
                let mut actual = completed.buffer[pos].clone();
                actual.set_diff_option(CellDiffOption::None);
                assert_eq!(actual, baseline.backend().buffer()[pos]);
            }
            let text: String = completed
                .buffer
                .content
                .iter()
                .map(|c| c.symbol())
                .collect();
            assert!(!text.contains("Original (iTerm2)"));
        }
    }
    #[test]
    fn graphics_are_only_drawn_for_original_at_fit() {
        let [graphics, ..] = Graphics::fakes();
        let mut renderer = Renderer::new(Some(graphics));
        let mut terminal = Terminal::new(TestBackend::new(100, 40)).unwrap();
        let mut app = TestApp::builtin(RgbaImage::new(400, 400), None);

        for view in [View::Original, View::Dithered, View::Mass] {
            app.view.mode = view;
            app.core
                .sync(renderer.preview_surface(&app, layout(terminal.size().unwrap(), 0).preview));
            for zoom in [
                viewport::Zoom::Fit,
                viewport::Zoom::Out(4),
                viewport::Zoom::Out(3),
                viewport::Zoom::Out(2),
                viewport::Zoom::In(1),
                viewport::Zoom::In(2),
                viewport::Zoom::In(3),
                viewport::Zoom::In(4),
            ] {
                app.view.viewport.zoom = zoom;
                for brush_on in [false, true, false] {
                    app.brush.active = brush_on;
                    terminal
                        .draw(|frame| {
                            let area = layout(frame.area(), app.document.layers().len()).preview;
                            let g = app.core.geometry(renderer.preview_surface(&app, area));
                            let report = draw_preview(frame, &app, &g, &mut renderer);
                            let image =
                                !brush_on && view == View::Original && zoom == viewport::Zoom::Fit;
                            assert_eq!(matches!(report, PreviewReport::Image { .. }), image);
                            // No minimap is laid out under the terminal image.
                            assert_eq!(g.minimap.is_none(), image);
                        })
                        .unwrap();
                }
            }
        }
    }
    #[test]
    fn image_status_uses_resolved_physical_size() {
        let mut app = TestApp::builtin(RgbaImage::new(30, 20), None);
        let text = |app: &TestApp| {
            status(
                app,
                &app.geometry(Rect::new(0, 0, 100, 20)),
                PreviewReport::default(),
            )
        };
        assert!(text(&app).starts_with("Card 6x4mm | Dots 30x20 @0.20mm"));
        app.settings.dot = 40;
        app.settings.rotation = crate::settings::Rotation::R90;
        assert!(text(&app).starts_with("modified | Card 8x12mm | Dots 20x30 @0.40mm"));
        app.settings.margin = 20;
        app.settings.bleed = 3;
        assert!(text(&app).starts_with("modified | Card 18.4x22.4mm | Dots 46x56 @0.40mm"));
        assert_eq!(
            status(
                &TestApp::empty(),
                &app.geometry(Rect::default()),
                PreviewReport::default()
            ),
            "No image"
        );
    }

    #[test]
    fn print_status_includes_bleed_and_empty_area_and_truncates() {
        let mut app = TestApp::builtin(RgbaImage::new(8, 8), None);
        app.settings.card = BUSINESS_CARD;
        app.sync(Rect::new(0, 0, 180, 30));
        app.settings.bleed = 3;
        app.settings.rotation = crate::settings::Rotation::R90;
        app.settings.flip = true;
        let geometry = app.geometry(Rect::new(0, 0, 100, 20));
        let text = status(&app, &geometry, PreviewReport::default());
        assert!(
            text.starts_with("modified | Card 50x90+3mm | Dots 280x480 @0.20mm | Rot 90° Flip | ")
        );
        assert!(!text.contains("PNG"));
        let with_dpi = |dpi| {
            let mut exporting = TestApp::new(
                Some(("test.png".into(), RgbaImage::new(8, 8))),
                Some("p.png".into()),
                None,
                Some(dpi),
                crate::store::Loaded::default(),
            );
            exporting.settings = app.settings.clone();
            exporting
        };
        assert!(
            status(&with_dpi(600), &geometry, PreviewReport::default())
                .contains("Rot 90° Flip | PNG 1323x2268 @600dpi | ")
        );
        // The modified marker precedes physical fields so narrow terminals retain it.
        let report = PreviewReport::Glyphs { approximate: true };
        let text = status(&with_dpi(4800), &geometry, report);
        let print =
            "Card 50x90+3mm | Dots 280x480 @0.20mm | Rot 90° Flip | PNG 10583x18142 @4800dpi";
        assert!(text.starts_with(&format!("modified | {print}")), "{text}");
        app.settings = crate::settings::Settings {
            margin: 100,
            ..crate::settings::Settings::for_pixels(8, 8)
        };
        app.sync(Rect::new(0, 0, 100, 20));
        let geometry = app.geometry(Rect::new(0, 0, 100, 20));
        let text = status(&app, &geometry, PreviewReport::default());
        assert!(text.contains("no image area"));
        assert!(!text.contains("bleed"));
        assert!(!text.contains("Flip"));
        let mut renderer = Renderer::default();
        let mut terminal = Terminal::new(TestBackend::new(20, 7)).unwrap();
        let _ = draw_text(&mut terminal, &app, &mut renderer);
        let buffer = terminal.backend().buffer();
        let row: String = (0..20).map(|x| buffer[(x, 6)].symbol()).collect();
        assert_eq!(row, text.chars().take(20).collect::<String>());
    }
}

#[cfg(test)]
mod modal_pointer_tests;
