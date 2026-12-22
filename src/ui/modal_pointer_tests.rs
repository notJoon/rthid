//! Pointer routing against the rows painted by the terminal frontend.

use super::*;
use crate::{
    input::{KeyCode, Modifiers, Pointer, PointerButton, PointerKind},
    settings::Template,
    test_support::{TestApp, click, drag, key, test_layout},
};
use image::RgbaImage;
use ratatui::{Terminal, backend::TestBackend};

fn pointer_on_text(
    app: &mut TestApp,
    terminal: &mut Terminal<TestBackend>,
    text: &str,
    kind: PointerKind,
) {
    let screen = layout(terminal.size().unwrap(), app.document.layers().len());
    terminal
        .draw(|frame| draw(frame, &app.core, &screen, &mut app.renderer))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let (x, y) = buffer
        .area
        .rows()
        .find_map(|row| {
            row.columns()
                .find(|col| {
                    text.chars().enumerate().all(|(i, c)| {
                        let x = col.x + i as u16;
                        x < row.right() && buffer[(x, row.y)].symbol().starts_with(c)
                    })
                })
                .map(|col| (col.x, row.y))
        })
        .unwrap_or_else(|| panic!("missing drawn text {text}"));
    let geometry = app.geometry(screen.preview);
    app.renderer.pointer(
        &mut app.core,
        Pointer {
            x,
            y,
            kind,
            modifiers: Modifiers::NONE,
        },
        &geometry,
        &screen,
    );
}

fn index(app: &TestApp) -> usize {
    app.modal.as_ref().unwrap().cursor().unwrap().index()
}

#[test]
fn dropdown_click_ignores_headers_and_wheel_skips_them() {
    let mut app = TestApp::builtin(RgbaImage::new(4, 4), None);
    let mut terminal = Terminal::new(TestBackend::new(100, 45)).unwrap();
    let row = Setting::ALL
        .iter()
        .position(|s| *s == Setting::Dither)
        .unwrap();
    app.panel.test_select(Row::Item(row), &GROUP_LENS);
    let geometry = app.geometry(test_layout(100, 45, 0).preview);
    app.handle_key(key(KeyCode::Enter), &geometry);
    let before = index(&app);
    pointer_on_text(
        &mut app,
        &mut terminal,
        "Ordered",
        PointerKind::Down(PointerButton::Left),
    );
    assert_eq!(index(&app), before);
    pointer_on_text(
        &mut app,
        &mut terminal,
        "Sierra Lite",
        PointerKind::Down(PointerButton::Left),
    );
    let selected = index(&app);
    pointer_on_text(
        &mut app,
        &mut terminal,
        "Sierra Lite",
        PointerKind::ScrollDown,
    );
    assert_eq!(index(&app), selected + 2);
}

#[test]
fn template_and_editor_clicks_and_wheels_follow_drawn_rows() {
    let mut templates = TestApp::empty();
    let settings = templates.settings.clone();
    for name in ["Paper", "Stone"] {
        templates
            .library
            .templates
            .test_upsert(Template::test_capture(name.into(), &settings))
            .unwrap();
    }
    templates.modal = Some(Modal::test_templates());
    let mut editor = TestApp::empty();
    let geometry = editor.geometry(test_layout(100, 32, 0).preview);
    for code in [KeyCode::Char('P'), KeyCode::Char('n')] {
        editor.handle_key(key(code), &geometry);
    }
    for (mut app, label) in [(templates, "Stone |"), (editor, "#000")] {
        let mut terminal = Terminal::new(TestBackend::new(100, 32)).unwrap();
        pointer_on_text(
            &mut app,
            &mut terminal,
            label,
            PointerKind::Down(PointerButton::Left),
        );
        assert_eq!(index(&app), 1);
        pointer_on_text(&mut app, &mut terminal, label, PointerKind::ScrollUp);
        assert_eq!(index(&app), 0);
    }
}

#[test]
fn scrolled_file_picker_click_opens_the_drawn_session() {
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("Saved.rthid");
    std::fs::create_dir(&session).unwrap();
    std::fs::write(session.join("manifest.toml"), "").unwrap();
    let mut app = TestApp::empty();
    app.modal = Some(Modal::test_open_file(dir.path().into(), 1));
    app.test_set_listing(
        dir.path().into(),
        (0..20)
            .map(|i| {
                let name = if i == 18 {
                    "Saved.rthid".into()
                } else {
                    format!("image{i}.png")
                };
                rthid_io::dir::Entry {
                    file_name: name.clone().into(),
                    name,
                    dir: i == 18,
                }
            })
            .collect(),
    );
    let geometry = app.geometry(test_layout(80, 14, 0).preview);
    for _ in 0..18 {
        app.handle_key(key(KeyCode::Down), &geometry);
    }
    let mut terminal = Terminal::new(TestBackend::new(80, 14)).unwrap();
    pointer_on_text(&mut app, &mut terminal, "[session]", PointerKind::ScrollUp);
    assert!(app.renderer.lists.modal.view.offset() > 0);
    assert_eq!(index(&app), 17);
    for _ in 0..2 {
        pointer_on_text(
            &mut app,
            &mut terminal,
            "[session]",
            PointerKind::Down(PointerButton::Left),
        );
    }
    assert!(
        matches!(app.take_jobs().as_slice(),[(rthid_io::io::Job::Load {path,..},_)] if path==&session)
    );
}

#[test]
fn status_line_drag_has_no_preview_or_panel_target() {
    let mut app = TestApp::drag_fixture();
    let screen = test_layout(80, 24, app.document.layers().len());
    let geometry = app.geometry(screen.preview);
    let pos = Position::new(screen.status.x, screen.status.y);
    assert_eq!(screen.region_at(pos, &geometry), None);
    click(
        &mut app,
        geometry.area.x,
        geometry.area.y,
        &geometry,
        screen.screen,
    );
    let before = app.view.viewport;
    drag(&mut app, pos.x, pos.y, &geometry, screen.screen);
    assert_eq!(app.view.viewport, before);
    assert!(!app.dragging());
}
