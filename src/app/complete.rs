//! Typed IO completions decoded from `rthid_io::io::Done` and applied to `App`.

use super::{App, Notice, Source};
use crate::{
    export::{self, Export, MassExport},
    modal::{Effect, Modal},
    session,
};
use image::RgbaImage;
use rthid_io::{
    dir::Listing,
    io::{
        Cause as IoCause, Done, IoError, Op as IoOp, Opened, Outcome as IoOutcome, Output, Updated,
    },
};
use rthid_widgets::Confirm;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

/// Document payload loaded on the IO worker, ready to replace the editor state.
pub(crate) enum LoadedDocument {
    Image {
        path: PathBuf,
        image: RgbaImage,
        original: Option<Arc<RgbaImage>>,
    },
    Session(Output),
}

impl LoadedDocument {
    pub(crate) fn apply(self, app: &mut App) {
        match self {
            Self::Image {
                path,
                image,
                original,
            } => app.open_image(path, image, original),
            Self::Session(output) => match output.downcast::<session::LoadedSession>() {
                Ok((path, session)) => app.open_session(path, session),
                Err(error) => {
                    app.set_notice(io_notice(&error));
                }
            },
        }
    }
}

pub(super) enum OpenResult {
    Document(LoadedDocument),
    Dir(Listing),
    Err(IoError),
}

pub(super) enum Completion {
    Open {
        tag: u64,
        result: OpenResult,
    },
    List {
        tag: u64,
        result: Result<Listing, IoError>,
    },
    Save {
        tag: u64,
        result: Result<PathBuf, IoError>,
    },
    InteractiveExport(Result<PathBuf, IoError>),
    CompanionExport(Result<PathBuf, IoError>),
    Update {
        tag: u64,
        result: Result<Updated, IoError>,
    },
}

impl From<Done> for Completion {
    fn from(done: Done) -> Self {
        let tag = done.tag;
        match done.outcome {
            IoOutcome::Opened(Ok(Opened::Image {
                path,
                image,
                original,
            })) => Self::Open {
                tag,
                result: OpenResult::Document(LoadedDocument::Image {
                    path,
                    image,
                    original,
                }),
            },
            IoOutcome::Loaded(Ok(output)) => Self::Open {
                tag,
                result: OpenResult::Document(LoadedDocument::Session(output)),
            },
            IoOutcome::Opened(Ok(Opened::Dir(listing))) => Self::Open {
                tag,
                result: OpenResult::Dir(listing),
            },
            IoOutcome::Opened(Err(error)) | IoOutcome::Loaded(Err(error)) => Self::Open {
                tag,
                result: OpenResult::Err(error),
            },
            IoOutcome::Listed(result) => Self::List { tag, result },
            IoOutcome::Saved(result) => Self::Save { tag, result },
            IoOutcome::Exported(result) if tag == export::COMPANION_TAG => {
                Self::CompanionExport(result)
            }
            IoOutcome::Exported(result) => Self::InteractiveExport(result),
            IoOutcome::Updated(result) => Self::Update { tag, result },
        }
    }
}

impl Completion {
    pub(super) fn apply(self, app: &mut App) -> bool {
        match self {
            Self::Open { tag, result } => apply_open(app, tag, result),
            Self::List { tag, result } => apply_list(app, tag, result),
            Self::Save { tag, result } => apply_save(app, tag, result),
            Self::InteractiveExport(result) => apply_interactive_export(app, result),
            Self::CompanionExport(result) => apply_companion_export(app, result),
            Self::Update { tag, result } => apply_update(app, tag, result),
        }
    }
}

fn apply_open(app: &mut App, tag: u64, result: OpenResult) -> bool {
    let Some(request) = app.open_request.take_if(|request| request.token == tag) else {
        return false;
    };
    match result {
        OpenResult::Document(loaded) => {
            if request.dialog.is_some() && request.dialog == app.dialog() {
                app.modal = None;
            }
            if request.state != app.current_state() {
                app.confirm(
                    Confirm::new("Discard unsaved changes?")
                        .detail("Edits made while loading will be lost.")
                        .yes_label("discard changes"),
                    Effect::OpenLoaded(Box::new(loaded)),
                );
            } else {
                loaded.apply(app);
            }
        }
        OpenResult::Dir(listing) => {
            if request.dialog.is_none() && app.modal.is_none() {
                app.open_dialog(listing.dir.clone());
            }
            // Opens without a dialog fill whichever dialog is open.
            let routed = app
                .dialog()
                .is_some_and(|current| request.dialog.is_none_or(|gen_id| gen_id == current));
            if routed {
                app.route_listing(listing.dir, listing.entries);
            }
        }
        OpenResult::Err(error) => {
            app.set_notice(io_notice(&error));
        }
    }
    true
}

