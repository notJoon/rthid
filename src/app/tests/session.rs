use super::*;
use crate::session;

fn run_session_job(app: &mut App) {
    let jobs = app.take_jobs();
    assert_eq!(jobs.len(), 1);
    let (job, tag) = jobs.into_iter().next().unwrap();
    let outcome = match job {
        Job::Save { dir, write } => {
            let result = write(&dir)
                .map(|()| dir.clone())
                .map_err(|error| rthid_io::io::IoError {
                    op: rthid_io::io::Op::Save,
                    path: dir,
                    cause: rthid_io::io::Cause::Io(error),
                });
            IoOutcome::Saved(result)
        }
        Job::Load { path, read } => {
            let value = read(&path).unwrap();
            IoOutcome::Loaded(Ok(rthid_io::io::Output { path, value }))
        }
        _ => panic!("expected session job"),
    };
    app.complete(Done::new(tag, std::time::Duration::ZERO, outcome));
}

// IO reports only the newest save per directory, so the first completion
// is ignored even when it arrives.
#[test]
fn overlapping_session_saves_keep_the_newest_successful_baseline() {
    for second_succeeds in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("photo.rthid");
        let mut app = App::builtin(RgbaImage::new(2, 3), None);
        app.open_image(temp.path().join("photo.png"), RgbaImage::new(2, 3), None);
        app.settings.flip = true;
        ctrl(&mut app, 's');
        let first = app.take_jobs().pop().unwrap().1;
        app.settings.flip = false;
        ctrl(&mut app, 's');
        assert!(app.modal.is_none());
        assert_eq!(app.sessions.saving.len(), 1);
        let second = app.take_jobs().pop().unwrap().1;
        assert!(!app.complete(session_completion(first, &dir, true)));
        app.complete(session_completion(second, &dir, second_succeeds));
        assert_eq!(app.sessions.dir.as_ref(), second_succeeds.then_some(&dir));
        assert_eq!(app.modified(), !second_succeeds);
        if !second_succeeds {
            assert!(app.notice().unwrap().contains("injected save failure"));
        }
    }
}

#[test]
fn pending_session_save_requires_quit_confirmation_after_reverting() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    app.open_image(temp.path().join("photo.png"), RgbaImage::new(2, 3), None);
    app.settings.flip = true;
    ctrl(&mut app, 's');
    assert_eq!(app.sessions.saving.len(), 1);
    app.settings.flip = false;
    assert!(
        app.sessions
            .saved
            .as_ref()
            .is_some_and(|saved| *saved == app.current_state())
    );
    press(&mut app, KeyCode::Char('q'));
    assert!(matches!(app.modal, Some(Modal::Confirm { .. })));
}

#[test]
fn superseded_save_failure_stays_modified_until_success() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("photo.rthid");
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    app.open_image(temp.path().join("photo.png"), RgbaImage::new(2, 3), None);
    app.save_session(dir.clone());
    let first = app.take_jobs().pop().unwrap().1;
    app.complete(session_completion(first, &dir, false));
    assert!(!app.modified());
    app.settings.flip = true;
    app.save_session(dir.clone());
    run_session_job(&mut app);
    app.settings.flip = false;
    app.save_session(dir.clone());
    run_session_job(&mut app);
    assert!(!app.modified());
    app.settings.flip = true;
    app.save_session(dir.clone());
    run_session_job_without_completion(&mut app);
    app.settings.flip = false;
    app.save_session(dir.clone());
    let latest = app.take_jobs().pop().unwrap().1;
    assert_eq!(app.sessions.saving.len(), 1);
    app.complete(session_completion(latest, &dir, false));
    assert!(app.modified());
    press(&mut app, KeyCode::Char('q'));
    assert!(matches!(app.modal, Some(Modal::Confirm { .. })));
    press(&mut app, KeyCode::Char('n'));
    app.request_open(temp.path().join("next.png"), None);
    assert!(matches!(app.modal, Some(Modal::Confirm { .. })));
    press(&mut app, KeyCode::Char('n'));
    app.save_session(dir.clone());
    run_session_job(&mut app);
    assert!(!app.modified());
}

