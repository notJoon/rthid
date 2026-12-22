use super::*;

#[test]
fn ignored_input_only_redraws_when_it_clears_visible_state() {
    let mut app = App::empty();
    let geometry = app.geometry(preview_area().into());
    let ignored = key(KeyCode::Other);
    assert!(!app.handle_key(ignored, &geometry));
    app.set_notice("notice".into());
    assert!(app.handle_key(ignored, &geometry));
    assert!(app.notice().is_none());
    assert_eq!(app.paste("plain text"), Paste::Handled(false));
    assert!(app.handle_key(key(KeyCode::Char('?')), &geometry));
    assert_eq!(app.paste("plain text"), Paste::Handled(true));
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
            &app.geometry(preview_area().into()),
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
        let settings_row = app.panel.selected();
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
            assert_eq!(app.panel.selected(), settings_row);
        }
    }
    let mut app = app_at(Setting::Brightness);
    app.focus = Focus::Brush;
    press(&mut app, KeyCode::Down);
    assert_eq!(app.brush.cursor.selected(BrushRow::ALL.len()), Some(1));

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
        let area = preview_area();
        app.mouse_at(
            PointerKind::Down(PointerButton::Left),
            2,
            3,
            &app.geometry(area.into()),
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
    app.handle_key(release, &app.geometry(preview_area().into()));
    assert!(!app.quit);
    let version = versions(&app);
    ctrl(&mut app, 'r');
    app.refresh(false);
    assert_eq!(versions(&app), version);
    ctrl(&mut app, 'c');
    assert!(app.quit);
}