fn apply_list(app: &mut App, tag: u64, result: Result<Listing, IoError>) -> bool {
    if app.dialog() != Some(tag) {
        return false;
    }
    match result {
        Ok(listing) => {
            app.set_listing(listing.dir, listing.entries);
            true
        }
        Err(error) => {
            if let Some(draft) = app.export_draft_mut() {
                draft.requested_dir = None;
            }
            app.set_notice(io_notice(&error))
        }
    }
}

fn apply_save(app: &mut App, tag: u64, result: Result<PathBuf, IoError>) -> bool {
    let Some(index) = app.saving.iter().position(|save| save.token == tag) else {
        return false;
    };
    let save = app.saving.remove(index);
    match result {
        Ok(dir) if app.document.id() == save.document && save.token > app.saved_token => {
            app.saved_token = save.token;
            app.save_uncertain = false;
            app.session = Some(dir.clone());
            app.saved = Some(save.state);
            let name = dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy();
            app.set_notice(format!("saved {name}"));
            true
        }
        Ok(_) => false,
        Err(error) => {
            if save.superseded && app.document.id() == save.document {
                app.save_uncertain = true;
            }
            app.set_notice(io_notice(&error));
            true
        }
    }
}

fn apply_interactive_export(app: &mut App, result: Result<PathBuf, IoError>) -> bool {
    if let Ok(path) = &result {
        refresh_export_picker(app, path);
    }
    app.set_notice(match result {
        Ok(path) => format!("exported {}", path.display()),
        Err(error) => format!("export: {}: {}", error.cause, error.path.display()),
    })
}

fn apply_companion_export(app: &mut App, result: Result<PathBuf, IoError>) -> bool {
    if let Ok(path) = &result {
        refresh_export_picker(app, path);
    }
    let path = result
        .as_ref()
        .map_or_else(|error| &error.path, |path| path);
    if app
        .export
        .as_ref()
        .is_some_and(|png| png.path() != path && png.paths().contains(path))
    {
        return false;
    }
    let mut changed = false;
    let mut export_error = None;
    let png = app.export.as_mut().map(Export::state_mut);
    let mass = app.mass_export.as_mut().map(MassExport::state_mut);
    for state in png
        .into_iter()
        .chain(mass)
        .filter(|state| state.path() == path)
    {
        if result.is_ok()
            && app
                .notice
                .as_ref()
                .is_some_and(|notice| notice.matches_export(path, state.status()))
        {
            app.notice = None;
            changed = true;
        }
        changed |= state.complete(result.as_ref().map(|_| ()));
        export_error = state.status().map(ToOwned::to_owned);
    }
    if let Err(error) = result {
        let text = export_error.unwrap_or_else(|| io_notice(&error));
        changed |= app.report_notice(Notice {
            source: Source::Export(error.path),
            text,
        });
    }
    changed
}

fn apply_update(app: &mut App, tag: u64, result: Result<Updated, IoError>) -> bool {
    let Some(()) = app.library.complete(tag, result, Instant::now()) else {
        return false;
    };
    // A failure or a newly blocked save shows through the persistent fallback.
    if app.library.notice().is_some() {
        app.notice = None;
    }
    true
}

fn refresh_export_picker(app: &mut App, path: &Path) {
    let Some(Modal::OpenFile(picker)) = &app.modal else {
        return;
    };
    let Some(draft) = &picker.export else { return };
    let dir = draft.requested_dir.as_deref().unwrap_or(&picker.dir);
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if crate::same_path(dir, parent) {
        app.request_list(dir.to_owned());
    }
}

fn io_notice(error: &IoError) -> String {
    let prefix = match error.op {
        IoOp::Decode | IoOp::List => "open",
        IoOp::Encode => "PNG",
        IoOp::Save => "save",
    };
    match &error.cause {
        IoCause::Stopped => format!("{}: {}: {}", error.op, error.cause, error.path.display()),
        IoCause::IsSource(path) => format!(
            "open: source image cannot be overwritten: {}",
            path.display()
        ),
        // Session errors already end with their most specific path.
        IoCause::Io(cause) if session::error_has_path(cause) => format!("{prefix}: {cause}"),
        cause => format!("{prefix}: {cause}: {}", error.path.display()),
    }
}