fn run_session_job_without_completion(app: &mut App) {
    let (job, _) = app.take_jobs().pop().unwrap();
    let Job::Save { dir, write } = job else {
        panic!("expected save")
    };
    write(&dir).unwrap();
}

#[test]
fn session_save_rejects_exports_inside_the_directory_without_changing_files() {
    for existing in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("photo.png");
        let dir = session::default_path(&source);
        let destination = dir.join("source-0.png");
        let mut app = App::builtin(RgbaImage::new(2, 3), Some(destination.clone()));
        app.open_image(source, RgbaImage::new(2, 3), None);
        app.take_jobs();
        let manifest = if existing {
            session::write(&dir, snapshot(&app)).unwrap();
            std::fs::write(&destination, b"keep export").unwrap();
            app.sessions.dir = Some(dir.clone());
            Some(std::fs::read(dir.join("manifest.toml")).unwrap())
        } else {
            None
        };
        let saved = app.sessions.saved.clone();
        app.settings.flip = true;
        ctrl(&mut app, 's');
        run_session_job(&mut app);
        assert_eq!(
            app.notice(),
            Some(
                format!(
                    "save: export destination is inside the session directory: {}",
                    destination.display()
                )
                .as_str()
            )
        );
        assert!(app.sessions.saved == saved);
        assert!(app.modified());
        if let Some(manifest) = manifest {
            assert_eq!(std::fs::read(&destination).unwrap(), b"keep export");
            assert_eq!(std::fs::read(dir.join("manifest.toml")).unwrap(), manifest);
        } else {
            assert!(!dir.exists());
        }
    }
}

#[test]
fn session_load_rejects_exports_anywhere_inside_the_directory() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("photo.rthid");
    let app = App::builtin(RgbaImage::new(2, 3), None);
    session::write(&dir, snapshot(&app)).unwrap();
    for name in [
        "source-1.png",
        "exposure-1-0.png",
        "new.png",
        "nested/new.png",
    ] {
        let destination = dir.join(name);
        assert!(session::check_exports(&dir, &[&destination]).is_err());
        let mut app = App::builtin(RgbaImage::new(2, 3), Some(destination));
        app.take_jobs();
        app.request_open(dir.clone(), None);
        let (job, _) = app.take_jobs().pop().unwrap();
        let Job::Load { path, read } = job else {
            panic!("expected load")
        };
        assert!(read(&path).is_err());
    }
    assert!(session::check_exports(&dir, &[temp.path().join("preview.png")]).is_ok());
}

#[cfg(unix)]
#[test]
fn session_load_rejects_export_through_directory_symlink() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("photo.rthid");
    let app = App::builtin(RgbaImage::new(2, 3), None);
    session::write(&dir, snapshot(&app)).unwrap();
    let alias = temp.path().join("alias");
    std::os::unix::fs::symlink(&dir, &alias).unwrap();
    assert!(session::check_exports(&dir, &[alias.join("new.png")]).is_err());
}

#[test]
fn corrupt_session_notice_starts_with_the_reason() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("corrupt.rthid");
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    session::write(&dir, snapshot(&app)).unwrap();
    std::fs::write(dir.join("manifest.toml"), "[broken").unwrap();
    app.request_open(dir.clone(), None);
    let (job, _) = app.take_jobs().pop().unwrap();
    let Job::Load { path, read } = job else {
        panic!("expected session load")
    };
    let error = read(&path).unwrap_err();
    app.complete(done(
        &app,
        IoOutcome::Loaded(Err(rthid_io::io::IoError {
            op: rthid_io::io::Op::Decode,
            path,
            cause: rthid_io::io::Cause::Io(error),
        })),
    ));
    assert!(
        app.notice()
            .is_some_and(|notice| notice.starts_with("open: broken manifest, restore it:"))
    );
}

