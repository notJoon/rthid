//! Mouse input routing and mutually exclusive pointer gestures (preview drag, layer drag, brush stroke).

use super::{App, Focus};
use crate::input::{Pointer, PointerButton, PointerKind};
use crate::selection::{ListAction, Outcome, Selection};
use crate::{
    brush::Stroke,
    document::{Document, ExposureMap},
    modal::{Modal, Next},
    settings::{GROUP_LENS, Setting},
    viewport::PreviewGeometry,
};

/// Part of the editor under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Region {
    /// Preview surface outside the minimap.
    Preview,
    /// Image inside the minimap frame.
    Minimap,
    /// Minimap frame surrounding its image.
    MinimapBorder,
    /// Grouped image settings.
    Parameters,
    /// Exposure brush controls.
    Brush,
    /// Layer list outside the visibility column.
    Layers,
    /// Visibility column of the layer list.
    LayerVisibility,
}

impl Region {
    fn panel_focus(self) -> Option<Focus> {
        match self {
            Self::Parameters => Some(Focus::Parameters),
            Self::Brush => Some(Focus::Brush),
            Self::Layers | Self::LayerVisibility => Some(Focus::Layers),
            Self::Preview | Self::Minimap | Self::MinimapBorder => None,
        }
    }
}

/// Active preview or minimap drag anchor.
#[derive(Clone, Copy)]
pub(super) struct Drag {
    pub(super) point: (u16, u16),
    pub(super) origin: (u32, u32),
    pub(super) moved: bool,
    pub(super) minimap: bool,
}

/// Active exposure brush stroke with its undo snapshot.
pub(super) struct Painting {
    stroke: Stroke,
    index: usize,
    before: ExposureMap,
}

/// Active layer list reorder drag.
#[derive(Clone, Copy)]
pub(super) struct LayerDrag {
    pub(super) index: usize,
    pub(super) moved: bool,
    pub(super) toggle: bool,
}

/// Mutually exclusive pointer interaction owned by [`PointerState`].
enum Gesture {
    Preview(Drag),
    Layer(LayerDrag),
    Stroke(Painting),
}

/// Manages the single active pointer gesture so drags and strokes can never coexist.
#[derive(Default)]
pub(super) struct PointerState {
    gesture: Option<Gesture>,
}

impl PointerState {
    /// Cancels any active gesture without committing it (used when replacing the document).
    pub(super) fn clear(&mut self) {
        self.gesture = None;
    }

    /// Clears a preview/minimap drag without disturbing layer drags or strokes.
    pub(super) fn clear_preview(&mut self) {
        if matches!(self.gesture, Some(Gesture::Preview(_))) {
            self.gesture = None;
        }
    }

    /// Whether a left mouse drag has panned the preview.
    pub(super) fn is_dragging_preview(&self) -> bool {
        matches!(self.gesture, Some(Gesture::Preview(drag)) if drag.moved)
    }

    fn is_minimap_drag(&self) -> bool {
        matches!(self.gesture, Some(Gesture::Preview(drag)) if drag.minimap)
    }

    fn layer_drag(&self) -> Option<LayerDrag> {
        match self.gesture {
            Some(Gesture::Layer(drag)) => Some(drag),
            _ => None,
        }
    }

    fn take_preview(&mut self) -> Option<Drag> {
        match self.gesture.take() {
            Some(Gesture::Preview(drag)) => Some(drag),
            other => {
                self.gesture = other;
                None
            }
        }
    }

    fn take_layer(&mut self) -> Option<LayerDrag> {
        match self.gesture.take() {
            Some(Gesture::Layer(drag)) => Some(drag),
            other => {
                self.gesture = other;
                None
            }
        }
    }

    fn take_stroke(&mut self) -> Option<Painting> {
        match self.gesture.take() {
            Some(Gesture::Stroke(painting)) => Some(painting),
            other => {
                self.gesture = other;
                None
            }
        }
    }

    pub(super) fn set_preview(&mut self, drag: Drag) {
        self.gesture = Some(Gesture::Preview(drag));
    }

