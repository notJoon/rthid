use super::*;

#[test]
fn source_overwrite_error_notice_puts_the_reason_before_one_path() {
    let mut app = App::empty();

    app.request_open("source.png".into(), None);
    app.take_jobs();
    let source = PathBuf::from("/images/source.png");
    app.complete(done(
        &app,
        IoOutcome::Opened(Err(IoError {
            op: IoOp::Decode,
            path: source.clone(),
            cause: IoCause::IsSource(source),
        })),
    ));
    assert_eq!(
        app.notice(),
        Some("open: source image cannot be overwritten: /images/source.png")
    );
}

#[test]
fn stopped_decode_notice_puts_the_reason_before_one_path() {
    let mut app = App::empty();
    app.request_open("stopped.png".into(), None);
    app.take_jobs();
    app.complete(done(
        &app,
        IoOutcome::Opened(Err(IoError {
            op: IoOp::Decode,
            path: "/images/stopped.png".into(),
            cause: IoCause::Stopped,
        })),
    ));
    assert_eq!(
        app.notice(),
        Some("decode: skipped because the IO worker shut down: /images/stopped.png")
    );
}

#[test]
fn tracked_export_error_notice_puts_the_reason_before_one_path() {
    let mut exported = App::new(
        None,
        Some("/images/preview.png".into()),
        None,
        None,
        Loaded::default(),
    );
    exported.complete(done(
        &exported,
        IoOutcome::Exported(Err(IoError {
            op: IoOp::Encode,
            path: "/images/preview.png".into(),
            cause: IoCause::Io(std::io::Error::other("disk full")),
        })),
    ));
    assert_eq!(
        exported.notice(),
        Some("PNG: disk full: /images/preview.png")
    );
}

#[test]
fn untracked_export_error_notice_puts_the_reason_before_one_path() {
    let mut untracked = App::empty();
    untracked.complete(done(
        &untracked,
        IoOutcome::Exported(Err(IoError {
            op: IoOp::Encode,
            path: "/images/untracked.png".into(),
            cause: IoCause::Io(std::io::Error::other("read only")),
        })),
    ));
    assert_eq!(
        untracked.notice(),
        Some("PNG: read only: /images/untracked.png")
    );
}

fn saved(app: &mut App, text: &str) {
    app.library
        .commit(Change::RemoveTemplate("Absent".into()))
        .unwrap();
    let (tag, path, _) = queued_save(app);
    app.complete(save_done(
        tag,
        Ok(rthid_io::io::Updated {
            path,
            text: text.into(),
        }),
    ));
}

fn save_failed(app: &mut App) {
    app.library
        .commit(Change::RemoveTemplate("Absent".into()))
        .unwrap();
    let (tag, path, _) = queued_save(app);
    let error = rthid_io::io::IoError {
        op: rthid_io::io::Op::Save,
        path,
        cause: rthid_io::io::Cause::Io(std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "config.toml: file is busy",
        )),
    };
    app.complete(save_done(tag, Err(error)));
}

#[test]
fn resolved_notices_stay_resolved_during_loading() {
    for case in ["validation", "export", "listing"] {
        let mut app = if case == "export" {
            App::builtin(RgbaImage::new(2, 3), Some("preview.png".into()))
        } else {
            App::empty()
        };
        match case {
            "validation" => {
                app.handle_paste("/photo.png");
                for code in [KeyCode::Char('P'), KeyCode::Char('n'), KeyCode::Char('s')] {
                    press(&mut app, code);
                }
                for code in [
                    KeyCode::Enter,
                    KeyCode::Char('Z'),
                    KeyCode::Enter,
                    KeyCode::Char('s'),
                ] {
                    press(&mut app, code);
                }
                assert!(app.library.palettes.find("Z").is_some());
            }
            "export" => {
                app.request_open("photo.png".into(), None);
                app.complete(done(
                    &app,
                    IoOutcome::Exported(Err(failure(rthid_io::io::Op::Encode))),
                ));
                app.complete(done(&app, IoOutcome::Exported(Ok("preview.png".into()))));
            }
            "listing" => {
                press(&mut app, KeyCode::Char('o'));
                app.request_open("photo.png".into(), None);
                app.complete(done(
                    &app,
                    IoOutcome::Listed(Err(failure(rthid_io::io::Op::List))),
                ));
                app.complete(done(
                    &app,
                    IoOutcome::Listed(Ok(rthid_io::dir::Listing {
                        dir: "/images".into(),
                        entries: vec![],
                    })),
                ));
            }
            _ => unreachable!(),
        }
        app.complete(done(&app, opened_photo()));
        assert!(app.notice().is_none(), "{case}");
    }
}