#[test]
fn session_source_paths_route_to_sessions_and_match_shared_load_errors() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap().join("photo.rthid");
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    app.document.add_layer("Stored".into());
    session::write(&dir, snapshot(&app)).unwrap();
    let source = session::read(&dir).unwrap().source_path;
    app.open_image("other.png".into(), RgbaImage::new(1, 1), None);
    app.request_open(source.clone(), None);
    run_session_job(&mut app);
    assert_eq!(app.sessions.dir.as_ref(), Some(&dir));
    assert_eq!(app.document.layers()[0].name, "Stored");
    app.open_dialog(dir.clone());
    app.request_open(
        PathBuf::from(source.file_name().unwrap()),
        Some(dir.clone()),
    );
    run_session_job(&mut app);
    assert_eq!(app.sessions.dir.as_ref(), Some(&dir));
    let before = std::fs::read(dir.join("manifest.toml")).unwrap();
    let shared_error = session::load(&dir, &[&source]).err().unwrap().to_string();
    let mut protected = App::builtin(RgbaImage::new(1, 1), Some(source.clone()));
    protected.take_jobs();
    protected.request_open(dir.clone(), None);
    let (job, _) = protected.take_jobs().pop().unwrap();
    let Job::Load { path, read } = job else {
        panic!("expected session load")
    };
    let error = read(&path).err().unwrap();
    assert_eq!(error.to_string(), shared_error);
    protected.complete(done(
        &protected,
        IoOutcome::Loaded(Err(rthid_io::io::IoError {
            op: rthid_io::io::Op::Decode,
            path,
            cause: rthid_io::io::Cause::Io(error),
        })),
    ));
    assert!(protected.sessions.dir.is_none());
    assert_eq!(
        protected.notice(),
        Some(
            format!(
                "open: source image cannot be overwritten: {}",
                source.display()
            )
            .as_str()
        )
    );
    assert_eq!(std::fs::read(dir.join("manifest.toml")).unwrap(), before);
}

#[test]
fn open_dialog_after_session_starts_in_its_parent() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("photo.rthid");
    let app = App::builtin(RgbaImage::new(2, 3), None);
    session::write(&dir, snapshot(&app)).unwrap();
    let mut app = App::builtin(RgbaImage::new(1, 1), None);
    app.open_session(dir.clone(), session::load(&dir, &[] as &[&Path]).unwrap());

    press(&mut app, KeyCode::Char('o'));

    let Some(Modal::OpenFile(picker)) = &app.modal else {
        panic!("open dialog expected")
    };
    assert_eq!(picker.dir, temp.path());
    assert!(matches!(&app.outbox.jobs()[0].0, Job::List(path) if path == temp.path()));
}

#[test]
fn session_exposure_paths_route_to_the_containing_session() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap().join("photo.rthid");
    let mut stored = App::builtin(RgbaImage::new(2, 3), None);
    stored.document.add_layer("Stored".into());
    stored.document.target_mut().unwrap().exposure.add(0, 0, 1);
    session::write(&dir, snapshot(&stored)).unwrap();
    let exposure = dir.join("exposure-1-0.png");
    let mut app = App::builtin(RgbaImage::new(1, 1), None);

    app.request_open(exposure, None);

    assert_eq!(app.notice(), Some("Loading photo.rthid"));
    assert!(matches!(&app.outbox.jobs()[0].0, Job::Load { path, .. } if path == &dir));
    run_session_job(&mut app);
    assert_eq!(app.sessions.dir.as_ref(), Some(&dir));
    assert_eq!(app.document.layers()[0].name, "Stored");
}

#[test]
fn session_containing_does_not_route_directories() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap().join("photo.rthid");
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    session::write(&dir, snapshot(&app)).unwrap();
    app.settings.flip = true;

    app.request_open(dir.join(".."), None);

    assert!(app.modal.is_none());
    assert!(matches!(&app.outbox.jobs()[0].0, Job::Open { path, .. } if path == &dir.join("..")));
}

#[test]
fn nested_session_directories_open_as_themselves() {
    let temp = tempfile::tempdir().unwrap();
    let outer = temp.path().canonicalize().unwrap().join("outer.rthid");
    let app = App::builtin(RgbaImage::new(2, 3), None);
    session::write(&outer, snapshot(&app)).unwrap();
    let nested = outer.join("exposure-1-0.rthid");
    session::write(&nested, snapshot(&app)).unwrap();
    let mut app = App::builtin(RgbaImage::new(1, 1), None);

    app.request_open(nested.clone(), None);

    assert!(matches!(&app.outbox.jobs()[0].0, Job::Load { path, .. } if path == &nested));
}

