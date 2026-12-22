use super::{
    input::pan_delta,
    mouse::{Drag, LayerDrag, mouse_event},
    *,
};
use crate::input::{Key, KeyCode, KeyKind, Modifiers, PointerButton, PointerKind};
use crate::viewport::Area;
use crate::{
    Format,
    brush::Brush,
    document::ExposureMap,
    modal::{Next, Step},
    session::Session,
    settings::{BUSINESS_CARD, Dither, Rotation, Template, Templates},
    store::Change,
    test_support::{click, drag, key, release},
    view::Pixels,
    viewport::{PreviewGeometry, Viewport, Zoom},
};
use rthid_dither::{dither::Mode, mass::MassOptions};
use rthid_io::io::{Cause as IoCause, IoError, Op as IoOp, Opened, Outcome as IoOutcome};
use std::sync::Arc;

mod brush;
mod documents;
mod export;
mod io;
mod keys;
mod layers;
mod notices;
mod session;
mod settings;
mod viewport;

impl App {
    fn handle_key(&mut self, key: Key, geometry: &PreviewGeometry) {
        self.handle_key_with_limit(key, geometry, 0);
    }

    fn handle_paste(&mut self, text: &str) {
        if let Some(modal) = &mut self.modal {
            modal.set_text(text.to_owned());
        }
        self.finish_paste(text);
    }

    /// Sends pointer input with a preview or minimap target.
    pub(crate) fn mouse_at(
        &mut self,
        kind: PointerKind,
        column: u16,
        row: u16,
        geometry: &PreviewGeometry,
    ) -> bool {
        let pos = (column, row);
        let region = if let Some(map) = geometry.minimap.filter(|m| m.frame.contains(pos)) {
            if map.map.contains(pos) {
                Region::Minimap
            } else {
                Region::MinimapBorder
            }
        } else if geometry.area.contains(pos) {
            Region::Preview
        } else {
            Region::Parameters
        };
        self.handle_mouse(mouse_event(kind, column, row), geometry, Some(region), None)
    }
}

fn business_app(source: RgbaImage, preview_png: Option<PathBuf>) -> App {
    let mut app = App::new(None, preview_png, None, None, Loaded::default());
    app.settings.card = BUSINESS_CARD;
    app.open_image("test.png".into(), source, None);
    app
}

fn opened_photo() -> IoOutcome {
    IoOutcome::Opened(Ok(Opened::Image {
        original: None,
        path: "photo.png".into(),
        image: RgbaImage::new(2, 3),
    }))
}

// Echoes the tag of the newest matching request, as the worker would.
fn done(app: &App, outcome: IoOutcome) -> Done {
    let tag = match outcome {
        IoOutcome::Opened(_) | IoOutcome::Loaded(_) => {
            app.sessions.open_request.as_ref().map_or(0, |r| r.token)
        }
        IoOutcome::Listed(_) => app.dialog().unwrap_or(0),
        IoOutcome::Exported(_) => crate::export::COMPANION_TAG,
        _ => app.outbox.last_token(),
    };
    Done::new(tag, std::time::Duration::ZERO, outcome)
}

// Drains unsaved edits as a save that succeeded would.
fn take_changes(app: &mut App) -> Vec<Change> {
    let changes = app.library.unsaved();
    if !changes.is_empty() {
        let (tag, path, edit) = queued_save(app);
        let text = edit.apply(None).unwrap();
        app.complete(save_done(tag, Ok(rthid_io::io::Updated { path, text })));
    }
    changes
}

fn jobs(app: &mut App) -> Vec<Job> {
    app.take_jobs().into_iter().map(|(job, _)| job).collect()
}

fn ctrl(app: &mut App, c: char) {
    app.handle_key(
        Key::new(KeyCode::Char(c), Modifiers::CONTROL),
        &app.geometry(preview_area()),
    );
}

fn failure(op: rthid_io::io::Op) -> rthid_io::io::IoError {
    rthid_io::io::IoError {
        op,
        path: if op == rthid_io::io::Op::Encode {
            "preview.png"
        } else {
            "failed.png"
        }
        .into(),
        cause: rthid_io::io::Cause::Io(std::io::Error::other("denied")),
    }
}

fn preview_area() -> Area {
    Area::new(1, 1, 10, 5)
}

fn versions(app: &App) -> (u64, u64) {
    (
        app.grid_cache.grid.version(),
        app.grid_cache.dithered.version(),
    )
}

// Compares build versions after applying the key.
fn press(app: &mut App, code: KeyCode) -> bool {
    press_at(app, code, preview_area())
}

fn press_at(app: &mut App, code: KeyCode, area: Area) -> bool {
    let before = versions(app);
    app.handle_key(key(code), &app.geometry(area));
    app.sync(area);
    before != versions(app)
}

fn select(app: &mut App, setting: Setting) {
    app.panel.select(
        Row::Item(Setting::ALL.iter().position(|&row| row == setting).unwrap()),
        &GROUP_LENS,
    );
}

fn app_at(setting: Setting) -> App {
    let mut app = App::builtin(RgbaImage::new(4, 4), None);
    select(&mut app, setting);
    app
}

fn grid_resize_fixture() -> App {
    let mut app = App::builtin(RgbaImage::new(240, 240), None);
    app.settings = Settings::for_pixels(240, 240);
    app
}

fn snapshot(app: &App) -> Session {
    Session {
        source: app.grid_cache.source.clone().unwrap(),
        source_path: app.source_path().unwrap().to_path_buf(),
        original_path: None,
        document: app.document.clone(),
        settings: app.settings.clone(),
        view: app.view.clone(),
    }
}

fn session_completion(tag: u64, dir: &Path, succeeds: bool) -> Done {
    let result = if succeeds {
        Ok(dir.to_path_buf())
    } else {
        Err(rthid_io::io::IoError {
            op: rthid_io::io::Op::Save,
            path: dir.to_path_buf(),
            cause: rthid_io::io::Cause::Io(std::io::Error::other("injected save failure")),
        })
    };
    Done::new(tag, std::time::Duration::ZERO, IoOutcome::Saved(result))
}

// Takes the queued save job with the tag its result echoes.
fn queued_save(app: &mut App) -> (u64, PathBuf, Box<dyn rthid_io::io::Edit>) {
    app.queue_save(Path::new("config.toml"), Instant::now());
    match app.take_jobs().pop() {
        Some((Job::Update { path, edit, .. }, tag)) => (tag, path, edit),
        _ => panic!("save job expected"),
    }
}

fn save_done(tag: u64, result: Result<rthid_io::io::Updated, rthid_io::io::IoError>) -> Done {
    Done::new(tag, std::time::Duration::ZERO, IoOutcome::Updated(result))
}