#[test]
fn notice_regression_save_failure_survives_replacement_and_input() {
    let mut app = App::empty();
    app.request_open("photo.png".into(), None);
    save_failed(&mut app);
    app.set_notice("validation".into());
    press(&mut app, KeyCode::Char('x'));
    app.complete(done(&app, opened_photo()));
    assert_eq!(app.notice(), Some("config: file is busy"));
    app.set_notice("validation".into());
    save_failed(&mut app);
    assert_eq!(app.notice(), Some("config: file is busy"));
    press(&mut app, KeyCode::Char('x'));
    assert_eq!(app.notice(), Some("config: file is busy"));
    saved(&mut app, "");
    assert!(app.notice().is_none());
}

#[test]
fn notice_regression_stale_listing_error_is_dropped() {
    let mut app = App::empty();
    press(&mut app, KeyCode::Char('o'));
    let tag = app.dialog().unwrap();
    press(&mut app, KeyCode::Esc);
    for reopen in [false, true] {
        if reopen {
            press(&mut app, KeyCode::Char('o'));
        }
        app.set_notice("retained".into());
        assert!(!app.complete(Done::new(
            tag,
            std::time::Duration::ZERO,
            IoOutcome::Listed(Err(failure(rthid_io::io::Op::List)))
        )));
        assert_eq!(app.notice(), Some("retained"));
    }
}

#[test]
fn modal_pointer_motion_preserves_notice_until_an_effect() {
    let mut app = App::empty();
    app.open_dialog(".".into());
    app.set_notice("open: failed".into());
    let layout = test_layout();
    app.handle_mouse(
        mouse_event(
            MouseEventKind::Moved,
            layout.screen.width / 2,
            layout.screen.height / 2,
        ),
        &app.geometry(layout.preview),
        &layout,
    );
    assert!(matches!(app.modal, Some(Modal::OpenFile(_))));
    assert_eq!(app.notice(), Some("open: failed"));
    app.apply_step(Step {
        next: Next::Stay,
        effect: Some(Effect::Preview(app.settings.clone())),
    });
    assert!(app.notice().is_none());
}

#[test]
fn persistent_notices_follow_fallback_order_until_their_own_success() {
    let text = "version = 1\n[[palette]]\nname = 'Bad'\ncolors = ['oops']";
    let loaded = crate::store::parse(text);
    let warning = loaded.notice().unwrap();
    let mut app = App::new(None, Some("preview.png".into()), None, None, loaded);
    // A save warning can be replaced before the next draw.
    saved(&mut app, text);
    save_failed(&mut app);
    let error = failure(rthid_io::io::Op::Encode);
    let export_error = "PNG: denied: preview.png".to_string();
    app.complete(done(&app, IoOutcome::Exported(Err(error))));
    assert_eq!(app.notice(), Some(export_error.as_str()));
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.notice(), Some("config: file is busy"));
    saved(&mut app, text);
    assert_eq!(app.notice(), Some(warning.as_str()));
    saved(&mut app, "");
    assert_eq!(app.notice(), Some(export_error.as_str()));
    app.complete(done(&app, IoOutcome::Exported(Ok("preview.png".into()))));
    assert!(app.notice().is_none());
}

