//! Keyboard routing, paste handling, key reference overlay, brush controls, and setting edits.

use super::{App, Focus};
use crate::input::{Key, KeyCode, KeyKind, Modifiers};
use crate::modal::Confirm;
use crate::selection::{Outcome, Row, Selection};
use crate::{
    brush::{Brush, BrushRow},
    modal::{Effect, Modal, Next, Step},
    settings::{Setting, Settings, Template},
    store::Change,
    view::View,
    viewport::{PreviewGeometry, Zoom},
};
use std::time::{SystemTime, UNIX_EPOCH};

/// Open keyboard/mouse reference overlay state. Absent when closed.
#[derive(Default)]
pub struct KeyOverlay {
    /// Whether the overlay shows every region instead of only the focused one.
    pub all: bool,
}

impl KeyOverlay {
    /// Handles overlay navigation and toggle keys and returns `false` when Esc closes it.
    fn handle_key(&mut self, key: Key) -> bool {
        if key.modifiers.command() {
            return true;
        }
        match key.code {
            KeyCode::Esc => return false,
            KeyCode::Char('?') => {
                self.all = !self.all;
            }
            _ => {}
        }
        true
    }
}

/// Source pixel exposure brush controls, toggle state, and sidebar cursor.
pub struct BrushState {
    /// Current brush parameters, independent of undo history.
    pub controls: Brush,
    /// Whether left preview drags paint exposure.
    pub active: bool,
    /// Cursor over the brush sidebar rows.
    pub cursor: Selection,
}

impl Default for BrushState {
    fn default() -> Self {
        Self {
            controls: Brush::default(),
            active: false,
            cursor: Selection::new(0),
        }
    }
}

impl BrushState {
    /// Returns the control under the Brush cursor.
    pub(crate) fn selected_row(&self) -> Option<BrushRow> {
        self.cursor
            .selected(BrushRow::ALL.len())
            .map(|index| BrushRow::ALL[index])
    }

    /// Handles brush sidebar navigation and control adjustment keys.
    fn handle_key(&mut self, key: Key) -> bool {
        if self.cursor.handle_key(key, BrushRow::ALL.len()) != Outcome::Ignored {
            return true;
        }
        let Some(row) = self.selected_row() else {
            return false;
        };
        let direction = match key.code {
            KeyCode::Char('d') => Some(0),
            KeyCode::Left | KeyCode::Char('h') => Some(-1),
            KeyCode::Right | KeyCode::Char('l') => Some(1),
            _ => None,
        };
        let Some(direction) = direction else {
            return false;
        };
        row.adjust(&mut self.controls, direction);
        true
    }
}

/// Preview navigation and view toggle actions resolved from keys.
enum PreviewKey {
    ToggleOriginal,
    ToggleMass,
    ToggleLife,
    ToggleMinimap,
    ToggleMinimapMass,
    Zoom(Zoom),
    Pan(i64, i64),
}

/// How a frontend finishes dispatching pasted text.
#[derive(Debug, PartialEq, Eq)]
pub enum Paste {
    /// Insert at the active cursor and submit the complete value.
    Insert,
    /// Reset the cursor to the end of the replacement path.
    Replaced,
    /// Redraw when the paste changed application state.
    Handled(bool),
}

impl App {
    /// Fields a frontend displays together, including those behind a confirmation.
    pub fn text_fields(&self) -> [Option<crate::modal::TextField<'_>>; 2] {
        self.modal.as_ref().map_or([None, None], Modal::fields)
    }

