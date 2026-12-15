use super::*;
use crate::session;

#[test]
fn edits_during_load_require_confirmation_for_sessions_and_images() {
    let temp = tempfile::tempdir().unwrap();
    for session_load in [false, true] {
        for accept in [false, true] {
            let mut app = App::builtin(RgbaImage::new(2, 3), None);
            let loaded = snapshot(&app);
            let image = temp.path().join("next.png");
            app.request_open(image.clone(), None);
            app.document.add_layer("Keep".into());
            let outcome = if session_load {
                IoOutcome::Loaded(Ok(rthid_io::io::Output {
                    path: temp.path().join("next.rthid"),
                    value: Box::new((loaded, None::<Arc<RgbaImage>>)),
                }))
            } else {
                IoOutcome::Opened(Ok(Opened::Image {
                    original: None,
                    path: image,
                    image: RgbaImage::new(2, 3),
                }))
            };
            app.complete(done(&app, outcome));
            let Some(Modal::Confirm { question, .. }) = &app.modal else {
                panic!("expected confirmation")
            };
            assert_eq!(question.message(), "Discard unsaved changes?");
            assert_eq!(app.document.layers().len(), 1);
            assert_eq!(app.document.layers()[0].name, "Keep");
            press(&mut app, KeyCode::Char(if accept { 'y' } else { 'n' }));
            assert_eq!(app.document.layers().len(), usize::from(!accept));
            assert!(app.sessions.open_request.is_none());
        }
    }
}

#[test]
fn opening_image_abandons_editor_draft_before_recording_saved_state() {
    let mut app = app_at(Setting::Palette);
    press(&mut app, KeyCode::Char('f'));
    let original = app.settings.clone();
    assert!(original.flip);
    for code in [KeyCode::Char('P'), KeyCode::Char('n')] {
        press(&mut app, code);
    }
    assert!(matches!(app.modal, Some(Modal::Editor(_))));
    assert_ne!(app.settings.palette.name(), original.palette.name());

    app.open_image("next.png".into(), RgbaImage::new(2, 3), None);

    assert_eq!(app.settings.palette, original.palette);
    assert!(!app.settings.flip);
    assert!(app.modal.is_none());
    assert_eq!(
        app.notice(),
        Some("dialog closed: another document was opened")
    );
    assert!(!app.modified());
    let settings = app.settings.clone();
    press(&mut app, KeyCode::Esc);
    assert!(app.settings == settings);
}

#[test]
fn opening_image_restores_editor_below_confirmation() {
    let mut app = app_at(Setting::Palette);
    let original = app.settings.clone();
    for code in [KeyCode::Char('P'), KeyCode::Char('n')] {
        press(&mut app, code);
    }
    assert_ne!(app.settings.palette.name(), original.palette.name());
    app.confirm(Confirm::new("x"), Effect::Quit);

    app.open_image("next.png".into(), RgbaImage::new(2, 3), None);

    assert_eq!(app.settings.palette, original.palette);
    assert!(app.modal.is_none());
    assert!(!app.modified());
}

#[test]
fn editor_draft_during_load_is_discarded_only_when_open_is_accepted() {
    for accept in [false, true] {
        let mut app = app_at(Setting::Palette);
        let original = app.settings.clone();
        app.request_open("next.png".into(), None);
        app.take_jobs();
        for code in [KeyCode::Char('P'), KeyCode::Char('n')] {
            press(&mut app, code);
        }
        let draft = app.settings.clone();
        assert!(draft != original);

        app.complete(done(
            &app,
            IoOutcome::Opened(Ok(Opened::Image {
                original: None,
                path: "next.png".into(),
                image: RgbaImage::new(2, 3),
            })),
        ));
        assert!(matches!(app.modal, Some(Modal::Confirm { .. })));
        press(&mut app, KeyCode::Char(if accept { 'y' } else { 'n' }));

        if accept {
            assert_eq!(app.settings.palette, original.palette);
            assert!(app.modal.is_none());
            assert_eq!(
                app.notice(),
                Some("dialog closed: another document was opened")
            );
        } else {
            assert!(app.settings == draft);
            assert!(matches!(app.modal, Some(Modal::Editor(_))));
        }
    }
}

#[test]
fn session_load_replaces_editor_draft_with_session_settings() {
    let mut app = app_at(Setting::Palette);
    let mut session = snapshot(&app);
    session.settings.strength = 0.37;
    let expected = session.settings.clone();
    for code in [KeyCode::Char('P'), KeyCode::Char('n')] {
        press(&mut app, code);
    }
    assert!(app.settings != expected);

    app.open_session("next.rthid".into(), (session, None));

    assert!(app.settings == expected);
    assert!(app.modal.is_none());
    assert_eq!(
        app.notice(),
        Some("dialog closed: another document was opened")
    );
}