#[cfg(unix)]
#[test]
fn symlinks_to_session_files_route_to_the_session() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap().join("photo.rthid");
    let app = App::builtin(RgbaImage::new(2, 3), None);
    session::write(&dir, snapshot(&app)).unwrap();
    let source = session::read(&dir).unwrap().source_path;
    let alias = temp.path().join("pic.png");
    std::os::unix::fs::symlink(source, &alias).unwrap();
    let mut app = App::builtin(RgbaImage::new(1, 1), None);

    app.request_open(alias, None);

    assert!(matches!(&app.outbox.jobs()[0].0, Job::Load { path, .. } if path == &dir));
}

fn assert_save_refused(app: &mut App, nested: &Path) {
    ctrl(app, 's');

    assert_eq!(
        app.notice(),
        Some("cannot save a session inside a session folder")
    );
    assert!(app.take_jobs().is_empty());
    assert!(!nested.exists());
}

#[test]
fn session_save_refuses_a_default_path_inside_a_session() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("photo.rthid");
    let stored = App::builtin(RgbaImage::new(2, 3), None);
    session::write(&dir, snapshot(&stored)).unwrap();
    let exposure = dir.join("exposure-1-0.png");
    let nested = dir.join("exposure-1-0.rthid");
    let mut app = App::builtin(RgbaImage::new(1, 1), None);
    app.open_image(exposure, RgbaImage::new(1, 1), None);

    assert_save_refused(&mut app, &nested);
}

#[test]
fn session_save_refuses_a_default_path_inside_save_leftovers() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("photo.rthid");
    std::fs::create_dir(&dir).unwrap();
    let source = dir.join("source-1.png");
    RgbaImage::new(2, 3).save(&source).unwrap();
    assert!(session::is_saveable(&dir));
    let nested = dir.join("source-1.rthid");
    let mut app = App::builtin(RgbaImage::new(1, 1), None);
    app.open_image(source, RgbaImage::new(2, 3), None);

    assert_save_refused(&mut app, &nested);
}

#[test]
fn session_open_refreshes_once_with_restored_settings() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("photo.rthid");
    let mut stored = App::builtin(RgbaImage::new(2, 3), None);
    stored.settings.flip = true;
    stored.settings.rotation = Rotation::R90;
    session::write(&dir, snapshot(&stored)).unwrap();
    let mut app = App::builtin(RgbaImage::new(1, 1), Some(temp.path().join("preview.png")));
    app.take_jobs();
    app.open_session(dir.clone(), session::load(&dir, &[] as &[&Path]).unwrap());
    assert_eq!(app.grid_cache.grid.get().unwrap().dimensions(), (3, 2));
    assert!(app.settings == stored.settings);
    assert!(matches!(
        app.take_jobs().as_slice(),
        [(Job::Export { .. }, _)]
    ));
    app.sync(Rect::new(0, 0, 1, 1));
    assert!(!app.modified());
}

#[test]
fn session_save_default_path_tracks_submitted_snapshot_and_writes_back() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("photo.png");
    RgbaImage::new(2, 3).save(&source).unwrap();
    let original = std::fs::read(&source).unwrap();
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    app.open_image(source.clone(), RgbaImage::new(2, 3), None);
    assert!(!app.modified());
    press(&mut app, KeyCode::Char('n'));
    assert!(app.modified());
    ctrl(&mut app, 's');
    app.settings.flip = true;
    app.document.add_layer("Later".into());
    run_session_job(&mut app);
    let dir = temp.path().join("photo.rthid");
    assert_eq!(app.sessions.dir.as_ref(), Some(&dir));
    assert_eq!(app.notice(), Some("saved photo.rthid"));
    assert_eq!(session::read(&dir).unwrap().document.layers().len(), 1);
    assert!(app.modified());
    ctrl(&mut app, 's');
    run_session_job(&mut app);
    assert!(!app.modified());
    assert_eq!(std::fs::read(&source).unwrap(), original);
    let document = app.document.clone();
    app.open_image("other.png".into(), RgbaImage::new(1, 1), None);
    assert!(app.sessions.dir.is_none());
    assert!(!app.modified());
    app.request_open(dir.clone(), None);
    run_session_job(&mut app);
    assert_eq!(app.sessions.dir.as_ref(), Some(&dir));
    assert_eq!(
        app.source_path(),
        Some(session::read(&dir).unwrap().source_path.as_path())
    );
    crate::document::assert_same_content(&app.document, &document);
    assert!(app.settings.flip);
    assert!(
        !app.document
            .target()
            .is_some_and(|index| app.document.can_undo(index))
    );
    assert!(!app.modified());
    ctrl(&mut app, 's');
    assert!(matches!(&app.outbox.jobs()[0].0, Job::Save { dir: target, .. } if target == &dir));
    run_session_job(&mut app);
}

