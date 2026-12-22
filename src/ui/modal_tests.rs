//! Field edits routed through the terminal editor and core dialogs.
use crate::test_support::key;
use rthid_app::input::Modifiers;
use rthid_app::settings::Template;
use rthid_app::{
    input::{Key, KeyCode, KeyKind},
    modal::*,
    view::View,
};

use crate::test_support::TestApp;

impl TestApp {
    fn send(&mut self, key: Key) {
        let geometry = self.geometry(ratatui::layout::Rect::new(0, 0, 80, 24));
        self.handle_key(key, &geometry);
    }
    fn modal(&self) -> &Modal {
        self.modal.as_ref().unwrap()
    }
}

#[test]
fn typing_after_file_navigation_edits_the_path() {
    let mut app = TestApp::empty();
    app.modal = Some(rthid_app::test_util::listed_open_file());
    app.press(KeyCode::Down);
    app.press(KeyCode::Up);
    app.press(KeyCode::Char('j'));
    assert!(
        matches!(app.modal(), Modal::OpenFile(p) if p.cursor.index() == 1 && p.input == "/images/j")
    );
}

#[test]
fn editor_rejects_invalid_input_previews_colors_and_restores_snapshot() {
    let mut harness = TestApp::empty();
    harness.settings.tone.brightness = 0.2;
    let original = harness.settings.clone();
    harness.press(KeyCode::Char('P'));
    harness.press(KeyCode::Char('n'));
    harness.press(KeyCode::Enter);
    harness.press(KeyCode::Enter);
    assert!(harness.notice().is_some());
    assert!(matches!(harness.modal(), Modal::Editor(e) if e.input.is_some()));
    for c in "Paper".chars() {
        harness.press(KeyCode::Char(c));
    }
    harness.press(KeyCode::Enter);
    harness.press(KeyCode::Down);
    harness.press(KeyCode::Char('e'));
    for _ in 0..4 {
        harness.press(KeyCode::Backspace);
    }
    for c in "oops".chars() {
        harness.press(KeyCode::Char(c));
    }
    harness.press(KeyCode::Enter);
    assert!(
        matches!(harness.modal(), Modal::Editor(e) if e.invalid_hex() && e.input.is_some() && e.draft.colors[0] == "#000")
    );
    for _ in 0..4 {
        harness.press(KeyCode::Backspace);
    }
    // Typing previews nothing until the value is committed.
    for c in "#123456".chars() {
        let before = harness.settings.clone();
        harness.press(KeyCode::Char(c));
        assert!(harness.settings == before);
    }
    // Row moves and commands must not drop or misplace an open edit.
    harness.press(KeyCode::Down);
    harness.send(Key::new(KeyCode::Char('x'), Modifiers::CONTROL));
    assert!(
        matches!(harness.modal(), Modal::Editor(e) if e.cursor.selected(e.draft.colors.len() + 2) == Some(1) && e.draft.colors.len() == 2 && e.input.as_ref().is_some_and(|i| i.as_str() == "#123456"))
    );
    harness.press(KeyCode::Enter);
    assert_eq!(harness.settings.palette.colors()[0].rgb, [0x12, 0x34, 0x56]);
    assert!(
        matches!(harness.modal(), Modal::Editor(e) if e.input.is_none() && e.draft.colors[0] == "#123456")
    );
    harness.press(KeyCode::Enter);
    harness.press(KeyCode::Esc);
    assert!(matches!(harness.modal(), Modal::Editor(e) if e.input.is_none()));
    harness.press(KeyCode::Esc);
    assert!(harness.modal.is_none());
    assert!(harness.settings == original);
    assert_eq!(harness.view.mode, View::Original);
}

