//! Mouse input routing, preview and minimap drags, brush strokes, and layer reordering.

use super::{App, Focus};
use crate::{
    brush::{BrushRow, Stroke},
    document::ExposureMap,
    modal::{Modal, Next},
    settings::{GROUP_LENS, Setting},
    viewport::PreviewGeometry,
};
use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use rthid_widgets::Outcome;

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

impl App {
    /// Whether a left mouse drag has panned the preview.
    pub fn dragging(&self) -> bool {
        self.last_drag.is_some_and(|drag| drag.moved)
    }

    /// Ends a layer reorder when an unrelated terminal event arrives.
    ///
    /// Returns whether the drag moved a layer, which needs a redraw before the
    /// panel accepts clicks again.
    pub(crate) fn end_layer_drag(&mut self) -> bool {
        if !self.layer_drag.take().is_some_and(|drag| drag.moved) {
            return false;
        }
        // Drag hits follow row positions, so only later clicks see a stale layout.
        self.layers.invalidate();
        true
    }

    /// Ends the current exposure stroke before unrelated input changes its context.
    pub(crate) fn end_stroke(&mut self) {
        if let Some(painting) = self.stroke.take() {
            self.document.commit_stroke(painting.index, painting.before);
        }
    }

    pub(super) fn source_point(
        &self,
        geometry: &PreviewGeometry,
        column: u16,
        row: u16,
    ) -> Option<(f64, f64)> {
        if geometry
            .minimap
            .is_some_and(|map| map.frame.contains((column, row).into()))
        {
            return None;
        }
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
        let brush = self.brush;
        self.document.paint(index, |map| brush.dab(map, point));
        self.stroke = Some(Painting {
            stroke: Stroke::new(point, brush),
            index,
            before,
        });
        self.last_drag = None;
        true
    }

