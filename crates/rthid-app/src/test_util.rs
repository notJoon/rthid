//! Access to core state for terminal interaction tests.

use crate::{
    app::App,
    document::Document,
    grid::GridCache,
    input::{Key, KeyCode, Modifiers},
    modal::{Confirm, Ctx, Editor, Modal},
    selection::Row,
    settings::{Preset, Setting},
};
use image::RgbaImage;
use rthid_io::dir::Entry;
use rthid_io::io::Job;
use std::{path::PathBuf, sync::Arc};

impl App {
    /// Supplies directory entries to the open dialog if it is still open.
    pub fn test_set_listing(&mut self, dir: PathBuf, entries: Vec<Entry>) {
        self.set_listing(dir, entries)
    }
}

impl Modal {
    /// Opens a path field while the event loop loads the starting directory.
    /// `generation` tells this dialog apart from earlier ones for late IO results.
    pub fn test_open_file(start: PathBuf, generation: u64) -> Self {
        Self::open_file(start, generation)
    }
}

impl Editor {
    /// Captures the preview before showing an editable draft.
    pub fn test_new(ctx: &Ctx<'_>, draft: Preset) -> Self {
        Self::new(ctx, draft)
    }
}

impl GridCache {
    /// Borrows the screen preview for allocation checks.
    pub fn test_blurred(&self) -> Option<crate::grid::BlurPreview<'_>> {
        self.blurred()
    }

    /// Materializes the blurred image for raster export.
    pub fn test_blurred_png(&self) -> Option<Arc<RgbaImage>> {
        self.blurred_png()
    }
}

impl Document {
    /// Adds a named layer to a terminal fixture.
    pub fn test_add_layer(&mut self, name: String) -> usize {
        self.add_layer(name)
    }

    /// Records a single exposure edit in layer history.
    pub fn test_stroke(&mut self, index: usize, x: u32, y: u32, delta: i16) {
        let before = self.layers()[index].exposure.clone();
        self.paint(index, |map| map.add(x, y, delta));
        self.commit_stroke(index, before);
    }

    /// Restores the previous exposure in a fixture.
    pub fn test_undo(&mut self, index: usize) -> bool {
        self.undo(index)
    }

    /// Changes visibility when the layer exists.
    pub fn test_set_visible(&mut self, index: usize, visible: bool) {
        self.set_visible(index, visible)
    }

    /// Sets or clears selection, ignoring invalid indices.
    pub fn test_select(&mut self, index: Option<usize>) {
        self.select(index)
    }
}

/// Postcard dimensions used by the template display fixture.
pub const POSTCARD: crate::settings::Card = crate::settings::CARDS[6];

impl Confirm {
    /// Builds the question and choices shown by a fixture.
    pub fn test_question(message: &str, action: &'static str, detail: Option<&str>) -> Self {
        let question = Self::new(message).action_label(action);
        match detail {
            Some(detail) => question.detail(detail),
            None => question,
        }
    }
}

/// Selects a parameter by its setting.
pub fn select(app: &mut App, setting: Setting) {
    app.panel.select(Row::Item(
        Setting::ALL.iter().position(|&row| row == setting).unwrap(),
    ));
}

/// Starts an image fixture with the given parameter selected.
pub fn app_at(setting: Setting) -> App {
    let mut app = App::builtin(RgbaImage::new(4, 4), None);
    select(&mut app, setting);
    app
}

/// Drains queued jobs in submission order.
pub fn jobs(app: &mut App) -> Vec<Job> {
    app.take_jobs().into_iter().map(|(job, _)| job).collect()
}

/// Creates an unmodified press.
pub fn key(code: KeyCode) -> Key {
    Key::new(code, Modifiers::NONE)
}

/// Open picker with a parent, an album and a photo.
pub fn listed_open_file() -> Modal {
    let mut modal = Modal::open_file(PathBuf::from("/images"), 1);
    let Modal::OpenFile(picker) = &mut modal else {
        unreachable!()
    };
    picker.set_listing(
        PathBuf::from("/images"),
        vec![
            Entry {
                file_name: "..".into(),
                name: "..".into(),
                dir: true,
            },
            Entry {
                file_name: "album".into(),
                name: "album".into(),
                dir: true,
            },
            Entry {
                file_name: "photo.png".into(),
                name: "photo.png".into(),
                dir: false,
            },
        ],
    );
    modal
}