#[test]
fn session_save_refuses_non_session_file_and_nonempty_directory() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("photo.png");
    let target = temp.path().join("photo.rthid");
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    app.open_image(source.clone(), RgbaImage::new(2, 3), None);
    std::fs::write(&target, b"unrelated").unwrap();
    ctrl(&mut app, 's');
    assert_eq!(
        app.notice(),
        Some(format!("save: not a session directory: {}", target.display()).as_str())
    );
    assert!(app.take_jobs().is_empty());
    std::fs::remove_file(&target).unwrap();
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("notes.txt"), b"unrelated").unwrap();
    ctrl(&mut app, 's');
    assert_eq!(
        app.notice(),
        Some(format!("save: not a session directory: {}", target.display()).as_str())
    );
}

fn existing_session_overwrite_fixture() -> (tempfile::TempDir, App, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("photo.png");
    let target = temp.path().join("photo.rthid");
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    app.open_image(source.clone(), RgbaImage::new(2, 3), None);
    ctrl(&mut app, 's');
    run_session_job(&mut app);
    app.open_image(source, RgbaImage::new(2, 3), None);
    ctrl(&mut app, 's');
    (temp, app, target)
}

#[test]
fn session_overwrite_confirmation_can_cancel() {
    let (_temp, mut app, _) = existing_session_overwrite_fixture();
    assert!(
        matches!(&app.modal, Some(Modal::Confirm { question, .. }) if question.message() == "Overwrite photo.rthid?")
    );
    press(&mut app, KeyCode::Char('n'));
    assert!(app.modal.is_none());
    assert!(app.take_jobs().is_empty());
}

#[test]
fn session_overwrite_confirmation_can_replace() {
    let (_temp, mut app, target) = existing_session_overwrite_fixture();
    press(&mut app, KeyCode::Char('y'));
    run_session_job(&mut app);
    assert_eq!(app.sessions.dir.as_ref(), Some(&target));
}

#[test]
fn session_unsaved_quit_open_and_cancel_restore_the_dialog() {
    let temp = tempfile::tempdir().unwrap();
    let next = temp.path().join("next.png");
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    app.settings.flip = true;
    assert!(app.modified());
    press(&mut app, KeyCode::Char('q'));
    assert!(!app.quit);
    press(&mut app, KeyCode::Char('n'));
    assert!(!app.quit);
    press(&mut app, KeyCode::Char('q'));
    press(&mut app, KeyCode::Char('y'));
    assert!(app.quit);
    app.quit = false;
    app.request_open(next.clone(), None);
    assert!(app.take_jobs().is_empty());
    press(&mut app, KeyCode::Char('n'));
    assert!(app.take_jobs().is_empty());
    app.open_dialog(temp.path().to_path_buf());
    app.apply(Effect::Open(next.clone(), temp.path().to_path_buf()))
        .unwrap();
    assert!(matches!(app.modal, Some(Modal::Confirm { .. })));
    press(&mut app, KeyCode::Char('n'));
    assert!(matches!(app.modal, Some(Modal::OpenFile(_))));
    app.apply(Effect::Open(next, temp.path().to_path_buf()))
        .unwrap();
    press(&mut app, KeyCode::Char('y'));
    assert!(matches!(
        app.take_jobs().as_slice(),
        [(Job::Open { .. }, _)]
    ));
    app.complete(done(&app, opened_photo()));
    assert!(!app.modified());
    app.settings.flip = true;
    ctrl(&mut app, 'c');
    assert!(app.quit);
}

