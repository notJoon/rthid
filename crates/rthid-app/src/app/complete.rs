//! Typed IO completions decoded from `rthid_io::io::Done` and applied to `App`.

use super::{App, Notice, Source, document::SaveCompletion};
use crate::selection::Confirm;
use crate::{
    export,
    modal::{Effect, Modal},
    session,
};
use image::RgbaImage;
use rthid_io::{
    dir::Listing,
    io::{
        Cause as IoCause, Done, IoError, Job, Op as IoOp, Opened, Outcome as IoOutcome, Output,
        Updated,
    },
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

/// Document payload loaded on the IO worker, ready to replace the editor state.
pub enum LoadedDocument {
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
    InteractiveExport {
        tag: u64,
        result: Result<PathBuf, IoError>,
    },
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
            IoOutcome::Exported(result) => Self::InteractiveExport { tag, result },
            IoOutcome::Updated(result) => Self::Update { tag, result },
        }
    }
}

impl Completion {
    pub(super) fn apply(self, app: &mut App) -> bool {
        if let Self::InteractiveExport {
            result: Ok(path), ..
        }
        | Self::CompanionExport(Ok(path)) = &self
        {
            app.refresh_export_picker(path);
        }
        match self {
            Self::Open { tag, result } => app.complete_open(tag, result),
            Self::List { tag, result } => app.complete_list(tag, result),
            Self::Save { tag, result } => app.complete_save(tag, result),
            Self::InteractiveExport { tag, result } => app.complete_interactive_export(tag, result),
            Self::CompanionExport(result) => app.complete_companion_export(result),
            Self::Update { tag, result } => app.complete_update(tag, result),
        }
    }
}

impl App {
    fn complete_open(&mut self, tag: u64, result: OpenResult) -> bool {
        let Some(request) = self.sessions.take_open(tag) else {
            return false;
        };
        match result {
            OpenResult::Document(loaded) => {
                if request.dialog.is_some() && request.dialog == self.dialog() {
                    self.modal = None;
                }
                if request.state != self.current_state() {
                    self.confirm(
                        Confirm::new("Discard unsaved changes?")
                            .detail("Edits made while loading will be lost.")
                            .action_label("discard changes"),
                        Effect::OpenLoaded(Box::new(loaded)),
                    );
                } else {
                    loaded.apply(self);
                }
            }
            OpenResult::Dir(listing) => {
                if request.dialog.is_none() && self.modal.is_none() {
                    self.open_dialog(listing.dir.clone());
                }
                // Opens without a dialog fill whichever dialog is open.
                let routed = self
                    .dialog()
                    .is_some_and(|current| request.dialog.is_none_or(|gen_id| gen_id == current));
                if routed {
                    self.route_listing(listing.dir, listing.entries);
                }
            }
            OpenResult::Err(error) => {
                self.set_notice(io_notice(&error));
            }
        }
        true
    }

    fn complete_list(&mut self, tag: u64, result: Result<Listing, IoError>) -> bool {
        if self.dialog() != Some(tag) {
            return false;
        }
        match result {
            Ok(listing) => {
                let refreshing = self
                    .export_draft_mut()
                    .is_some_and(|draft| draft.is_refreshing());
                if refreshing {
                    self.route_listing(listing.dir, listing.entries);
                } else {
                    self.set_listing(listing.dir, listing.entries);
                }
                true
            }
            Err(error) => {
                if let Some(draft) = self.export_draft_mut() {
                    draft.clear_pending_list();
                }
                self.set_notice(io_notice(&error))
            }
        }
    }

    fn complete_save(&mut self, tag: u64, result: Result<PathBuf, IoError>) -> bool {
        match self.sessions.complete_save(tag, self.document.id(), result) {
            SaveCompletion::Ignored => false,
            SaveCompletion::Saved(dir) => {
                let name = dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy();
                self.set_notice(format!("saved {name}"));
                true
            }
            SaveCompletion::Failed(error) => {
                self.set_notice(io_notice(&error));
                true
            }
        }
    }

    fn complete_interactive_export(&mut self, tag: u64, result: Result<PathBuf, IoError>) -> bool {
        self.exports.finish_interactive(tag);
        self.set_notice(match result {
            Ok(path) => format!("exported {}", path.display()),
            Err(error) => format!("export: {}: {}", error.cause, error.path.display()),
        })
    }

    fn complete_companion_export(&mut self, result: Result<PathBuf, IoError>) -> bool {
        let fallback_error = result.as_ref().err().map(io_notice);
        let Some(update) = self.exports.complete_companion(result) else {
            return false;
        };
        let mut changed = update.changed;
        if let Some(path) = update.clear_notice
            && self
                .notice
                .as_ref()
                .is_some_and(|notice| notice.matches_export(&path))
        {
            self.notice = None;
            changed = true;
        }
        if let Some((path, status)) = update.error {
            let text = status.or(fallback_error).unwrap_or_default();
            changed |= self.report_notice(Notice {
                source: Source::Export(path),
                text,
            });
        }
        changed
    }

    fn complete_update(&mut self, tag: u64, result: Result<Updated, IoError>) -> bool {
        let Some(()) = self.library.complete(tag, result, Instant::now()) else {
            return false;
        };
        // A failure or a newly blocked save shows through the persistent fallback.
        if self.library.notice().is_some() {
            self.notice = None;
        }
        true
    }

    fn refresh_export_picker(&mut self, path: &Path) {
        let Some(Modal::OpenFile(picker)) = &self.modal else {
            return;
        };
        let Some(draft) = &picker.export else { return };
        let dir = draft.active_dir(&picker.dir);
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        if crate::export::same_path(dir, parent) {
            let dir = dir.to_owned();
            let tag = self.dialog().unwrap_or(0);
            if let Some(draft) = self.export_draft_mut() {
                draft.begin_refresh(dir.clone());
            }
            self.outbox.push(Job::ListExports(dir), tag);
        }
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