#[test]
fn template_overwrite_cancel_retains_text_cursor_and_list_selection() {
    let mut harness = TestApp::empty();
    let settings = harness.settings.clone();
    for name in ["First", "Zine"] {
        harness
            .library
            .templates
            .upsert(Template::capture(name.into(), &settings))
            .unwrap();
    }
    harness.press(KeyCode::Char('T'));
    harness.press(KeyCode::Down);
    harness.press(KeyCode::Char('n'));
    harness.press(KeyCode::Enter);
    assert!(harness.notice().is_some());
    for c in "Zine".chars() {
        harness.press(KeyCode::Char(c));
    }
    harness.press(KeyCode::Left);
    harness.press(KeyCode::Left);
    harness.press(KeyCode::Enter);
    assert!(matches!(
        harness.modal(),
        Modal::Templates {
            confirm: Some(_),
            ..
        }
    ));
    harness.press(KeyCode::Esc);
    assert!(
        matches!(harness.modal(), Modal::Templates { cursor: list, prompt: Some(input), confirm: None } if input.as_str() == "Zine" && list.selected(harness.library.templates.len()) == Some(1))
    );
    harness.press(KeyCode::Char('!'));
    assert!(
        matches!(harness.modal(), Modal::Templates { prompt: Some(input), .. } if input.as_str() == "Zi!ne")
    );
    harness.press(KeyCode::Backspace);
    harness.press(KeyCode::Enter);
    harness.press(KeyCode::Char('y'));
    assert!(harness.modal.is_none());
    assert!(harness.library.templates.iter().any(|t| t.name == "Zine"));
    harness.press(KeyCode::Char('T'));
    harness.press(KeyCode::Down);

    harness.press(KeyCode::Char('x'));
    harness.press(KeyCode::Esc);
    assert!(
        matches!(harness.modal(), Modal::Templates { cursor: list, prompt: None, confirm: None } if list.selected(harness.library.templates.len()) == Some(1))
    );
    harness.press(KeyCode::Char('x'));
    harness.press(KeyCode::Char('y'));
    assert!(harness.library.templates.iter().all(|t| t.name != "Zine"));
}

#[test]
fn export_fields_keep_independent_cursors_when_focus_changes() {
    let mut harness = TestApp::builtin(image::RgbaImage::new(1, 1), None);
    harness.press(KeyCode::Char('E'));
    for code in [
        KeyCode::Char('a'),
        KeyCode::Char('b'),
        KeyCode::Left,
        KeyCode::F(2),
        KeyCode::Char('3'),
        KeyCode::Char('0'),
        KeyCode::Home,
        KeyCode::F(2),
        KeyCode::Char('x'),
        KeyCode::F(2),
        KeyCode::Char('1'),
    ] {
        harness.press(code);
    }
    let Modal::OpenFile(picker) = harness.modal() else {
        unreachable!()
    };
    assert_eq!(picker.input, "axb");
    assert_eq!(picker.export.as_ref().unwrap().dpi, "130");
}

#[test]
fn typed_template_name_reaches_the_library() {
    let mut harness = TestApp::empty();
    harness.press(KeyCode::Char('T'));
    harness.press(KeyCode::Char('n'));
    for c in "Paper".chars() {
        harness.press(KeyCode::Char(c));
    }
    harness.press(KeyCode::Enter);
    assert!(harness.modal.is_none());
    assert!(harness.library.templates.iter().any(|t| t.name == "Paper"));
}

#[test]
fn field_shortcuts_and_releases_leave_text_unchanged() {
    let mut harness = TestApp::empty();
    harness.press(KeyCode::Char('T'));
    harness.press(KeyCode::Char('n'));
    for modifiers in [
        Modifiers::CONTROL,
        Modifiers {
            alt: true,
            ..Modifiers::NONE
        },
    ] {
        harness.send(Key::new(KeyCode::Char('a'), modifiers));
    }
    harness.send(Key {
        kind: KeyKind::Release,
        ..key(KeyCode::Char('a'))
    });
    harness.press(KeyCode::Tab);
    harness.press(KeyCode::Char('\n'));
    assert_eq!(harness.text_field().unwrap().value, "");
    harness.press(KeyCode::Esc);
    assert!(harness.text_field().is_none());
}
