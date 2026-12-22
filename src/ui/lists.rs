//! Retained terminal list views and row hit resolution.

use super::{App, BrushRow, GROUP_LENS, Layout, Region};
use crate::{
    input::{Pointer, PointerButton, PointerKind},
    selection::{ListHit, Selection},
    viewport::PreviewGeometry,
};
use ratatui::{
    layout::{Position, Rect},
    widgets::Block,
};
use rthid_widgets::ListView;

/// Terminal hits belong to one list and row revision.
#[derive(Default)]
pub(super) struct DrawnList {
    /// Scroll and hit data from the last draw.
    pub(super) view: ListView,
    drawn: std::cell::Cell<(u64, u64)>,
}

impl DrawnList {
    /// Resets scrolling for replacement lists.
    pub(super) fn prepare(&self, list: &Selection) -> &ListView {
        if self.drawn.get().0 != list.id {
            self.view.reset_scroll();
        }
        self.drawn.set((list.id, list.revision));
        &self.view
    }
    fn hit(&self, list: &Selection, len: usize, mouse: Pointer) -> Option<ListHit> {
        let pos = Position::new(mouse.x, mouse.y);
        if self.drawn.get() != (list.id, list.revision) || !self.view.contains(pos, len) {
            return None;
        }
        let row = self.view.row_at(pos, len);
        match mouse.kind {
            PointerKind::Down(PointerButton::Left) => row.map(ListHit::Click),
            PointerKind::Drag(PointerButton::Left) => row.map(ListHit::Drag),
            PointerKind::ScrollUp => Some(ListHit::Up),
            PointerKind::ScrollDown => Some(ListHit::Down),
            _ => None,
        }
    }
}

/// Scroll and hit data for the four list regions.
#[derive(Default)]
pub(super) struct Lists {
    /// Visible parameter groups.
    pub(super) panel: DrawnList,
    /// Brush controls.
    pub(super) brush: DrawnList,
    /// Visible document layers.
    pub(super) layers: DrawnList,
    /// Rows in the current dialog.
    pub(super) modal: DrawnList,
}

impl Lists {
    /// Selected parameter row used to position a dropdown.
    pub(super) fn panel_anchor(&self, app: &App, area: Rect) -> Option<Rect> {
        let len = app.panel.rows(&GROUP_LENS).count();
        self.panel.view.selected_row(
            app.panel.cursor.selected(len),
            area,
            Some(&Block::bordered()),
            len,
        )
    }
    /// Resolves the terminal cell before dispatching the gesture.
    pub(super) fn pointer(
        &self,
        app: &mut App,
        mouse: Pointer,
        geometry: &PreviewGeometry,
        layout: &Layout,
    ) -> bool {
        let region = layout.region_at((mouse.x, mouse.y).into(), geometry);
        let action = if let Some(modal) = &app.modal {
            modal.cursor().and_then(|list| {
                self.modal
                    .hit(list, modal.row_count(&app.modal_ctx()), mouse)
            })
        } else {
            match region {
                Some(Region::Parameters) if self.panel.view.matches_groups(&GROUP_LENS) => {
                    self.panel.hit(
                        &app.panel.cursor,
                        app.panel.rows(&GROUP_LENS).count(),
                        mouse,
                    )
                }
                Some(Region::Brush) => {
                    self.brush
                        .hit(&app.brush.cursor, BrushRow::ALL.len(), mouse)
                }
                Some(Region::Layers | Region::LayerVisibility) => {
                    self.layers
                        .hit(&app.layers, app.document.layers().len(), mouse)
                }
                _ => None,
            }
        };
        app.handle_mouse(mouse, geometry, region, action)
    }
}

#[cfg(test)]
mod tests;