#[test]
fn session_modified_tracks_view_and_selection_but_excludes_brush_controls() {
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    app.brush.active = true;
    app.brush.controls.radius += 1;
    assert!(!app.modified());
    app.mass_minimap = !app.mass_minimap;
    assert!(app.modified());
    app.mass_minimap = !app.mass_minimap;
    assert!(!app.modified());
    app.viewport.hide_minimap = true;
    app.viewport.zoom = Zoom::In(2);
    app.viewport.x = 200;
    app.viewport.y = 300;
    app.sync(Rect::new(0, 0, 8, 4));
    assert!(app.modified());
    app.record_saved();
    app.document.add_layer("One".into());
    app.record_saved();
    app.document.select(None);
    assert!(app.modified());
    app.record_saved();
    app.document.set_visible(0, false);
    assert!(!app.document.undo(0));
    assert!(app.modified());
}

#[test]
fn session_viewport_changes_require_quit_confirmation() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = App::builtin(RgbaImage::new(120, 120), None);
    app.save_session(temp.path().join("photo.rthid"));
    run_session_job(&mut app);
    assert_eq!(app.viewport.zoom, Zoom::Fit);

    press(&mut app, KeyCode::Char('m'));
    assert!(app.modified());
    press(&mut app, KeyCode::Char('q'));
    assert!(matches!(app.modal, Some(Modal::Confirm { .. })));
}

// A clean session panned to the far corner of a small terminal.
fn panned_clean_app() -> App {
    let mut app = App::builtin(RgbaImage::new(120, 120), None);
    app.viewport.zoom = Zoom::In(1);
    app.viewport.x = 100;
    app.viewport.y = 100;
    app.sync(Rect::new(0, 0, 20, 10));
    app.record_saved();
    app
}

// Grows the terminal the way the event loop does: clamp on resize, then sync.
fn grow_terminal(app: &mut App) {
    let resized = Rect::new(0, 0, 100, 50);
    app.clamp_viewport(resized);
    app.sync(resized);
}

#[test]
fn terminal_resize_reclamps_without_creating_session_changes() {
    for case in ["clean", "saving", "opening", "pending viewport"] {
        let temp = tempfile::tempdir().unwrap();
        let mut app = panned_clean_app();
        let dir = temp.path().join("photo.rthid");
        let next = temp.path().join("next.png");
        let tag = match case {
            "saving" => {
                app.save_session(dir.clone());
                Some(app.take_jobs().pop().unwrap().1)
            }
            "opening" => {
                app.request_open(next.clone(), None);
                app.take_jobs();
                None
            }
            "pending viewport" => {
                press(&mut app, KeyCode::Char('m'));
                None
            }
            "clean" => None,
            _ => unreachable!(),
        };

        grow_terminal(&mut app);

        match case {
            "clean" => assert_eq!((app.viewport.x, app.viewport.y), (20, 20)),
            "saving" => {
                app.complete(session_completion(tag.unwrap(), &dir, true));
            }
            "opening" => {
                app.complete(done(
                    &app,
                    IoOutcome::Opened(Ok(Opened::Image {
                        original: None,
                        path: next.clone(),
                        image: RgbaImage::new(4, 5),
                    })),
                ));
                assert!(app.modal.is_none());
                assert_eq!(app.source_path(), Some(next.as_path()));
            }
            "pending viewport" => {
                press(&mut app, KeyCode::Char('m'));
            }
            _ => unreachable!(),
        }
        assert!(!app.modified(), "{case}");
    }
}

#[test]
fn session_save_ignores_modal_overlay_and_absent_source() {
    let mut app = App::empty();
    ctrl(&mut app, 's');
    assert!(app.take_jobs().is_empty());
    app.open_image("photo.png".into(), RgbaImage::new(2, 3), None);
    app.keys = Some(KeyOverlay::default());
    ctrl(&mut app, 's');
    assert!(app.take_jobs().is_empty());
    app.keys = None;
    app.open_dialog(".".into());
    ctrl(&mut app, 's');
    assert!(app.take_jobs().is_empty());
    assert!(app.modal.is_some());
    ctrl(&mut app, 'c');
    assert!(app.quit);
}

