//! Selection and confirmation decisions without a terminal.

use super::*;
use crate::modal::Confirm;
use crate::test_support::key;

#[test]
fn ignores_ctrl_and_alt_but_allows_shift() {
    let mut picker = Selection::new(1);
    for modifiers in [
        Modifiers::CONTROL,
        Modifiers {
            alt: true,
            ..Modifiers::NONE
        },
        Modifiers {
            control: true,
            shift: true,
            ..Modifiers::NONE
        },
    ] {
        for code in [
            KeyCode::Char('k'),
            KeyCode::Down,
            KeyCode::Enter,
            KeyCode::Esc,
        ] {
            assert_eq!(
                picker.handle_key(Key::new(code, modifiers), 3),
                Outcome::Ignored
            );
            assert_eq!(picker.selected(3), Some(1));
        }
    }
    assert_eq!(
        picker.handle_key(
            Key::new(
                KeyCode::Down,
                Modifiers {
                    shift: true,
                    ..Modifiers::NONE
                }
            ),
            3
        ),
        Outcome::Consumed
    );
    assert_eq!(picker.selected(3), Some(2));
}

#[test]
fn navigates_clamps_and_ignores_other_keys() {
    let mut picker = Selection::new(0);
    for code in [KeyCode::Up, KeyCode::Char('k')] {
        assert_eq!(picker.handle_key(key(code), 3), Outcome::Consumed);
        assert_eq!(picker.selected(3), Some(0));
    }
    for code in [KeyCode::Down, KeyCode::Char('j'), KeyCode::Down] {
        assert_eq!(picker.handle_key(key(code), 3), Outcome::Consumed);
    }
    assert_eq!(picker.selected(3), Some(2));
    assert_eq!(
        picker.handle_key(key(KeyCode::Enter), 1),
        Outcome::Submit(0)
    );
    for code in [
        KeyCode::Char('h'),
        KeyCode::Char('l'),
        KeyCode::Char('a'),
        KeyCode::Left,
        KeyCode::Right,
        KeyCode::Home,
        KeyCode::End,
    ] {
        assert_eq!(picker.handle_key(key(code), 3), Outcome::Ignored);
    }
    assert_eq!(picker.handle_key(key(KeyCode::Enter), 0), Outcome::Consumed);
    assert_eq!(picker.selected(0), None);
    assert_eq!(picker.handle_key(key(KeyCode::Esc), 0), Outcome::Cancel);
}

#[test]
fn navigation_moves_through_headers_and_items_without_wrapping() {
    let lens = &[2, 1];
    let mut outline = Outline::new(lens);
    let expected = [Row::Item(0), Row::Item(1), Row::Header(1), Row::Item(2)];
    for row in expected {
        assert_eq!(outline.selected(), Some(row));
        assert_eq!(outline.handle_key(key(KeyCode::Down)), Outcome::Consumed);
    }
    assert_eq!(outline.selected(), Some(Row::Item(2)));
    assert_eq!(outline.handle_key(key(KeyCode::Home)), Outcome::Ignored);
    assert_eq!(outline.handle_key(key(KeyCode::End)), Outcome::Ignored);
    for _ in 0..expected.len() {
        assert_eq!(
            outline.handle_key(key(KeyCode::Char('k'))),
            Outcome::Consumed
        );
    }
    assert_eq!(outline.selected(), Some(Row::Header(0)));
}

#[test]
fn header_keys_toggle_and_follow_modifier_rules() {
    let lens = &[1];
    let mut outline = Outline::new(lens);
    outline.select(Row::Header(0));
    for code in [KeyCode::Left, KeyCode::Char('h')] {
        assert_eq!(outline.handle_key(key(code)), Outcome::Consumed);
        assert!(outline.is_collapsed(0));
    }
    for code in [KeyCode::Right, KeyCode::Char('l')] {
        assert_eq!(outline.handle_key(key(code)), Outcome::Consumed);
        assert!(!outline.is_collapsed(0));
    }
    assert_eq!(outline.handle_key(key(KeyCode::Enter)), Outcome::Consumed);
    assert!(outline.is_collapsed(0));
    for code in [KeyCode::Char('H'), KeyCode::Char('L')] {
        assert_eq!(outline.handle_key(key(code)), Outcome::Ignored);
    }
    assert_eq!(
        outline.handle_key(Key::new(
            KeyCode::Right,
            Modifiers {
                shift: true,
                ..Modifiers::NONE
            }
        )),
        Outcome::Consumed
    );
    assert!(!outline.is_collapsed(0));
    for modifiers in [
        Modifiers::CONTROL,
        Modifiers {
            alt: true,
            ..Modifiers::NONE
        },
    ] {
        assert_eq!(
            outline.handle_key(Key::new(KeyCode::Left, modifiers)),
            Outcome::Ignored
        );
        assert!(!outline.is_collapsed(0));
    }
    let release = Key {
        kind: KeyKind::Release,
        ..key(KeyCode::Left)
    };
    assert_eq!(outline.handle_key(release), Outcome::Consumed);
    assert!(!outline.is_collapsed(0));
}

