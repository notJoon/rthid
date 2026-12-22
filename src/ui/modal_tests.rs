//! Field edits routed through the terminal editor and core dialogs.
use crate::input::Modifiers;
use crate::{
    input::{Key, KeyCode, KeyKind},
    modal::*,
    settings::{Palettes, Settings, Templates},
    view::View,
};
use crate::{settings::Template, test_support::key};
use rthid_io::dir::Entry;
use std::path::PathBuf;

struct Harness {
    fields: std::cell::RefCell<crate::ui::Fields>,
    palettes: Palettes,
    templates: Templates,
    settings: Settings,
}

impl Default for Harness {
    fn default() -> Self {
        Self {
            fields: Default::default(),
            palettes: Palettes::builtin(),
            templates: Templates::default(),
            settings: Settings::default(),
        }
    }
}

impl Harness {
    fn ctx(&self) -> Ctx<'_> {
        Ctx {
            palettes: &self.palettes,
            templates: &self.templates,
            settings: &self.settings,
            view: View::Original,
        }
    }

    fn press(&self, modal: &mut Modal, code: KeyCode) -> Step {
        if self.fields.borrow_mut().key(modal, key(code)) {
            return Step {
                next: Next::Stay,
                effect: None,
            };
        }
        let step = modal.handle_key(key(code), self.ctx());
        self.fields.borrow_mut().sync(Some(modal));
        step
    }
}