    pub(super) fn set_layer(&mut self, drag: LayerDrag) {
        self.gesture = Some(Gesture::Layer(drag));
    }

    fn set_stroke(&mut self, painting: Painting) {
        self.gesture = Some(Gesture::Stroke(painting));
    }

    /// Ends a layer reorder and invalidates list hit-testing if any row moved.
    pub(super) fn end_layer_drag(&mut self, layers: &mut Selection) -> bool {
        if !self.take_layer().is_some_and(|drag| drag.moved) {
            return false;
        }
        // Drag hits follow row positions, so only later clicks see a stale layout.
        layers.invalidate();
        true
    }

    /// Commits an active brush stroke to document history.
    pub(super) fn end_stroke(&mut self, document: &mut Document) {
        if let Some(painting) = self.take_stroke() {
            document.commit_stroke(painting.index, painting.before);
        }
    }

    /// Ends any active stroke or layer reorder before unrelated input changes context.
    pub(super) fn end_active(&mut self, document: &mut Document, layers: &mut Selection) -> bool {
        self.end_stroke(document);
        self.end_layer_drag(layers)
    }

    #[cfg(test)]
    pub(super) fn preview_drag(&self) -> Option<&Drag> {
        match &self.gesture {
            Some(Gesture::Preview(drag)) => Some(drag),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) fn has_stroke(&self) -> bool {
        matches!(self.gesture, Some(Gesture::Stroke(_)))
    }

    #[cfg(test)]
    pub(super) fn has_layer_drag(&self) -> bool {
        matches!(self.gesture, Some(Gesture::Layer(_)))
    }
}

impl App {
    /// Whether a left mouse drag has panned the preview.
    pub fn dragging(&self) -> bool {
        self.pointer.is_dragging_preview()
    }

    /// Ends a layer reorder when an unrelated terminal event arrives.
    ///
    /// Returns whether the drag moved a layer, which needs a redraw before the
    /// panel accepts clicks again.
    pub(crate) fn end_layer_drag(&mut self) -> bool {
        self.pointer.end_layer_drag(&mut self.layers)
    }

    /// Ends the current exposure stroke before unrelated input changes its context.
    pub(crate) fn end_stroke(&mut self) {
        self.pointer.end_stroke(&mut self.document);
    }

    pub(super) fn source_point(
        &self,
        geometry: &PreviewGeometry,
        column: u16,
        row: u16,
    ) -> Option<(f64, f64)> {
        self.grid_cache
            .placement(&self.settings)?
            .source_point(geometry.dot_at(column, row)?, self.source_size())
    }

    pub(super) fn start_stroke(&mut self, point: (f64, f64)) -> bool {
        if !self.can_paint() {
            self.set_notice("target layer is hidden".into());
            return true;
        }
        self.notice = None;
        if self.document.layers().is_empty() {
            self.document.add_layer(self.document.next_layer_name());
        }
        let index = self.document.target().expect("stroke target");
        let before = self.document.layers()[index].exposure.clone();
        let brush = self.brush.controls;
        self.document.paint(index, |map| brush.dab(map, point));
        self.pointer.set_stroke(Painting {
            stroke: Stroke::new(point, brush),
            index,
            before,
        });
        true
    }