#[test]
fn export_success_preserves_other_sources_with_equal_text() {
    let mut app = App::new(
        None,
        Some("preview.png".into()),
        None,
        None,
        Loaded::default(),
    );
    let error = failure(rthid_io::io::Op::Encode);
    let text = "PNG: denied: preview.png".to_string();
    app.complete(done(&app, IoOutcome::Exported(Err(error))));
    app.set_notice(text.clone());
    app.complete(done(&app, IoOutcome::Exported(Ok("preview.png".into()))));
    assert_eq!(app.notice(), Some(text.as_str()));
}

#[test]
fn save_notices_preserve_unrelated_errors() {
    let loaded = crate::store::parse("version = 1\n[[palette]]\nname = 'Bad'\ncolors = ['oops']\n");
    let mut app = App::new(None, None, None, None, loaded);
    assert!(app.notice().unwrap().starts_with("config:"));
    saved(&mut app, "");
    assert!(app.notice().is_none());
    save_failed(&mut app);
    assert_eq!(app.notice(), Some("config: file is busy"));
    app.set_notice("open: failed".into());
    save_failed(&mut app);
    assert_eq!(app.notice(), Some("config: file is busy"));
    app.set_notice("open: failed".into());
    saved(&mut app, "");
    assert_eq!(app.notice(), Some("open: failed"));
    save_failed(&mut app);
    assert_eq!(app.notice(), Some("config: file is busy"));
    saved(&mut app, "");
    assert!(app.notice().is_none());
}

fn assert_successful_save_during_loading(config_only: bool) {
    let mut app = App::empty();
    app.request_open("photo.png".into(), None);
    save_failed(&mut app);
    if !config_only {
        app.set_notice("open: failed".into());
    }
    saved(&mut app, "");
    assert_eq!(app.notice(), Some("Loading photo.png"));
    app.complete(done(&app, opened_photo()));
    assert_eq!(
        app.notice(),
        if config_only {
            None
        } else {
            Some("open: failed")
        }
    );
}

#[test]
fn successful_save_clears_config_notice_during_loading() {
    assert_successful_save_during_loading(true);
}

#[test]
fn successful_save_preserves_non_config_notice_during_loading() {
    assert_successful_save_during_loading(false);
}

#[test]
fn loading_masks_notices_until_open_finishes() {
    use rthid_io::{dir::Listing, io::Op};
    for notice_kind in 0..3 {
        for result_kind in 0..3 {
            let mut app = App::empty();
            app.set_notice("Loading is only text".into());
            app.request_open("photo.png".into(), None);
            assert!(app.sessions.open_request.is_some());
            app.set_notice("earlier notice".into());
            let expected = match notice_kind {
                0 => {
                    save_failed(&mut app);
                    save_failed(&mut app);
                    "config: file is busy".to_string()
                }
                1 => {
                    app.open_dialog("/images".into());
                    let error = failure(Op::List);
                    let expected = "open: denied: failed.png".to_string();
                    app.complete(done(&app, IoOutcome::Listed(Err(error))));
                    expected
                }
                _ => {
                    let loaded = crate::store::parse("version = 99");
                    let expected = loaded.notice().unwrap();
                    saved(&mut app, "version = 99");
                    expected
                }
            };
            assert_eq!(app.notice(), Some("Loading photo.png"));
            let outcome = match result_kind {
                0 => opened_photo(),
                1 => IoOutcome::Opened(Ok(Opened::Dir(Listing {
                    dir: "/images".into(),
                    entries: vec![],
                }))),
                _ => IoOutcome::Opened(Err(failure(Op::Decode))),
            };
            let expected = if result_kind == 2 {
                "open: denied: failed.png".to_string()
            } else {
                expected
            };
            assert!(app.complete(done(&app, outcome)));
            assert!(app.sessions.open_request.is_none());
            assert_eq!(app.notice(), Some(expected.as_str()));
        }
    }
}