#[test]
fn exempt_preset_dialog_stays_open_when_another_image_opens() {
    let mut app = app_at(Setting::Palette);
    press(&mut app, KeyCode::Char('P'));
    assert!(matches!(app.modal, Some(Modal::Presets { .. })));

    app.open_image("next.png".into(), RgbaImage::new(2, 3), None);

    assert!(matches!(app.modal, Some(Modal::Presets { .. })));
    assert_ne!(
        app.notice(),
        Some("dialog closed: another document was opened")
    );
}

#[test]
fn late_save_failure_is_reported_for_a_different_document() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    app.open_image(temp.path().join("test.png"), RgbaImage::new(2, 3), None);
    ctrl(&mut app, 's');
    let tag = app.take_jobs().pop().unwrap().1;
    app.open_image(temp.path().join("other.png"), RgbaImage::new(1, 1), None);
    assert!(app.complete(session_completion(tag, Path::new("photo.rthid"), false)));
    assert!(app.notice().unwrap().contains("injected save failure"));
    assert!(app.sessions.dir.is_none());
    assert!(!app.modified());
}

#[test]
fn session_overwrite_confirmation_closes_when_another_document_opens() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("photo.png");
    let target = temp.path().join("photo.rthid");
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    app.open_image(source, RgbaImage::new(2, 3), None);
    session::write(&target, snapshot(&app)).unwrap();
    let manifest = std::fs::read(target.join("manifest.toml")).unwrap();

    let next = temp.path().join("next.png");
    app.request_open(next.clone(), None);
    let open = done(
        &app,
        IoOutcome::Opened(Ok(Opened::Image {
            original: None,
            path: next,
            image: RgbaImage::new(4, 5),
        })),
    );
    app.take_jobs();
    ctrl(&mut app, 's');
    assert!(matches!(app.modal, Some(Modal::Confirm { .. })));
    app.complete(open);
    assert!(app.modal.is_none());
    assert_eq!(
        app.notice(),
        Some("dialog closed: another document was opened")
    );
    press(&mut app, KeyCode::Char('y'));

    assert!(app.take_jobs().is_empty());
    assert_eq!(
        std::fs::read(target.join("manifest.toml")).unwrap(),
        manifest
    );
}

#[test]
fn undoing_to_saved_layer_content_is_not_modified() {
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    app.document.add_layer("One".into());
    app.record_saved();
    let before = app.document.layers()[0].exposure.clone();
    app.document.paint(0, |map| map.add(0, 0, 1));
    assert!(app.document.commit_stroke(0, before));
    assert!(app.modified());

    assert!(app.document.undo(0));

    assert!(!app.modified());
}

#[test]
fn reverting_layer_visibility_is_not_modified() {
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    app.document.add_layer("One".into());
    app.record_saved();

    app.document.set_visible(0, false);
    assert!(app.modified());
    app.document.set_visible(0, true);

    assert!(!app.modified());
}

#[test]
fn moving_layer_back_to_saved_position_is_not_modified() {
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    app.document.add_layer("One".into());
    app.document.add_layer("Two".into());
    app.record_saved();

    app.document.move_layer(0, 1);
    assert!(app.modified());
    app.document.move_layer(1, 0);

    assert!(!app.modified());
}

#[test]
fn layer_delete_confirmation_closes_when_another_document_opens() {
    let temp = tempfile::tempdir().unwrap();
    let next_path = temp.path().join("next.rthid");
    let mut app = App::builtin(RgbaImage::new(8, 8), None);
    app.document.add_layer("Old".into());
    app.record_saved();
    let mut next = snapshot(&app);
    next.source_path = "next.png".into();
    next.document.add_layer("New".into());

    app.request_open(next_path.clone(), None);
    app.take_jobs();
    app.focus = Focus::Layers;
    press(&mut app, KeyCode::Char('x'));
    assert!(matches!(app.modal, Some(Modal::Confirm { .. })));
    app.complete(done(
        &app,
        IoOutcome::Loaded(Ok(rthid_io::io::Output {
            path: next_path,
            value: Box::new((next, None::<Arc<RgbaImage>>)),
        })),
    ));
    let layers = app.document.layers().len();
    assert!(app.modal.is_none());
    assert_eq!(
        app.notice(),
        Some("dialog closed: another document was opened")
    );
    press(&mut app, KeyCode::Char('y'));

    assert_eq!(app.document.layers().len(), layers);
}

fn late_listing() -> IoOutcome {
    use rthid_io::dir::Listing;
    IoOutcome::Opened(Ok(Opened::Dir(Listing {
        dir: "/images".into(),
        entries: vec![],
    })))
}

fn late_image() -> IoOutcome {
    IoOutcome::Opened(Ok(Opened::Image {
        original: None,
        path: "late.png".into(),
        image: RgbaImage::new(2, 3),
    }))
}

