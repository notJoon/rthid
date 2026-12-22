use super::*;
use crate::selection::ListAction;
use crate::{
    settings::{Dither, MAX_COLORS},
    test_support::key,
};
use rthid_dither::dither::Mode;
use rthid_io::dir::Entry;

struct Harness {
    palettes: Palettes,
    templates: Templates,
    settings: Settings,
}

impl Default for Harness {
    fn default() -> Self {
        Self {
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
        modal.handle_key(key(code), self.ctx())
    }
}

#[test]
fn dropdown_skips_headers_and_mouse_never_selects_them() {
    let harness = Harness::default();
    let settings = &harness.settings;
    let context = || harness.ctx();
    let mut modal = Modal::dropdown(Setting::Dither, settings).unwrap();
    let selected = |modal: &Modal| {
        let Modal::Dropdown(dropdown) = modal else {
            panic!("dropdown expected")
        };
        dropdown.entries()[dropdown.list.selected(dropdown.entries().len()).unwrap()]
            .0
            .unwrap()
    };
    assert_eq!(selected(&modal), 0);
    modal.handle_key(key(KeyCode::Up), context());
    assert_eq!(selected(&modal), 0);
    for expected in 1..Dither::ALL.len() {
        let step = modal.handle_key(key(KeyCode::Char('j')), context());
        assert!(step.effect.is_none());
        assert_eq!(selected(&modal), expected);
    }
    modal.handle_key(key(KeyCode::Down), context());
    assert_eq!(selected(&modal), Dither::ALL.len() - 1);
    for expected in (0..Dither::ALL.len() - 1).rev() {
        modal.handle_key(key(KeyCode::Char('k')), context());
        assert_eq!(selected(&modal), expected);
    }
    let click = |row| Some(ListAction::Click(row));
    assert!(modal.handle_mouse(click(6), context()).effect.is_none());
    assert_eq!(selected(&modal), 0);
    assert!(modal.handle_mouse(click(7), context()).effect.is_none());
    assert_eq!(selected(&modal), 5);
    assert!(matches!(
        modal.handle_mouse(click(7), context()).effect,
        Some(Effect::Choose(Setting::Dither, 5))
    ));
    let outside = modal.handle_mouse(None, context());
    assert!(outside.effect.is_none() && matches!(outside.next, Next::Stay));
    let wheel = Some(ListAction::Up);
    assert!(modal.handle_mouse(wheel, context()).effect.is_none());
    assert_eq!(selected(&modal), 4);
}

#[test]
fn dropdown_confirming_current_value_closes_without_effect() {
    let harness = Harness::default();
    let settings = &harness.settings;
    let context = || harness.ctx();
    for setting in [Setting::Dither, Setting::Card, Setting::Mode] {
        let mut modal = Modal::dropdown(setting, settings).unwrap();
        let step = modal.handle_key(key(KeyCode::Enter), context());
        assert!(matches!(step.next, Next::Close));
        assert!(step.effect.is_none());
        let Modal::Dropdown(dropdown) = &modal else {
            unreachable!()
        };
        let entries = dropdown.entries();
        let selected = dropdown.list.selected(entries.len()).unwrap();
        let step = modal.handle_mouse(Some(ListAction::Click(selected)), context());
        assert!(matches!(step.next, Next::Close));
        assert!(step.effect.is_none());
    }
}

#[test]
fn session_directories_open_on_enter_and_click() {
    let temp = tempfile::tempdir().unwrap();
    let session = temp.path().join("photo.rthid");
    std::fs::create_dir(&session).unwrap();
    std::fs::write(session.join("manifest.toml"), "version = 1").unwrap();
    let harness = Harness::default();
    let context = || harness.ctx();
    let mut modal = Modal::open_file(temp.path().to_path_buf(), 1);
    let Modal::OpenFile(picker) = &mut modal else {
        unreachable!()
    };
    picker.set_listing(
        temp.path().to_path_buf(),
        vec![Entry {
            file_name: "photo.rthid".into(),
            name: "photo.rthid".into(),
            dir: true,
        }],
    );
    std::fs::remove_file(session.join("manifest.toml")).unwrap();
    assert_eq!(picker.sessions, [true]);
    let step = modal.handle_key(key(KeyCode::Enter), context());
    assert!(
        matches!(step.effect, Some(Effect::Open(path, _)) if path == std::path::Path::new("photo.rthid"))
    );
    let step = modal.handle_mouse(Some(ListAction::Click(0)), context());
    assert!(
        matches!(step.effect, Some(Effect::Open(path, _)) if path == std::path::Path::new("photo.rthid"))
    );
}

#[test]
fn open_mouse_selects_submits_and_scrolls() {
    let harness = Harness::default();
    let context = || harness.ctx();
    let mut modal = Modal::open_file("/images".into(), 1);
    let Modal::OpenFile(picker) = &mut modal else {
        unreachable!()
    };
    picker.set_listing(
        "/images".into(),
        vec![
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
    picker.typed = true;
    let click = |row| Some(ListAction::Click(row));
    assert!(modal.handle_mouse(click(1), context()).effect.is_none());
    assert!(
        matches!(&modal, Modal::OpenFile(p) if p.list.selected(p.entries.len()) == Some(1) && !p.typed)
    );
    let step = modal.handle_mouse(click(1), context());
    assert!(
        matches!(step.effect, Some(Effect::Open(path, dir)) if path == std::path::Path::new("photo.png") && dir == std::path::Path::new("/images"))
    );
    modal.handle_mouse(Some(ListAction::Up), context());
    assert!(matches!(&modal, Modal::OpenFile(p) if p.list.selected(p.entries.len()) == Some(0)));
    assert!(
        matches!(modal.handle_mouse(click(0), context()).effect, Some(Effect::ListDir(path)) if path == std::path::Path::new("/images/album"))
    );
    modal.handle_mouse(Some(ListAction::Down), context());
    assert!(matches!(&modal, Modal::OpenFile(p) if p.list.selected(p.entries.len()) == Some(1)));
    let outside = None;
    assert!(modal.handle_mouse(outside, context()).effect.is_none());
}

#[test]
fn preset_mouse_click_again_applies_selection() {
    let harness = Harness::default();
    let (palettes, settings) = (&harness.palettes, &harness.settings);
    let context = || harness.ctx();
    let mut modal = Modal::presets(settings, palettes);
    let click = Some(ListAction::Click(1));
    assert!(modal.handle_mouse(click, context()).effect.is_none());
    let step = modal.handle_mouse(click, context());
    assert!(matches!(step.next, Next::Close));
    assert!(
        matches!(step.effect, Some(Effect::Preview(s)) if s == settings.with_preset(palettes.get(1).unwrap()))
    );
    let Modal::Presets { confirm, .. } = &mut modal else {
        unreachable!()
    };
    *confirm = Some((
        Confirm::new("Delete preset?").action_label("delete"),
        OnYes::RemovePreset("Paper".into()),
    ));
    let step = modal.handle_mouse(click, context());
    assert!(step.effect.is_none());
    assert!(matches!(step.next, Next::Stay));
    assert!(matches!(
        modal,
        Modal::Presets {
            confirm: Some(_),
            ..
        }
    ));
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
fn open_file_ignores_key_releases() {
    let (harness, mut modal) = listed_open_file();
    let Modal::OpenFile(picker) = &modal else {
        unreachable!()
    };
    assert_eq!(picker.list.selected(picker.entries.len()), Some(1));
    assert_eq!(picker.input.as_str(), "/images/");
    let mut release = key(KeyCode::Char('a'));
    release.kind = KeyKind::Release;
    modal.handle_key(release, harness.ctx());
    assert!(matches!(&modal, Modal::OpenFile(picker) if !picker.typed));
}

#[test]
fn open_file_handles_parent_only_and_empty_listings() {
    let (harness, mut modal) = listed_open_file();
    let Modal::OpenFile(picker) = &mut modal else {
        unreachable!()
    };
    picker.set_listing(
        PathBuf::from("/empty"),
        vec![Entry {
            file_name: "..".into(),
            name: "..".into(),
            dir: true,
        }],
    );
    assert_eq!(picker.list.selected(picker.entries.len()), Some(0));
    picker.set_listing(PathBuf::from("/empty"), vec![]);
    assert_eq!(picker.list.selected(picker.entries.len()), None);
    assert_eq!(picker.list.index(), 0);
    assert!(!picker.typed);
    let step = modal.handle_key(key(KeyCode::Enter), harness.ctx());
    assert!(matches!(step.next, Next::Stay));
    assert!(step.effect.is_none());
    assert!(matches!(
        modal.handle_key(key(KeyCode::Esc), harness.ctx()).next,
        Next::Close
    ));
}

#[test]
#[cfg(unix)]
fn open_file_preserves_non_utf8_file_names() {
    use std::os::unix::ffi::OsStringExt;
    let harness = Harness::default();
    let file_name = std::ffi::OsString::from_vec(b"photo-\xff.png".to_vec());
    let mut modal = Modal::open_file("/images".into(), 1);
    let Modal::OpenFile(picker) = &mut modal else {
        unreachable!()
    };
    picker.set_listing(
        "/images".into(),
        vec![Entry {
            name: file_name.to_string_lossy().into_owned(),
            file_name: file_name.clone(),
            dir: false,
        }],
    );
    let step = modal.handle_key(key(KeyCode::Enter), harness.ctx());
    assert!(matches!(step.effect, Some(Effect::Open(path, _)) if path.as_os_str() == file_name));
}

#[test]
fn editor_keeps_color_bounds_and_cycles_mode() {
    let harness = Harness::default();
    let mut editor = Editor::new(&harness.ctx(), harness.palettes.get(0).unwrap().clone());
    for _ in 0..20 {
        editor.handle_key(key(KeyCode::Char('a')), &harness.ctx());
    }
    assert_eq!(editor.draft.colors.len(), MAX_COLORS);
    for _ in 0..20 {
        editor.handle_key(key(KeyCode::Char('x')), &harness.ctx());
    }
    assert_eq!(editor.draft.colors, ["#888888"]);
    editor.handle_key(key(KeyCode::Down), &harness.ctx());
    for expected in [Some(Mode::Tone), Some(Mode::Color), None] {
        editor.handle_key(key(KeyCode::Char('l')), &harness.ctx());
        assert_eq!(editor.draft.mode, expected);
    }
    editor.handle_key(key(KeyCode::Char('h')), &harness.ctx());
    assert_eq!(editor.draft.mode, Some(Mode::Color));
}

#[test]
fn preset_confirmation_protects_builtins_and_retains_selection() {
    let mut harness = Harness::default();
    let index = harness
        .palettes
        .upsert(Preset {
            name: "Paper".into(),
            colors: vec!["#123".into()],
            mode: None,
            builtin: false,
        })
        .unwrap();
    let mut modal = Modal::presets(&harness.settings, &harness.palettes);
    assert!(
        matches!(harness.press(&mut modal, KeyCode::Char('x')).effect, Some(Effect::Notice(message)) if message.contains("built-in"))
    );
    for _ in 0..index {
        harness.press(&mut modal, KeyCode::Down);
    }
    harness.press(&mut modal, KeyCode::Char('x'));
    let mut release = key(KeyCode::Char('y'));
    release.kind = KeyKind::Release;
    assert!(modal.handle_key(release, harness.ctx()).effect.is_none());
    harness.press(&mut modal, KeyCode::Char('k'));
    assert!(
        matches!(&modal, Modal::Presets { list, confirm: None } if list.selected(harness.palettes.len()) == Some(index))
    );
    harness.press(&mut modal, KeyCode::Char('x'));
    assert!(
        matches!(harness.press(&mut modal, KeyCode::Char('y')).effect, Some(Effect::RemovePreset(name)) if name == "Paper")
    );
}