#[test]
fn item_keys_submit_cancel_or_fall_through() {
    let lens = &[1];
    let mut outline = Outline::new(lens);
    assert_eq!(outline.handle_key(key(KeyCode::Enter)), Outcome::Submit(0));
    for code in [
        KeyCode::Left,
        KeyCode::Right,
        KeyCode::Char('h'),
        KeyCode::Char('l'),
    ] {
        assert_eq!(outline.handle_key(key(code)), Outcome::Ignored);
    }
    assert_eq!(outline.handle_key(key(KeyCode::Esc)), Outcome::Cancel);
}

#[test]
fn new_starts_on_the_first_item_or_first_header() {
    let outline = Outline::new(&[2, 1]);
    assert_eq!(outline.selected(), Some(Row::Item(0)));

    let outline = Outline::new(&[0, 1]);
    assert_eq!(outline.selected(), Some(Row::Header(0)));
}

#[test]
fn collapsing_and_expanding_keeps_the_cursor_on_its_header() {
    let lens = &[2, 1];
    let mut outline = Outline::new(lens);
    outline.select(Row::Header(1));
    assert_eq!(outline.handle_key(key(KeyCode::Enter)), Outcome::Consumed);
    assert_eq!(outline.selected(), Some(Row::Header(1)));
    assert!(outline.is_collapsed(1));
    assert_eq!(outline.handle_key(key(KeyCode::Right)), Outcome::Consumed);
    assert_eq!(outline.selected(), Some(Row::Header(1)));
    assert!(!outline.is_collapsed(1));
}

#[test]
fn confirms_only_y() {
    let confirm = Confirm::new("Continue?");
    assert_eq!(confirm.message(), "Continue?");
    for code in [
        KeyCode::Char('y'),
        KeyCode::Char('Y'),
        KeyCode::Enter,
        KeyCode::Esc,
    ] {
        let expected = if code == KeyCode::Char('y') {
            Outcome::Submit(())
        } else {
            Outcome::Cancel
        };
        assert_eq!(
            confirm.handle_key(Key::new(code, Modifiers::NONE)),
            expected
        );
    }
    for modifier in [
        Modifiers::CONTROL,
        Modifiers {
            alt: true,
            ..Modifiers::NONE
        },
        Modifiers {
            shift: true,
            ..Modifiers::NONE
        },
        Modifiers {
            super_key: true,
            ..Modifiers::NONE
        },
    ] {
        assert_eq!(
            confirm.handle_key(Key::new(KeyCode::Char('y'), modifier)),
            Outcome::Cancel
        );
    }
}

#[test]
fn releases_preserve_pending_confirmation_and_list_cursor() {
    let release = Key {
        kind: KeyKind::Release,
        ..key(KeyCode::Down)
    };
    assert_eq!(Confirm::new("?").handle_key(release), Outcome::Consumed);
    let mut list = Selection::new(0);
    assert_eq!(list.handle_key(release, 3), Outcome::Consumed);
    assert_eq!(list.selected(3), Some(0));
}

#[test]
fn empty_and_collapsed_groups_are_safe_and_selection_expands_items() {
    let mut outline = Outline::new(&[]);
    assert_eq!(outline.selected(), None);
    assert_eq!(outline.handle_key(key(KeyCode::Enter)), Outcome::Consumed);
    assert_eq!(outline.handle_key(key(KeyCode::Esc)), Outcome::Cancel);
    let mut outline = Outline::new(&[0, 2]);
    assert_eq!(outline.handle_key(key(KeyCode::Enter)), Outcome::Consumed);
    assert!(outline.is_collapsed(0));
    outline.select(Row::Header(1));
    assert_eq!(outline.handle_key(key(KeyCode::Left)), Outcome::Consumed);
    assert!(outline.is_collapsed(1));
    outline.select(Row::Header(0));
    assert!(outline.is_collapsed(1));
    outline.select(Row::Item(1));
    assert_eq!(outline.selected(), Some(Row::Item(1)));
    assert!(!outline.is_collapsed(1));
    outline.select(Row::Item(99));
    assert_eq!(outline.selected(), Some(Row::Item(1)));
    let mut outline = Outline::new(&[1]);
    outline.select(Row::Header(0));
    let _ = outline.handle_key(key(KeyCode::Enter));
    outline.select(Row::Header(99));
    assert_eq!(outline.selected(), Some(Row::Header(0)));
}