#[test]
fn late_listing_preserves_editor_draft_and_restore_state() {
    let mut app = App::empty();
    let original = app.settings.clone();
    app.request_open("/images".into(), None);
    for key in [KeyCode::Char('P'), KeyCode::Char('n')] {
        press(&mut app, key);
    }
    assert!(matches!(app.modal, Some(Modal::Editor(_))));
    press(&mut app, KeyCode::Enter);
    app.handle_paste("draft");
    assert_eq!(app.notice(), Some("Loading images"));
    assert!(app.complete(done(&app, late_listing())));
    let Some(Modal::Editor(editor)) = &app.modal else {
        panic!("editor expected")
    };
    assert_eq!(editor.input.as_ref().unwrap().text(), "draft");
    assert!(app.notice().is_none());
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Esc);
    assert!(app.settings == original);
    assert_eq!(app.view, View::Original);
}

#[test]
fn late_open_results_do_not_reopen_a_cancelled_dialog() {
    let mut app = App::empty();
    for outcome in [late_listing(), late_image()] {
        app.open_dialog("/images".into());
        app.request_open("late.png".into(), Some("/images".into()));
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.notice(), Some("Loading late.png"));
        app.complete(done(&app, outcome));
        assert!(app.modal.is_none());
    }
}

#[test]
fn stale_open_is_ignored_and_current_open_preserves_a_new_dialog() {
    let mut app = App::empty();
    app.request_open("early.png".into(), None);
    let early = done(&app, late_image());
    app.request_open("late.png".into(), None);
    assert!(!app.complete(early));
    assert_eq!(app.notice(), Some("Loading late.png"));
    app.open_dialog("/images".into());
    assert!(app.complete(done(&app, late_image())));
    assert!(matches!(app.modal, Some(Modal::OpenFile(_))));
}

#[test]
fn key_overlay_yields_to_new_modals() {
    let mut app = App::empty();
    app.keys = Some(KeyOverlay::default());
    app.show_modal(Modal::templates());
    assert!(app.keys.is_none());
    assert!(matches!(app.modal, Some(Modal::Templates { .. })));
}

#[test]
fn reverted_grid_resize_keeps_saved_and_open_snapshots_equal() {
    let area = Rect::new(0, 0, 20, 10);
    let mut app = grid_resize_fixture();
    app.sync(area);
    app.viewport = Viewport {
        zoom: Zoom::In(1),
        x: 180,
        y: 180,
        ..Viewport::default()
    };
    app.record_saved();
    app.request_open("next.png".into(), None);
    let original = app.settings.clone();

    app.settings = Settings::for_pixels(120, 120);
    app.sync(area);
    app.settings = original;
    app.sync(area);

    assert_eq!((app.viewport.x, app.viewport.y), (180, 180));
    assert!(!app.modified());
    assert!(app.sessions.open_request.as_ref().unwrap().state == app.current_state());
    app.complete(done(
        &app,
        IoOutcome::Opened(Ok(Opened::Image {
            original: None,
            path: "next.png".into(),
            image: RgbaImage::new(1, 1),
        })),
    ));
    assert!(app.modal.is_none());
    assert_eq!(app.source_path(), Some(Path::new("next.png")));
}

fn pending_save_for_old_document() -> (App, PathBuf, u64) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.keep();
    let source = root.join("photo.png");
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    app.open_image(source.clone(), RgbaImage::new(2, 3), None);
    ctrl(&mut app, 's');
    let (job, tag) = app.take_jobs().pop().unwrap();
    let Job::Save { dir, write } = job else {
        panic!("expected save")
    };
    write(&dir).unwrap();
    (app, source, tag)
}

#[test]
fn pending_save_for_old_document_does_not_modify_new_document() {
    let (mut app, _, _) = pending_save_for_old_document();

    app.open_image("next.png".into(), RgbaImage::new(2, 3), None);

    assert!(!app.modified());
}

#[test]
fn pending_save_for_old_document_does_not_block_new_document_save() {
    let (mut app, source, _) = pending_save_for_old_document();
    app.open_image(source, RgbaImage::new(2, 3), None);

    ctrl(&mut app, 's');

    assert!(app.take_jobs().is_empty());
    assert!(matches!(app.modal, Some(Modal::Confirm { .. })));
}

#[test]
fn superseded_old_document_save_failure_does_not_make_new_document_uncertain() {
    let (mut app, source, _) = pending_save_for_old_document();
    ctrl(&mut app, 's');
    let (job, tag) = app.take_jobs().pop().unwrap();
    let Job::Save { dir, .. } = job else {
        panic!("expected save")
    };
    app.open_image("next.png".into(), RgbaImage::new(2, 3), None);

    app.complete(session_completion(tag, &dir, false));

    assert!(!app.modified());
    assert_eq!(app.source_path(), Some(Path::new("next.png")));
    assert!(app.notice().unwrap().contains("injected save failure"));
    assert_ne!(app.source_path(), Some(source.as_path()));
}