#[test]
fn saved_keeps_palette_selection_by_name_and_reports_warnings() {
    let mut app = App::empty();
    let preset = crate::settings::Preset {
        name: "Selected".into(),
        colors: vec!["#123456".into()],
        mode: None,
        builtin: false,
    };
    app.apply(Effect::SavePreset {
        preset,
        base: app.settings.clone(),
    })
    .unwrap();
    let settings = app.settings.clone();
    app.apply(Effect::SaveTemplate("Zine".into())).unwrap();
    let mut preset_confirm = Modal::Presets {
        list: rthid_widgets::ListPicker::new(0),
        confirm: Some((
            rthid_widgets::Confirm::new("Delete preset?").yes_label("delete"),
            crate::modal::OnYes::RemovePreset("Selected".into()),
        )),
    };
    let mut template_confirm = Modal::Templates {
        list: rthid_widgets::ListPicker::new(0),
        prompt: None,
        confirm: Some((
            rthid_widgets::Confirm::new("Delete template?").yes_label("delete"),
            crate::modal::OnYes::RemoveTemplate("Zine".into()),
        )),
    };
    let index = app.library.palettes.find("Selected").unwrap();
    let text = "version = 1\n[[palette]]\nname = 'Other'\ncolors = ['#fff']\n[[palette]]\nname = 'Selected'\ncolors = ['#123456']\n[[template]]\nname = 'Other'\n[[template]]\nname = 'Zine'\n[[palette]]\nname = 'Bad'\ncolors = ['oops']\n";
    let notice = crate::store::parse(text).notice();
    saved(&mut app, text);
    assert_eq!(app.settings.palette.name(), "Selected");
    assert!(app.settings == settings);
    assert_eq!(app.library.palettes.find("Selected"), Some(index + 1));
    assert!(app.library.templates.find("Zine").is_some());
    assert_eq!(app.notice(), notice.as_deref());
    assert!(app.notice().unwrap().contains("1 entries skipped"));
    let yes = key(KeyCode::Char('y'));
    let effect = preset_confirm
        .handle_key(yes, app.modal_ctx())
        .effect
        .unwrap();
    app.apply(effect).unwrap();
    let effect = template_confirm
        .handle_key(yes, app.modal_ctx())
        .effect
        .unwrap();
    app.apply(effect).unwrap();
    assert!(app.library.palettes.find("Other").is_some());
    assert!(app.library.palettes.find("Selected").is_none());
    assert!(app.library.templates.find("Other").is_some());
    assert!(app.library.templates.find("Zine").is_none());
    assert!(take_changes(&mut app).contains(&Change::RemovePreset("Selected".into())));
    saved(&mut app, "");
    assert!(app.notice().is_none());
}

#[test]
fn notices_and_save_blocking_survive_input() {
    for blocked in [false, true] {
        let mut templates = Templates::default();
        templates
            .upsert(Template::capture("Zine".into(), &Settings::default()))
            .unwrap();
        let mut app = App::new(
            Some((PathBuf::from("test.png"), RgbaImage::new(4, 4))),
            None,
            None,
            None,
            Loaded {
                templates: templates.clone(),
                save_blocked: blocked.then(|| "broken file".into()),
                ..Loaded::default()
            },
        );
        app.set_notice("config warning".into());
        assert_eq!(app.library.templates, templates);
        assert_eq!(app.notice(), Some("config warning"));
        assert!(app.library.unsaved().is_empty());
        app.handle_key(
            key(KeyCode::Char('x')),
            &app.geometry(Rect::new(0, 0, 20, 10)),
        );
        assert_eq!(
            app.notice(),
            blocked.then_some("config: saving disabled: broken file")
        );
        app.apply(Effect::SaveTemplate("Another".into())).unwrap();
        assert_eq!(app.library.unsaved().is_empty(), blocked);
        app.queue_save(Path::new("config.toml"), Instant::now());
        assert_eq!(
            matches!(jobs(&mut app).as_slice(), [Job::Update { .. }]),
            !blocked
        );
        app.queue_save(Path::new("config.toml"), Instant::now());
        assert!(jobs(&mut app).is_empty());
    }
}