fn listed_open_file() -> (Harness, Modal) {
    let harness = Harness::default();
    let mut modal = Modal::open_file(PathBuf::from("/images"), 1);
    let Modal::OpenFile(picker) = &mut modal else {
        unreachable!()
    };
    picker.set_listing(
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
    (harness, modal)
}

#[test]
fn open_file_routes_selected_directories_and_files() {
    let (harness, mut modal) = listed_open_file();
    let step = modal.handle_key(key(KeyCode::Enter), harness.ctx());
    assert!(matches!(step.next, Next::Stay));
    assert!(
        matches!(step.effect, Some(Effect::ListDir(path)) if path == std::path::Path::new("/images/album"))
    );
    modal.handle_key(key(KeyCode::Down), harness.ctx());
    let step = modal.handle_key(key(KeyCode::Enter), harness.ctx());
    assert!(
        matches!(step.effect, Some(Effect::Open(path, dir)) if path == std::path::Path::new("photo.png") && dir == std::path::Path::new("/images"))
    );
    modal.handle_key(key(KeyCode::Up), harness.ctx());
    harness.press(&mut modal, KeyCode::Char('j'));
    let Modal::OpenFile(picker) = &modal else {
        unreachable!()
    };
    assert_eq!(picker.list.selected(picker.entries.len()), Some(1));
    assert_eq!(picker.input.as_str(), "/images/j");
}

#[test]
fn open_file_routes_typed_text_then_returns_to_selection() {
    let (harness, mut modal) = listed_open_file();
    let Modal::OpenFile(picker) = &mut modal else {
        unreachable!()
    };
    picker.input = "~/raw path.png".into();
    picker.typed = true;
    let mut release = key(KeyCode::Down);
    release.kind = KeyKind::Release;
    modal.handle_key(release, harness.ctx());
    assert!(matches!(&modal, Modal::OpenFile(picker) if picker.typed));
    let step = modal.handle_key(key(KeyCode::Enter), harness.ctx());
    assert!(matches!(step.next, Next::Stay));
    assert!(
        matches!(step.effect, Some(Effect::Open(path, dir)) if path == std::path::Path::new("~/raw path.png") && dir == std::path::Path::new("/images"))
    );
    modal.handle_key(key(KeyCode::Down), harness.ctx());
    let step = modal.handle_key(key(KeyCode::Enter), harness.ctx());
    assert!(
        matches!(step.effect, Some(Effect::Open(path, dir)) if path == std::path::Path::new("photo.png") && dir == std::path::Path::new("/images"))
    );
}

#[test]
fn editor_rejects_invalid_input_previews_colors_and_restores_snapshot() {
    let mut harness = Harness::default();
    harness.settings.tone.brightness = 0.2;
    let original = harness.settings.clone();
    let mut modal = Modal::presets(&harness.settings, &harness.palettes);
    let step = modal.handle_key(key(KeyCode::Char('n')), harness.ctx());
    let Next::Replace(mut modal) = step.next else {
        panic!("expected editor")
    };
    harness.press(&mut modal, KeyCode::Enter);
    assert!(matches!(
        harness.press(&mut modal, KeyCode::Enter).effect,
        Some(Effect::Notice(_))
    ));
    assert!(matches!(&modal, Modal::Editor(e) if e.input.is_some()));
    for c in "Paper".chars() {
        harness.press(&mut modal, KeyCode::Char(c));
    }
    harness.press(&mut modal, KeyCode::Enter);
    harness.press(&mut modal, KeyCode::Down);
    harness.press(&mut modal, KeyCode::Char('e'));
    for _ in 0..4 {
        harness.press(&mut modal, KeyCode::Backspace);
    }
    for c in "oops".chars() {
        harness.press(&mut modal, KeyCode::Char(c));
    }
    harness.press(&mut modal, KeyCode::Enter);
    assert!(
        matches!(&modal, Modal::Editor(e) if e.invalid_hex() && e.input.is_some() && e.draft.colors[0] == "#000")
    );
    for _ in 0..4 {
        harness.press(&mut modal, KeyCode::Backspace);
    }
    // Typing previews nothing until the value is committed.
    for c in "#123456".chars() {
        let step = harness.press(&mut modal, KeyCode::Char(c));
        assert!(step.effect.is_none());
    }
    // Row moves and commands must not drop or misplace an open edit.
    harness.press(&mut modal, KeyCode::Down);
    modal.handle_key(
        Key::new(KeyCode::Char('x'), Modifiers::CONTROL),
        harness.ctx(),
    );
    assert!(
        matches!(&modal, Modal::Editor(e) if e.rows.selected(e.draft.colors.len() + 2) == Some(1) && e.draft.colors.len() == 2 && e.input.as_ref().is_some_and(|i| i.as_str() == "#123456"))
    );
    let step = harness.press(&mut modal, KeyCode::Enter);
    assert!(matches!(step.effect, Some(Effect::Preview(s)) if s.palette.hex()[0] == "#123456"));
    assert!(
        matches!(&modal, Modal::Editor(e) if e.input.is_none() && e.draft.colors[0] == "#123456")
    );
    harness.press(&mut modal, KeyCode::Enter);
    harness.press(&mut modal, KeyCode::Esc);
    assert!(matches!(&modal, Modal::Editor(e) if e.input.is_none()));
    let step = harness.press(&mut modal, KeyCode::Esc);
    assert!(matches!(step.next, Next::Close));
    assert!(
        matches!(step.effect, Some(Effect::Restore { settings, view: View::Original }) if settings == original)
    );
}

#[test]
fn template_overwrite_cancel_retains_text_cursor_and_list_selection() {
    let mut harness = Harness::default();
    for name in ["First", "Zine"] {
        harness
            .templates
            .upsert(Template::capture(name.into(), &harness.settings))
            .unwrap();
    }
    let mut modal = Modal::templates();
    harness.press(&mut modal, KeyCode::Down);
    harness.press(&mut modal, KeyCode::Char('n'));
    assert!(matches!(
        harness.press(&mut modal, KeyCode::Enter).effect,
        Some(Effect::Notice(_))
    ));
    for c in "Zine".chars() {
        harness.press(&mut modal, KeyCode::Char(c));
    }
    harness.press(&mut modal, KeyCode::Left);
    harness.press(&mut modal, KeyCode::Left);
    harness.press(&mut modal, KeyCode::Enter);
    assert!(matches!(
        &modal,
        Modal::Templates {
            confirm: Some(_),
            ..
        }
    ));
    harness.press(&mut modal, KeyCode::Esc);
    assert!(
        matches!(&modal, Modal::Templates { list, prompt: Some(input), confirm: None } if input.as_str() == "Zine" && list.selected(harness.templates.len()) == Some(1))
    );
    harness.press(&mut modal, KeyCode::Char('!'));
    assert!(
        matches!(&modal, Modal::Templates { prompt: Some(input), .. } if input.as_str() == "Zi!ne")
    );
    harness.press(&mut modal, KeyCode::Backspace);
    harness.press(&mut modal, KeyCode::Enter);
    let step = harness.press(&mut modal, KeyCode::Char('y'));
    assert!(matches!(step.next, Next::Close));
    assert!(matches!(step.effect, Some(Effect::SaveTemplate(name)) if name == "Zine"));
    harness.press(&mut modal, KeyCode::Esc);
    harness.press(&mut modal, KeyCode::Char('x'));
    harness.press(&mut modal, KeyCode::Esc);
    assert!(
        matches!(&modal, Modal::Templates { list, prompt: None, confirm: None } if list.selected(harness.templates.len()) == Some(1))
    );
    harness.press(&mut modal, KeyCode::Char('x'));
    assert!(matches!(
        harness.press(&mut modal, KeyCode::Char('y'))
        .effect,
        Some(Effect::RemoveTemplate(name)) if name == "Zine"
    ));
}

#[test]
fn export_fields_keep_independent_cursors_when_focus_changes() {
    let harness = Harness::default();
    let mut modal = Modal::export_file(
        "/images".into(),
        1,
        "test.png".into(),
        harness.settings.card,
    );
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
        harness.press(&mut modal, code);
    }
    let Modal::OpenFile(picker) = modal else {
        unreachable!()
    };
    assert_eq!(picker.input, "axb");
    assert_eq!(picker.export.unwrap().dpi, "130");
}