    /// Routes mouse input and reports whether the display needs redrawing.
    pub fn handle_mouse(
        &mut self,
        mouse: Pointer,
        geometry: &PreviewGeometry,
        region: Option<Region>,
        action: Option<ListAction>,
    ) -> bool {
        let mut ended = false;
        if mouse.kind != PointerKind::Drag(PointerButton::Left) {
            if mouse.kind == PointerKind::Up(PointerButton::Left)
                && let Some(drag) = self.pointer.layer_drag()
                && !drag.moved
                && drag.toggle
            {
                self.select_layer(drag.index, true);
                ended = true;
            }
            let moved = self
                .pointer
                .end_active(&mut self.document, &mut self.layers);
            if moved && mouse.kind != PointerKind::Up(PointerButton::Left) {
                // A lost release: handle this event too, and redraw for the reorder.
                let action = if region.and_then(Region::panel_focus) == Some(Focus::Layers) {
                    None
                } else {
                    action
                };
                self.handle_mouse(mouse, geometry, region, action);
                return true;
            }
            ended |= moved;
        }
        if ended {
            return true;
        }
        let active_drag = self.pointer.take_layer();
        let was_dragging = self.dragging();
        if self.keys.is_some() {
            self.pointer.clear_preview();
            return was_dragging;
        }
        if let Some(mut modal) = self.modal.take() {
            self.pointer.clear_preview();
            let ctx = self.modal_ctx();
            let before = modal.selection(&ctx);
            let step = modal.handle_mouse(action, ctx);
            let changed = before != modal.selection(&self.modal_ctx())
                || step.effect.is_some()
                || !matches!(step.next, Next::Stay);
            self.modal = Some(modal);
            self.apply_step(step);
            return was_dragging || changed;
        }
        if let Some(mut stroke) = self.pointer.take_stroke() {
            let point = if region == Some(Region::Preview) {
                self.source_point(geometry, mouse.column, mouse.row)
            } else {
                None
            };
            let brush = self.brush.controls;
            let mut centers = Vec::new();
            stroke
                .stroke
                .advance(point, brush, |point| centers.push(point));
            let painted = !centers.is_empty();
            if painted {
                self.document.paint(stroke.index, |map| {
                    for point in centers {
                        brush.dab(map, point);
                    }
                });
            }
            self.pointer.set_stroke(stroke);
            return painted;
        }
        let len = self.document.layers().len();
        let hit = match (region, action) {
            (
                Some(Region::Layers | Region::LayerVisibility),
                Some(ListAction::Click(row) | ListAction::Drag(row)),
            ) => Some(row),
            _ => None,
        };
        if let Some(mut drag) = active_drag {
            if let Some(to) = hit.and_then(|row| self.layer_index(row))
                && to != drag.index
            {
                self.document.move_layer(drag.index, to);
                drag.index = to;
                drag.moved = true;
                self.select_layer_row(to);
                self.pointer.set_layer(drag);
                return true;
            }
            self.pointer.set_layer(drag);
            return false;
        }
        if !matches!(mouse.kind, PointerKind::Drag(_))
            && let Some(focus) = region.and_then(Region::panel_focus)
        {
            self.pointer.clear_preview();
            let interacting = matches!(
                mouse.kind,
                PointerKind::Down(PointerButton::Left)
                    | PointerKind::ScrollUp
                    | PointerKind::ScrollDown
            );
            let changed_focus = interacting && self.focus != focus;
            if interacting {
                self.focus = focus;
            }
            let outcome = match focus {
                Focus::Parameters => self.panel.act(action, &GROUP_LENS),
                Focus::Brush => self
                    .brush
                    .picker
                    .act(action, crate::brush::BrushRow::ALL.len()),
                Focus::Layers => {
                    let before = self.layers.selected(len);
                    let outcome = self.layers.act(action, len);
                    if outcome != Outcome::Ignored
                        && self.source_path().is_some()
                        && mouse.kind == PointerKind::Down(PointerButton::Left)
                        && let Some(index) = hit.and_then(|row| self.layer_index(row))
                    {
                        if region == Some(Region::LayerVisibility) {
                            self.toggle_layer(index);
                        } else {
                            if before != hit {
                                self.select_layer(index, false);
                            }
                            self.pointer.set_layer(LayerDrag {
                                index,
                                moved: false,
                                toggle: !changed_focus && before == hit,
                            });
                        }
                    }
                    outcome
                }
                Focus::Preview => unreachable!(),
            };
            let outcome = if changed_focus && matches!(outcome, Outcome::Submit(_)) {
                Outcome::Consumed
            } else {
                outcome
            };
            if focus == Focus::Parameters
                && let Outcome::Submit(i) = outcome
                && let Some(modal) = Modal::dropdown(Setting::ALL[i], &self.settings)
            {
                self.show_modal(modal);
            }
            return was_dragging || changed_focus || outcome != Outcome::Ignored;
        }
        if self.source_path().is_none() {
            self.pointer.clear_preview();
            return was_dragging;
        }
        if self.brush.active {
            if mouse.kind == PointerKind::Down(PointerButton::Left)
                && region == Some(Region::Preview)
                && let Some(point) = self.source_point(geometry, mouse.column, mouse.row)
            {
                return self.start_stroke(point);
            }
            let minimap = matches!(region, Some(Region::Minimap | Region::MinimapBorder));
            if matches!(
                mouse.kind,
                PointerKind::Down(PointerButton::Left) | PointerKind::Drag(PointerButton::Left)
            ) && !minimap
                && !self.pointer.is_minimap_drag()
            {
                self.pointer.clear_preview();
                return false;
            }
        }
        let before = (self.view.viewport.x, self.view.viewport.y);
        let prev = self.pointer.take_preview();
        let point = (mouse.column, mouse.row);
        if !geometry.overflows()
            || !matches!(
                region,
                Some(Region::Preview | Region::Minimap | Region::MinimapBorder)
            )
        {
            if let Some(drag) = prev.filter(|drag| {
                drag.minimap
                    && geometry.overflows()
                    && matches!(mouse.kind, PointerKind::Drag(PointerButton::Left))
            }) {
                self.pointer.set_preview(drag);
            }
            return was_dragging;
        }
        let (dx, dy) =
            geometry
                .zoom
                .dots_per_cell(geometry.grid, geometry.area, geometry.cell_aspect);
        let (sx, sy) = ((dx * 6.0).round() as i64, (dy * 6.0).round() as i64);
        match mouse.kind {
            PointerKind::Down(PointerButton::Left) | PointerKind::Drag(PointerButton::Left) => {
                if region == Some(Region::Minimap)
                    && !(matches!(mouse.kind, PointerKind::Drag(_))
                        && prev.is_some_and(|drag| !drag.minimap))
                {
                    self.view.viewport.center_on_minimap(point, geometry);
                    self.pointer.set_preview(Drag {
                        point,
                        origin: geometry.origin,
                        moved: false,
                        minimap: true,
                    });
                } else if matches!(mouse.kind, PointerKind::Down(_))
                    && region == Some(Region::MinimapBorder)
                {
                    return was_dragging;
                } else if matches!(mouse.kind, PointerKind::Drag(_))
                    && let Some(drag) = prev.filter(|drag| drag.minimap)
                {
                    self.pointer.set_preview(drag);
                } else {
                    let mut drag = Drag {
                        point,
                        origin: geometry.origin,
                        moved: false,
                        minimap: false,
                    };
                    if matches!(mouse.kind, PointerKind::Drag(_))
                        && let Some(anchor) = prev
                    {
                        drag = anchor;
                        let (x, y) = drag.point;
                        let anchored = PreviewGeometry {
                            origin: drag.origin,
                            ..*geometry
                        };
                        let before = (self.view.viewport.x, self.view.viewport.y);
                        self.view.viewport.pan(
                            (f64::from(i32::from(x) - i32::from(mouse.column)) * dx).round() as i64,
                            (f64::from(i32::from(y) - i32::from(mouse.row)) * dy).round() as i64,
                            &anchored,
                        );
                        drag.moved |= before != (self.view.viewport.x, self.view.viewport.y);
                    }
                    self.pointer.set_preview(drag);
                }
            }
            PointerKind::ScrollUp => self.view.viewport.pan(0, -sy, geometry),
            PointerKind::ScrollDown => self.view.viewport.pan(0, sy, geometry),
            // Trackpads send horizontal swipes as sideways scrolls.
            PointerKind::ScrollLeft => self.view.viewport.pan(-sx, 0, geometry),
            PointerKind::ScrollRight => self.view.viewport.pan(sx, 0, geometry),
            _ => {}
        }
        before != (self.view.viewport.x, self.view.viewport.y) || was_dragging != self.dragging()
    }
}

#[cfg(test)]
pub(super) fn mouse_event(kind: PointerKind, column: u16, row: u16) -> Pointer {
    Pointer {
        kind,
        column,
        row,
        modifiers: crate::input::Modifiers::NONE,
    }
}
