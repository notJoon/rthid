//! Field edits routed through the terminal editor and core dialogs.
use crate::input::Modifiers;
use crate::{
    input::{Key, KeyCode, KeyKind},
    modal::*,
    view::View,
};
use crate::{settings::Template, test_support::key};
use rthid_io::dir::Entry;
use std::path::PathBuf;

struct Harness {
    app: crate::test_support::TestApp,
}
impl Default for Harness {
    fn default() -> Self {
        Self {
            app: crate::test_support::TestApp::empty(),
        }
    }
}
impl Harness {
    fn send(&mut self, key: Key) {
        let geometry = self.app.geometry(ratatui::layout::Rect::new(0, 0, 80, 24));
        self.app.handle_key(key, &geometry);
    }
    fn press(&mut self, code: KeyCode) {
        self.send(key(code));
    }
    fn modal(&self) -> &Modal {
        self.app.modal.as_ref().unwrap()
    }
}

fn listed_open_file() -> Harness {
    let mut harness = Harness::default();
    harness.app.modal = Some(Modal::test_open_file(PathBuf::from("/images"), 1));
    harness.app.test_set_listing(
        PathBuf::from("/images"),
        vec![
            Entry {
                file_name: "..".into(),
                name: "..".into(),
                dir: true,
            },
            Entry {
                file_name: "album".into(),
                name: "album".into(),
                dir: true,
            },
            Entry {
                file_name: "photo.png".into(),
                name: "photo.png".into(),
                dir: false,
            },
        ],
    );
    harness
}

#[test]
fn open_file_routes_selected_directories_and_files() {
    let mut h = listed_open_file();
    h.press(KeyCode::Enter);
    assert!(
        matches!(h.app.take_jobs().as_slice(),[(rthid_io::io::Job::List(path),_)] if path == std::path::Path::new("/images/album"))
    );
    h.press(KeyCode::Down);
    h.press(KeyCode::Enter);
    assert!(
        matches!(h.app.take_jobs().as_slice(),[(rthid_io::io::Job::Open{path,dir:Some(dir),..},_)] if path == std::path::Path::new("photo.png") && dir == std::path::Path::new("/images"))
    );
    h.press(KeyCode::Up);
    h.press(KeyCode::Char('j'));
    assert!(matches!(h.modal(),Modal::OpenFile(p) if p.cursor.index()==1 && p.input=="/images/j"));
}

#[test]
fn open_file_routes_typed_text_then_returns_to_selection() {
    let mut h = listed_open_file();
    h.app.set_text("~/raw path.png".into());
    let mut release = key(KeyCode::Down);
    release.kind = KeyKind::Release;
    h.send(release);
    assert!(matches!(h.modal(),Modal::OpenFile(p) if p.typed));
    h.press(KeyCode::Enter);
    assert!(
        matches!(h.app.take_jobs().as_slice(),[(rthid_io::io::Job::Open{path,dir:Some(dir),..},_)] if path == std::path::Path::new("~/raw path.png") && dir == std::path::Path::new("/images"))
    );
    h.press(KeyCode::Down);
    h.press(KeyCode::Enter);
    assert!(
        matches!(h.app.take_jobs().as_slice(),[(rthid_io::io::Job::Open{path,..},_)] if path == std::path::Path::new("photo.png"))
    );
}