#[test]
fn session_failed_save_and_late_completion_never_mark_new_document_saved() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    let source = temp.path().join("photo.png");
    app.open_image(source.clone(), RgbaImage::new(2, 3), None);
    app.settings.flip = true;
    ctrl(&mut app, 's');
    let (job, tag) = app.take_jobs().pop().unwrap();
    let Job::Save { dir, .. } = job else {
        panic!("expected save")
    };
    app.complete(Done::new(
        tag,
        std::time::Duration::ZERO,
        IoOutcome::Saved(Err(rthid_io::io::IoError {
            op: rthid_io::io::Op::Save,
            path: dir,
            cause: rthid_io::io::Cause::Io(std::io::Error::other("injected failure")),
        })),
    ));
    assert!(app.modified());
    assert!(app.sessions.dir.is_none());
    assert!(app.notice().unwrap().contains("injected failure"));
    ctrl(&mut app, 's');
    app.open_image(source, RgbaImage::new(2, 3), None);
    app.settings.flip = true;
    run_session_job(&mut app);
    assert!(app.sessions.dir.is_none());
    assert!(app.modified());
}

#[test]
fn session_lock_failure_notice_has_one_specific_path() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("photo.rthid");
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    app.open_image(temp.path().join("photo.png"), RgbaImage::new(2, 3), None);
    session::write(&dir, snapshot(&app)).unwrap();
    app.sessions.dir = Some(dir.clone());
    app.settings.flip = true;
    let lock_path = dir.join(".lock");
    let _lock = rthid_io::atomic::lock(&lock_path, std::time::Duration::ZERO).unwrap();
    ctrl(&mut app, 's');
    run_session_job(&mut app);
    assert_eq!(
        app.notice(),
        Some(
            format!(
                "save: another rthid is saving this session, try again: {}",
                lock_path.display()
            )
            .as_str()
        )
    );
}

#[test]
fn failed_first_save_leftovers_ask_to_overwrite() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    let source = temp.path().join("photo.png");
    app.open_image(source.clone(), RgbaImage::new(2, 3), None);
    let dir = session::default_path(&source);
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("source-1.png"), b"partial").unwrap();
    ctrl(&mut app, 's');
    let Some(Modal::Confirm { question, .. }) = &app.modal else {
        panic!("expected confirmation")
    };
    assert_eq!(question.message(), "Overwrite photo.rthid?");
    assert_eq!(
        question.lines()[0].to_string(),
        "Files from an earlier save will be replaced."
    );
}

#[test]
fn empty_session_directory_saves_without_confirmation() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("photo.png");
    let dir = session::default_path(&source);
    std::fs::create_dir(&dir).unwrap();
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    app.open_image(source, RgbaImage::new(2, 3), None);

    ctrl(&mut app, 's');

    assert!(app.modal.is_none());
    assert!(matches!(&app.outbox.jobs()[0].0, Job::Save { dir: target, .. } if target == &dir));
}

#[test]
fn session_recovers_only_an_original_that_matches_its_saved_preview() {
    let temp = tempfile::tempdir().unwrap();
    let image = temp.path().join("large.png");
    let dir = temp.path().join("large.rthid");
    RgbaImage::new(2048, 8).save(&image).unwrap();
    let (preview, original) = rthid_io::image::load_with_original(&image).unwrap();
    let mut app = App::empty();
    app.open_image(image.clone(), preview, original);
    ctrl(&mut app, 's');
    run_session_job(&mut app);

    let mut app = App::empty();
    for matches in [true, false] {
        if !matches {
            RgbaImage::from_pixel(2048, 8, image::Rgba([255; 4]))
                .save(&image)
                .unwrap();
        }
        app.request_open(dir.clone(), None);
        run_session_job(&mut app);
        assert!(app.take_jobs().is_empty());
        assert_eq!(
            app.source
                .as_ref()
                .and_then(|s| s.original.as_ref())
                .map(|p| p.dimensions()),
            matches.then_some((2048, 8))
        );
        assert!(app.notice().is_none());
    }
}