    /// Routes mouse input and reports whether the display needs redrawing.
    pub fn handle_mouse(
        &mut self,
        mouse: MouseEvent,
        geometry: &PreviewGeometry,
        layout: &crate::ui::Layout,
    ) -> bool {
        let mut ended = false;
        if mouse.kind != MouseEventKind::Drag(MouseButton::Left) {
            if mouse.kind == MouseEventKind::Up(MouseButton::Left)
                && let Some(drag) = self.layer_drag
                && !drag.moved
                && drag.toggle
            {
                self.select_layer(drag.index, true);
                ended = true;
            }
            self.end_stroke();
            let moved = self.end_layer_drag();
            if moved && mouse.kind != MouseEventKind::Up(MouseButton::Left) {
                // A lost release: handle this event too, and redraw for the reorder.
                self.handle_mouse(mouse, geometry, layout);
                return true;
            }
            ended |= moved;
        }
        if ended {
            return true;
        }
        let active_drag = self.layer_drag.take();
        let was_dragging = self.dragging();
        if self.keys_open {
            self.last_drag = None;
            return was_dragging;
        }
        if let Some(mut modal) = self.modal.take() {
            self.last_drag = None;
            let ctx = self.modal_ctx();
            let before = modal.selection(&ctx);
            let step = modal.handle_mouse(mouse, ctx);
            let changed = before != modal.selection(&self.modal_ctx())
                || step.effect.is_some()
                || !matches!(step.next, Next::Stay);
            self.modal = Some(modal);
            self.apply_step(step);
            return was_dragging || changed;
        }
        if let Some(mut stroke) = self.stroke.take() {
            let point = self.source_point(geometry, mouse.column, mouse.row);
            let brush = self.brush;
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
            self.stroke = Some(stroke);
            return painted;
        }
        let position = (mouse.column, mouse.row).into();
        let len = self.document.layers().len();
        let hit = self.layers.row_at(position, len);
        if let Some(mut drag) = active_drag {
            if let Some(to) = hit.and_then(|row| self.layer_index(row))
                && to != drag.index
            {
                self.document.move_layer(drag.index, to);
                drag.index = to;
                drag.moved = true;
                self.select_layer_row(to);
                self.layer_drag = Some(drag);
                return true;
            }
            self.layer_drag = Some(drag);
            return false;
        }
        if !geometry.area.contains(position) && !matches!(mouse.kind, MouseEventKind::Drag(_)) {
            for (area, focus) in [
                (layout.parameters, Focus::Parameters),
                (layout.brush, Focus::Brush),
                (layout.layers, Focus::Layers),
            ] {
                if !area.contains(position) {
                    continue;
                }
                self.last_drag = None;
                let interacting = matches!(
                    mouse.kind,
                    MouseEventKind::Down(MouseButton::Left)
                        | MouseEventKind::ScrollUp
                        | MouseEventKind::ScrollDown
                );
                let changed_focus = interacting && self.focus != focus;
                if interacting {
                    self.focus = focus;
                }
                let outcome = match focus {
                    Focus::Parameters => self.panel.handle_mouse(mouse, &GROUP_LENS),
                    Focus::Brush => self.brush_picker.handle_mouse(mouse, BrushRow::ALL.len()),
                    Focus::Layers => {
                        let before = self.layers.selected(len);
                        let outcome = self.layers.handle_mouse(mouse, len);
                        if outcome != Outcome::Ignored
                            && self.source_path().is_some()
                            && mouse.kind == MouseEventKind::Down(MouseButton::Left)
                            && let Some(index) = hit.and_then(|row| self.layer_index(row))
                        {
                            // ui::layer_group draws the mark after ListPicker's two-column prefix.
                            if mouse.column == layout.layers.x + 3 {
                                self.toggle_layer(index);
                            } else {
                                if before != hit {
                                    self.select_layer(index, false);
                                }
                                self.layer_drag = Some(LayerDrag {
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
        }
        if self.source_path().is_none() {
            self.last_drag = None;
            return was_dragging;
        }
        if self.brush_on {
            if mouse.kind == MouseEventKind::Down(MouseButton::Left)
                && let Some(point) = self.source_point(geometry, mouse.column, mouse.row)
            {
                return self.start_stroke(point);
            }
            let minimap = geometry
                .minimap
                .is_some_and(|map| map.frame.contains((mouse.column, mouse.row).into()));
            if matches!(
                mouse.kind,
                MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Drag(MouseButton::Left)
            ) && !minimap
                && !self.last_drag.is_some_and(|drag| drag.minimap)
            {
                self.last_drag = None;
                return false;
            }
        }
        let before = (self.viewport.x, self.viewport.y);
        let prev = self.last_drag.take();
        let point = (mouse.column, mouse.row);
        if !geometry.overflows() || !geometry.area.contains(point.into()) {
            self.last_drag = prev.filter(|drag| {
                drag.minimap
                    && geometry.overflows()
                    && matches!(mouse.kind, MouseEventKind::Drag(MouseButton::Left))
            });
            return was_dragging;
        }
        let (dx, dy) =
            geometry
                .zoom
                .dots_per_cell(geometry.grid, geometry.area, geometry.cell_aspect);
        let (sx, sy) = ((dx * 6.0).round() as i64, (dy * 6.0).round() as i64);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Drag(MouseButton::Left) => {
                if let Some(minimap) = geometry.minimap
                    && minimap.map.contains(point.into())
                    && !(matches!(mouse.kind, MouseEventKind::Drag(_))
                        && prev.is_some_and(|drag| !drag.minimap))
                {
                    self.viewport.center_on_minimap(point, geometry);
                    self.last_drag = Some(Drag {
                        point,
                        origin: geometry.origin,
                        moved: false,
                        minimap: true,
                    });
                } else if matches!(mouse.kind, MouseEventKind::Down(_))
                    && geometry
                        .minimap
                        .is_some_and(|minimap| minimap.frame.contains(point.into()))
                {
                    return was_dragging;
                } else if matches!(mouse.kind, MouseEventKind::Drag(_))
                    && prev.is_some_and(|drag| drag.minimap)
                {
                    self.last_drag = prev;
                } else {
                    let mut drag = Drag {
                        point,
                        origin: geometry.origin,
                        moved: false,
                        minimap: false,
                    };
                    if matches!(mouse.kind, MouseEventKind::Drag(_))
                        && let Some(anchor) = prev
                    {
                        drag = anchor;
                        let (x, y) = drag.point;
                        let anchored = PreviewGeometry {
                            origin: drag.origin,
                            ..*geometry
                        };
                        let before = (self.viewport.x, self.viewport.y);
                        self.viewport.pan(
                            (f64::from(i32::from(x) - i32::from(mouse.column)) * dx).round() as i64,
                            (f64::from(i32::from(y) - i32::from(mouse.row)) * dy).round() as i64,
                            &anchored,
                        );
                        drag.moved |= before != (self.viewport.x, self.viewport.y);
                    }
                    self.last_drag = Some(drag);
                }
            }
            MouseEventKind::ScrollUp => self.viewport.pan(0, -sy, geometry),
            MouseEventKind::ScrollDown => self.viewport.pan(0, sy, geometry),
            // Trackpads send horizontal swipes as sideways scrolls.
            MouseEventKind::ScrollLeft => self.viewport.pan(-sx, 0, geometry),
            MouseEventKind::ScrollRight => self.viewport.pan(sx, 0, geometry),
            _ => {}
        }
        before != (self.viewport.x, self.viewport.y) || was_dragging != self.dragging()
    }
}

#[cfg(test)]
pub(super) fn mouse_event(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: ratatui::crossterm::event::KeyModifiers::NONE,
    }
}
