use super::*;

#[test]
fn ignored_input_only_redraws_when_it_clears_visible_state() {
    let mut app = App::empty();
    let geometry = app.geometry(test_layout().preview);
    let ignored = key(KeyCode::Other);
    assert!(!app.handle_key_with_limit(ignored, &geometry, 0));
    app.set_notice("notice".into());
    assert!(app.handle_key_with_limit(ignored, &geometry, 0));
    assert!(app.notice().is_none());
    assert!(!app.finish_paste("plain text"));
    assert!(app.handle_key_with_limit(key(KeyCode::Char('?')), &geometry, 0));
    assert!(app.finish_paste("plain text"));
}

#[test]
fn tab_cycles_focus_forward() {
    let mut app = App::empty();
    assert_eq!(app.focus, Focus::Parameters);
    for expected in [
        Focus::Brush,
        Focus::Layers,
        Focus::Preview,
        Focus::Parameters,
    ] {
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.focus, expected);
    }
}

#[test]
fn backtab_cycles_focus_backward() {
    let mut app = App::empty();
    for expected in [
        Focus::Preview,
        Focus::Layers,
        Focus::Brush,
        Focus::Parameters,
    ] {
        app.handle_key(
            Key::new(
                KeyCode::BackTab,
                Modifiers {
                    shift: true,
                    ..Modifiers::NONE
                },
            ),
            &app.geometry(test_layout().preview),
        );
        assert_eq!(app.focus, expected);
    }
}

#[test]
fn escape_only_leaves_preview_focus() {
    let mut app = App::empty();
    for focus in [
        Focus::Preview,
        Focus::Parameters,
        Focus::Brush,
        Focus::Layers,
    ] {
        app.focus = focus;
        press(&mut app, KeyCode::Esc);
        assert_eq!(
            app.focus,
            if focus == Focus::Preview {
                Focus::Parameters
            } else {
                focus
            }
        );
        assert!(!app.quit);
    }
}

#[test]
fn local_keys_only_change_the_focused_block() {
    for focus in [
        Focus::Preview,
        Focus::Parameters,
        Focus::Brush,
        Focus::Layers,
    ] {
        let mut app = app_at(Setting::Brightness);
        press(&mut app, KeyCode::Char('n'));
        app.focus = focus;
        let settings = app.settings.clone();
        let brush = app.brush.controls;
        let settings_row = app.panel.selected(&GROUP_LENS);
        press(&mut app, KeyCode::Right);
        assert_eq!(
            app.settings != settings,
            focus == Focus::Parameters,
            "{focus:?}"
        );
        assert_eq!(
            app.brush.controls != brush,
            focus == Focus::Brush,
            "{focus:?}"
        );
        if focus != Focus::Parameters {
            assert_eq!(app.panel.selected(&GROUP_LENS), settings_row);
        }
    }
    let mut app = app_at(Setting::Brightness);
    app.focus = Focus::Brush;
    press(&mut app, KeyCode::Down);
    assert_eq!(app.brush.picker.selected(BrushRow::ALL.len()), Some(1));

    let mut app = app_at(Setting::Brightness);
    press(&mut app, KeyCode::Char('n'));
    app.focus = Focus::Preview;
    let revision = app.document.revision();
    for code in ['v', 'x', '[', ']'] {
        press(&mut app, KeyCode::Char(code));
    }
    assert_eq!(app.document.revision(), revision);
    assert!(app.modal.is_none());
}