#[test]
fn editor_rejects_invalid_input_previews_colors_and_restores_snapshot() {
    let mut harness = Harness::default();
    harness.app.settings.tone.brightness = 0.2;
    let original = harness.app.settings.clone();
    harness.app.modal = Some(Modal::test_presets(
        &harness.app.settings,
        &harness.app.library.palettes,
    ));
    harness.press(KeyCode::Char('n'));
    harness.press(KeyCode::Enter);
    harness.press(KeyCode::Enter);
    assert!(harness.app.notice().is_some());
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
        let before = harness.app.settings.clone();
        harness.press(KeyCode::Char(c));
        assert!(harness.app.settings == before);
    }
    // Row moves and commands must not drop or misplace an open edit.
    harness.press(KeyCode::Down);
    harness.send(Key::new(KeyCode::Char('x'), Modifiers::CONTROL));
    assert!(
        matches!(harness.modal(), Modal::Editor(e) if e.cursor.selected(e.draft.colors.len() + 2) == Some(1) && e.draft.colors.len() == 2 && e.input.as_ref().is_some_and(|i| i.as_str() == "#123456"))
    );
    harness.press(KeyCode::Enter);
    assert_eq!(
        harness.app.settings.palette.colors()[0].rgb,
        [0x12, 0x34, 0x56]
    );
    assert!(
        matches!(harness.modal(), Modal::Editor(e) if e.input.is_none() && e.draft.colors[0] == "#123456")
    );
    harness.press(KeyCode::Enter);
    harness.press(KeyCode::Esc);
    assert!(matches!(harness.modal(), Modal::Editor(e) if e.input.is_none()));
    harness.press(KeyCode::Esc);
    assert!(harness.app.modal.is_none());
    assert!(harness.app.settings == original);
    assert_eq!(harness.app.view.mode, View::Original);
}

#[test]
fn template_overwrite_cancel_retains_text_cursor_and_list_selection() {
    let mut harness = Harness::default();
    let settings = harness.app.settings.clone();
    for name in ["First", "Zine"] {
        harness
            .app
            .library
            .templates
            .test_upsert(Template::test_capture(name.into(), &settings))
            .unwrap();
    }
    harness.press(KeyCode::Char('T'));
    harness.press(KeyCode::Down);
    harness.press(KeyCode::Char('n'));
    harness.press(KeyCode::Enter);
    assert!(harness.app.notice().is_some());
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
        matches!(harness.modal(), Modal::Templates { cursor: list, prompt: Some(input), confirm: None } if input.as_str() == "Zine" && list.selected(harness.app.library.templates.len()) == Some(1))
    );
    harness.press(KeyCode::Char('!'));
    assert!(
        matches!(harness.modal(), Modal::Templates { prompt: Some(input), .. } if input.as_str() == "Zi!ne")
    );
    harness.press(KeyCode::Backspace);
    harness.press(KeyCode::Enter);
    harness.press(KeyCode::Char('y'));
    assert!(harness.app.modal.is_none());
    assert!(
        harness
            .app
            .library
            .templates
            .iter()
            .any(|t| t.name == "Zine")
    );
    harness.press(KeyCode::Char('T'));
    harness.press(KeyCode::Down);

    harness.press(KeyCode::Char('x'));
    harness.press(KeyCode::Esc);
    assert!(
        matches!(harness.modal(), Modal::Templates { cursor: list, prompt: None, confirm: None } if list.selected(harness.app.library.templates.len()) == Some(1))
    );
    harness.press(KeyCode::Char('x'));
    harness.press(KeyCode::Char('y'));
    assert!(
        harness
            .app
            .library
            .templates
            .iter()
            .all(|t| t.name != "Zine")
    );
}

#[test]
fn export_fields_keep_independent_cursors_when_focus_changes() {
    let mut harness = Harness::default();
    harness.app.modal = Some(Modal::test_export_file(
        "/images".into(),
        1,
        "test.png".into(),
        harness.app.settings.card,
    ));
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
    let mut harness = Harness::default();
    harness.press(KeyCode::Char('T'));
    harness.press(KeyCode::Char('n'));
    for c in "Paper".chars() {
        harness.press(KeyCode::Char(c));
    }
    harness.press(KeyCode::Enter);
    assert!(harness.app.modal.is_none());
    assert!(
        harness
            .app
            .library
            .templates
            .iter()
            .any(|t| t.name == "Paper")
    );
}

#[test]
fn field_shortcuts_and_releases_leave_text_unchanged() {
    let mut harness = Harness::default();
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
    assert_eq!(harness.app.text_field().unwrap().value, "");
    harness.press(KeyCode::Esc);
    assert!(harness.app.text_field().is_none());
}