    /// Field currently accepting text input.
    pub fn text_field(&self) -> Option<crate::modal::TextField<'_>> {
        self.modal.as_ref()?.text_field()
    }

    /// Replaces the active field, ends any gesture and clears the notice.
    pub fn set_text(&mut self, text: String) -> bool {
        if !self.set_pasted_text(text) {
            return false;
        }
        self.pointer
            .end_active(&mut self.document, &mut self.layers);
        self.notice = None;
        true
    }

    /// Replaces a pasted field value while preserving its notice.
    pub fn set_pasted_text(&mut self, text: String) -> bool {
        self.modal
            .as_mut()
            .is_some_and(|modal| modal.set_text(text))
    }

    fn end_gestures(&mut self) -> bool {
        let stroke = self.pointer.has_stroke();
        self.pointer
            .end_active(&mut self.document, &mut self.layers)
            || stroke
    }

    /// Routes a drop to the path field or image loader and leaves ordinary insertion to the editor.
    pub fn paste(&mut self, text: &str) -> Paste {
        let changed = self.end_gestures();
        let closed = self.keys.take().is_some();
        if let Some(field) = self.text_field() {
            if matches!(field.id, crate::modal::FieldId::Path(_))
                && let Some(path) = rthid_io::paste::dropped_path(text)
            {
                self.set_pasted_text(crate::modal::initial_text(
                    &path.to_string_lossy(),
                    field.max,
                ));
                return Paste::Replaced;
            }
            return Paste::Insert;
        }
        if self.modal.is_none()
            && let Some(path) = rthid_io::paste::dropped_path(text)
        {
            self.request_open(path, None);
            return Paste::Handled(true);
        }
        Paste::Handled(changed || closed || self.modal.is_some())
    }

    pub(super) fn apply_step(&mut self, mut step: Step) {
        if matches!(self.modal, Some(Modal::Confirm { .. })) && step.effect.is_some() {
            match std::mem::replace(&mut step.next, Next::Stay) {
                Next::Stay => {}
                Next::Close => self.modal = None,
                Next::Replace(modal) => self.show_modal(modal),
            }
        }
        if let Some(effect) = step.effect {
            self.notice = None;
            if let Err(error) = self.apply(effect) {
                self.set_notice(error);
                return;
            }
        }
        match step.next {
            Next::Stay => {}
            Next::Close => self.modal = None,
            Next::Replace(modal) => self.show_modal(modal),
        }
    }

    /// Handles global zoom and focus keys, then preview panning or parameter edits.
    pub fn handle_key(&mut self, key: Key, geometry: &PreviewGeometry) -> bool {
        let gestures = self.end_gestures();
        if key.kind == KeyKind::Release {
            return gestures;
        }
        if key.modifiers.control && key.code == KeyCode::Char('c') {
            self.quit = true;
            return true;
        }
        let cleared = self.notice.take().is_some();
        let changed = cleared || gestures;
        if let Some(keys) = &mut self.keys {
            if !keys.handle_key(key) {
                self.keys = None;
            }
            return true;
        }
        if key.modifiers == Modifiers::CONTROL && key.code == KeyCode::Char('s') {
            if self.modal.is_none() {
                self.request_session_save();
            }
            return true;
        }
        if key.modifiers == Modifiers::CONTROL && matches!(key.code, KeyCode::Char('z' | 'y')) {
            if self.modal.is_none() {
                self.layer_history(key.code == KeyCode::Char('y'));
            }
            return true;
        }
        if key.modifiers.command() {
            return changed;
        }
        if let Some(mut modal) = self.modal.take() {
            let step = modal.handle_key(key, self.modal_ctx());
            self.modal = Some(modal);
            self.apply_step(step);
            return true;
        }
        if key.code == KeyCode::Char('?') {
            self.keys = Some(KeyOverlay::default());
            self.pointer.clear_preview();
            return true;
        }
        if matches!(key.code, KeyCode::Char('o' | 'E')) {
            let start = self.picker_start_dir();
            if key.code == KeyCode::Char('E') {
                let Some(source) = self
                    .sessions
                    .dir()
                    .or_else(|| self.source_path())
                    .map(std::path::Path::to_path_buf)
                else {
                    self.set_notice("open an image to export".into());
                    return true;
                };
                let generation = self.outbox.next_token();
                self.show_modal(Modal::export_file(
                    start.clone(),
                    generation,
                    source,
                    self.settings.card,
                ));
            } else {
                self.open_dialog(start.clone());
            }
            self.request_list(start);
            return true;
        }
        if key.code == KeyCode::Char('P') {
            self.show_modal(Modal::presets(&self.settings, &self.library.palettes));
            return true;
        }
        if key.code == KeyCode::Char('T') {
            self.show_modal(Modal::templates());
            return true;
        }
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
            self.focus = self.focus.cycle(key.code == KeyCode::BackTab);
            return true;
        }
        if key.code == KeyCode::Char('b') {
            if self.source_path().is_some() {
                self.brush.active = !self.brush.active;
                self.pointer.clear_preview();
            }
            return true;
        }
        if key.code == KeyCode::Char('B') {
            if self.source_path().is_some() {
                BrushRow::Mode.adjust(&mut self.brush.controls, 1);
            }
            return true;
        }
        if self.handle_layer_key(key.code) {
            return true;
        }
        let preview_key = self.preview_key(key.code, geometry);
        if self.source_path().is_none() && preview_key.is_some() {
            return true;
        }
        // Esc leaves preview focus. Only q or Ctrl+C exits.
        if key.code == KeyCode::Esc {
            if self.focus == Focus::Preview {
                self.focus = Focus::Parameters;
            }
            return true;
        }
        if let Some(preview_key) = preview_key {
            match preview_key {
                PreviewKey::ToggleOriginal => self.view.toggle_dithered(),
                PreviewKey::ToggleMass => self.view.toggle_mass(),
                PreviewKey::ToggleLife => self.preview.life.toggle(),
                PreviewKey::ToggleMinimap => self.view.viewport.toggle_minimap(geometry),
                PreviewKey::ToggleMinimapMass => {
                    self.view.mass_minimap = !self.view.mass_minimap;
                }
                PreviewKey::Zoom(zoom) => {
                    self.view.viewport.set_zoom(zoom, geometry);
                    self.pointer.clear_preview();
                }
                PreviewKey::Pan(dx, dy) => self.view.viewport.pan(dx, dy, geometry),
            }
            return true;
        }
        if self.focus == Focus::Brush && self.brush.handle_key(key) {
            return true;
        }
        if self.focus == Focus::Layers
            && self.layers.handle_key(key, self.document.layers().len()) != Outcome::Ignored
        {
            return true;
        }
        if self.focus == Focus::Parameters {
            match self.handle_panel_key(key) {
                Outcome::Ignored => {}
                Outcome::Submit(i) => {
                    let setting = Setting::ALL[i];
                    if let Some(modal) = Modal::dropdown(setting, &self.settings) {
                        self.show_modal(modal);
                        return true;
                    }
                    // Enter picks a new seed on an active Seed row. The clock is read only
                    // here, Settings decides the seed and the engine stays deterministic.
                    let entropy = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_nanos() as u64;
                    self.apply_setting(setting, self.settings.reseeded(setting, entropy));
                    return true;
                }
                Outcome::Consumed | Outcome::Cancel => return true,
            }
        }
        match key.code {
            KeyCode::Char('q') => {
                if self.modified() {
                    self.confirm(
                        Confirm::new("Discard unsaved changes?")
                            .detail("Edits since the last Ctrl+S will be lost.")
                            .action_label("discard changes"),
                        Effect::Quit,
                    );
                } else {
                    self.quit = true;
                }
            }
            KeyCode::Char('f') => self.edit_settings(|s| s.flip = !s.flip),
            KeyCode::Char('r') => self.edit_settings(|s| s.rotation = s.rotation.cw()),
            KeyCode::Char('R') => self.edit_settings(|s| s.rotation = s.rotation.ccw()),
            KeyCode::Char('d') if self.focus == Focus::Parameters => {
                let Some(setting) = self.selected_setting() else {
                    return true;
                };
                let next = self.settings.with_default(setting, &self.library.palettes);
                self.set_settings_or_notice(next, self.view.mode);
            }
            KeyCode::Left | KeyCode::Char('h') if self.focus == Focus::Parameters => {
                self.adjust(-1)
            }
            KeyCode::Right | KeyCode::Char('l') if self.focus == Focus::Parameters => {
                self.adjust(1)
            }
            _ => return changed,
        }
        true
    }

    fn handle_panel_key(&mut self, key: Key) -> Outcome<usize> {
        if !matches!(
            key.code,
            KeyCode::Up | KeyCode::Down | KeyCode::Char('k' | 'j')
        ) {
            return self.panel.handle_key(key);
        }
        // Inactive rows are skipped here, not in Outline. Move this into the widget if another list needs disabled rows.
        let start = self.panel.selected();
        loop {
            let before = self.panel.selected();
            let outcome = self.panel.handle_key(key);
            let after = self.panel.selected();
            if after == before {
                if let Some(row) = start {
                    self.panel.select(row);
                }
                return outcome;
            }
            if !matches!(after, Some(Row::Item(i)) if !Setting::ALL[i].is_active(&self.settings)) {
                return outcome;
            }
        }
    }

    fn preview_key(&self, code: KeyCode, geometry: &PreviewGeometry) -> Option<PreviewKey> {
        match code {
            KeyCode::Char(' ') => Some(PreviewKey::ToggleOriginal),
            KeyCode::Char('a') => Some(PreviewKey::ToggleMass),
            KeyCode::Char('G') if self.can_toggle_life() => Some(PreviewKey::ToggleLife),
            KeyCode::Char('m') => Some(PreviewKey::ToggleMinimap),
            KeyCode::Char('M') => Some(PreviewKey::ToggleMinimapMass),
            KeyCode::Char('0') => Some(PreviewKey::Zoom(Zoom::Fit)),
            KeyCode::Char('+' | '=' | '-') => Some(PreviewKey::Zoom(self.view.viewport.zoom.step(
                code != KeyCode::Char('-'),
                geometry.grid,
                geometry.area,
                geometry.units,
            ))),
            _ if self.focus == Focus::Preview => {
                pan_delta(code, geometry.visible, geometry.pan_step())
                    .map(|(dx, dy)| PreviewKey::Pan(dx, dy))
            }
            _ => None,
        }
    }

    pub(super) fn apply(&mut self, effect: Effect) -> Result<(), String> {
        match effect {
            Effect::Choose(setting, index) => {
                self.apply_setting(setting, self.settings.with_choice(setting, index));
            }
            Effect::Quit => self.quit = true,
            Effect::RemoveLayer { index } => {
                self.document.remove_layer(index);
                self.layers.invalidate();
                if let Some(index) = self.document.selected() {
                    self.select_layer_row(index);
                } else {
                    self.layers.select(0);
                }
            }
            Effect::OpenConfirmed(path, dir) => self.start_open(path, dir),
            Effect::OpenLoaded(loaded) => loaded.apply(self),
            Effect::SaveSession { dir } => self.save_session(dir),
            Effect::Export { path, format, dpi } => self.write_export(path, format, dpi, false)?,
            Effect::OverwriteExport(path, format, dpi) => {
                self.write_export(path, format, dpi, true)?
            }
            Effect::Open(path, dir) => self.request_open(path, Some(dir)),
            Effect::ListDir(path) => self.request_list(path),
            Effect::Notice(message) => {
                self.set_notice(message);
            }
            Effect::Preview(settings) => {
                self.set_settings(settings, self.view.edit_mode())?;
            }
            Effect::Restore { settings, view } => {
                self.set_settings(settings, view)?;
            }
            Effect::SavePreset { preset, base } => {
                let settings = base.with_preset(&preset);
                self.library.commit(Change::UpsertPreset(preset))?;
                self.set_settings(settings, self.view.edit_mode())?;
            }
            Effect::RemovePreset(name) => self.library.commit(Change::RemovePreset(name))?,
            Effect::SaveTemplate(name) => {
                let template = Template::capture(name, &self.settings);
                self.library.commit(Change::UpsertTemplate(template))?;
            }
            Effect::RemoveTemplate(name) => self.library.commit(Change::RemoveTemplate(name))?,
        }
        Ok(())
    }

    pub(super) fn adjust(&mut self, direction: i32) {
        let Some(setting) = self.selected_setting() else {
            return;
        };
        let next = self
            .settings
            .adjusted(setting, direction, &self.library.palettes);
        self.apply_setting(setting, next);
    }

    fn edit_settings(&mut self, edit: impl FnOnce(&mut Settings)) {
        let mut next = self.settings.clone();
        edit(&mut next);
        self.set_settings_or_notice(next, self.view.mode);
    }

    pub(super) fn set_settings(&mut self, settings: Settings, view: View) -> Result<(), String> {
        settings.dimensions(self.source_size())?;
        self.settings = settings;
        self.resize_viewports(self.preview.area());
        self.view.mode = view;
        Ok(())
    }

    fn set_settings_or_notice(&mut self, settings: Settings, view: View) {
        if let Err(error) = self.set_settings(settings, view) {
            self.set_notice(error);
        }
    }

    // Enter and arrow keys share the preview rule and preserve it for rejected edits.
    // The mass study stays selected because palette edits recolor its tones.
    fn apply_setting(&mut self, setting: Setting, next: Settings) {
        let view = if next != self.settings && setting.shows_dithered() {
            self.view.edit_mode()
        } else {
            self.view.mode
        };
        self.set_settings_or_notice(next, view);
    }
}

pub(super) fn pan_delta(
    code: KeyCode,
    visible: (u32, u32),
    step: (u32, u32),
) -> Option<(i64, i64)> {
    let page_x = i64::from(
        visible
            .0
            .saturating_sub(step.0.saturating_mul(2))
            .max(step.0),
    );
    let page_y = i64::from(
        visible
            .1
            .saturating_sub(step.1.saturating_mul(2))
            .max(step.1),
    );
    let (sx, sy) = (i64::from(step.0), i64::from(step.1));
    match code {
        KeyCode::Char('H') => Some((-page_x, 0)),
        KeyCode::Char('L') => Some((page_x, 0)),
        KeyCode::Char('K') => Some((0, -page_y)),
        KeyCode::Char('J') => Some((0, page_y)),
        KeyCode::Left | KeyCode::Char('h') => Some((-sx, 0)),
        KeyCode::Right | KeyCode::Char('l') => Some((sx, 0)),
        KeyCode::Up | KeyCode::Char('k') => Some((0, -sy)),
        KeyCode::Down | KeyCode::Char('j') => Some((0, sy)),
        _ => None,
    }
}