#[test]
fn paste_edits_active_fields_or_requests_an_image() {
    let mut app = App::empty();
    for code in [KeyCode::Char('P'), KeyCode::Char('n'), KeyCode::Enter] {
        press(&mut app, code);
    }
    app.handle_paste("My\n Pa\tlette猫\u{1b}");
    assert_eq!(
        app.modal
            .as_mut()
            .unwrap()
            .text_input_mut()
            .unwrap()
            .as_str(),
        "My Palette猫"
    );
    assert!(jobs(&mut app).is_empty());
    press(&mut app, KeyCode::Esc);
    app.handle_paste("'/tmp/ignored.jpg'");
    assert!(jobs(&mut app).is_empty());

    app.modal = Some(Modal::templates());
    press(&mut app, KeyCode::Char('n'));
    app.handle_paste("Template");
    assert_eq!(
        app.modal
            .as_mut()
            .unwrap()
            .text_input_mut()
            .unwrap()
            .as_str(),
        "Template"
    );
    app.modal = None;
    app.handle_paste("ordinary text");
    app.handle_paste("notes.txt");
    assert!(jobs(&mut app).is_empty());
    app.handle_paste("'/tmp/My Photo.jpg'");
    assert_eq!(app.notice(), Some("Loading My Photo.jpg"));
    press(&mut app, KeyCode::Char('o'));
    app.apply(Effect::ListDir(PathBuf::from("/other"))).unwrap();
    assert!(matches!(jobs(&mut app).as_slice(), [
            Job::Open { path, dir: None, protect }, Job::List(_), Job::List(listed)
        ] if protect.is_empty() && path == &PathBuf::from("/tmp/My Photo.jpg") && listed == &PathBuf::from("/other")));
    assert!(jobs(&mut app).is_empty());

    let mut app = App::empty();
    app.open_dialog("/images".into());
    app.handle_paste(&"猫\n".repeat(100_000));
    let Some(Modal::OpenFile(picker)) = &app.modal else {
        panic!("open dialog expected")
    };
    assert!(picker.typed);
    assert_eq!(picker.input.as_str().chars().count(), PATH_MAX_CHARS);
    app.handle_paste(&format!("/{}.png", "a".repeat(5000)));
    let Some(Modal::OpenFile(picker)) = &app.modal else {
        panic!("open dialog expected")
    };
    assert_eq!(picker.input.as_str().chars().count(), PATH_MAX_CHARS);
}

#[test]
fn empty_preview_ignores_navigation_but_keeps_panel_edits() {
    let mut app = App::empty();
    app.settings.card = BUSINESS_CARD;
    assert!(app.source_path().is_none());
    assert!(app.displayed().is_none());
    assert_eq!(app.grid_size(), (0, 0));
    assert!(app.grid_cache.source.is_none());
    for focus in [false, true] {
        app.focus = if focus {
            Focus::Preview
        } else {
            Focus::Parameters
        };
        for code in [' ', '+', '=', '-', '0', 'm'] {
            press(&mut app, KeyCode::Char(code));
        }
        if focus {
            for code in [
                KeyCode::Left,
                KeyCode::Right,
                KeyCode::Up,
                KeyCode::Down,
                KeyCode::Char('h'),
                KeyCode::Char('j'),
                KeyCode::Char('k'),
                KeyCode::Char('l'),
                KeyCode::Char('H'),
                KeyCode::Char('J'),
                KeyCode::Char('K'),
                KeyCode::Char('L'),
            ] {
                press(&mut app, code);
            }
        }
        let layout = test_layout();
        app.mouse_at(
            PointerKind::Down(PointerButton::Left),
            2,
            3,
            &app.geometry(layout.preview),
            layout.screen,
        );
        assert_eq!(app.view.viewport.zoom, Zoom::Fit);
        assert_eq!((app.view.viewport.x, app.view.viewport.y), (0, 0));
        assert!(!app.view.viewport.hide_minimap);
        assert!(app.pointer.preview_drag().is_none());
        assert_eq!(app.view.mode, View::Original);
        assert_eq!(versions(&app), (0, 0));
    }
    app.focus = Focus::Parameters;
    press(&mut app, KeyCode::Right);
    assert_eq!(
        app.settings.card,
        crate::settings::Card::from_id("business-landscape")
    );
    assert!(app.displayed().is_none());
    app.open_image(PathBuf::from("first.png"), RgbaImage::new(20, 10), None);
    assert_eq!(app.grid_size(), (450, 250));
    assert!(app.displayed().is_some());
    assert_eq!(app.view.mode, View::Original);
    assert_eq!(versions(&app), (1, 0));
}

#[test]
fn quit_keys_and_ctrl_chords() {
    let mut app = app_at(Setting::Card);
    press(&mut app, KeyCode::Esc);
    assert!(!app.quit);
    press(&mut app, KeyCode::Char('q'));
    assert!(app.quit);
    let mut app = app_at(Setting::Card);
    let mut release = key(KeyCode::Char('q'));
    release.kind = KeyKind::Release;
    app.handle_key(release, &app.geometry(test_layout().preview));
    assert!(!app.quit);
    let version = versions(&app);
    ctrl(&mut app, 'r');
    app.refresh(false);
    assert_eq!(versions(&app), version);
    ctrl(&mut app, 'c');
    assert!(app.quit);
}
