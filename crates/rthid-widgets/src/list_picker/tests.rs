//! Buffer layout and scroll position for caller supplied selection.

use super::*;
use ratatui::{Terminal, backend::TestBackend, style::Color};

#[test]
fn row_at_uses_the_last_rendered_area_and_count() {
    let area = Rect::new(2, 3, 10, 4);
    let picker = ListView::default();
    let selected = 0;
    picker.render(
        selected,
        ["a", "b"].map(Line::raw),
        ListRender {
            block: Some(Block::bordered()),
            ..ListRender::new(area, &mut Buffer::empty(area))
        },
    );

    assert_eq!(picker.row_at(Position::new(4, 5), 2), Some(1));
    assert_eq!(picker.row_at(Position::new(4, 5), 3), None);
    assert_eq!(picker.row_at(Position::new(4, 3), 2), None);
}

#[test]
fn scrollbar_is_absent_when_items_fit() {
    let area = Rect::new(0, 0, 8, 5);
    let picker = ListView::default();
    let selected = 0;
    let mut plain = Buffer::empty(area);
    picker.render(
        selected,
        ["a", "b"].map(Line::raw),
        ListRender::new(area, &mut plain),
    );
    assert_eq!(plain[(area.right() - 1, area.y)].symbol(), " ");

    let mut bordered = Buffer::empty(area);
    picker.render(
        selected,
        ["a", "b"].map(Line::raw),
        ListRender {
            block: Some(Block::bordered()),
            ..ListRender::new(area, &mut bordered)
        },
    );
    assert_eq!(bordered[(area.right() - 1, area.y + 1)].symbol(), "│");
}

#[test]
fn scrollbar_tracks_first_and_last_offsets_without_covering_list_text() {
    let cases = [
        (None, Rect::new(0, 0, 8, 5), 0, 7),
        (Some(Block::bordered()), Rect::new(0, 0, 10, 7), 1, 9),
    ];
    for (block, area, text_x, scrollbar_x) in cases {
        let picker = ListView::default();
        let mut selected = 0;
        let mut terminal = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
        terminal
            .draw(|frame| {
                picker.render(
                    selected,
                    (0..8).map(|_| Line::raw("abcd")),
                    ListRender {
                        block: block.clone(),
                        highlight: Style::default().bg(Color::Red),
                        area,
                        buf: frame.buffer_mut(),
                    },
                );
            })
            .unwrap();
        assert_eq!(picker.offset(), 0);
        let buf = terminal.backend().buffer();
        let scrollbar_top = area.y + u16::from(block.is_some());
        let scrollbar_bottom = area.bottom() - u16::from(block.is_some());
        assert_eq!(
            buf[(text_x, area.y + u16::from(block.is_some()))].symbol(),
            ">"
        );
        assert_eq!(buf[(scrollbar_x, scrollbar_top + 1)].symbol(), "█");
        assert_ne!(buf[(scrollbar_x, scrollbar_top + 1)].bg, Color::Red);
        if block.is_some() {
            assert_eq!(buf[(scrollbar_x, area.y)].symbol(), "┐");
            assert_eq!(buf[(scrollbar_x, area.bottom() - 1)].symbol(), "┘");
        }

        selected = 7;
        terminal
            .draw(|frame| {
                picker.render(
                    selected,
                    (0..8).map(|_| Line::raw("abcd")),
                    ListRender {
                        block: block.clone(),
                        highlight: Style::default().bg(Color::Red),
                        area,
                        buf: frame.buffer_mut(),
                    },
                );
            })
            .unwrap();
        assert_eq!(picker.offset(), 3);
        let buf = terminal.backend().buffer();
        assert_eq!(buf[(scrollbar_x, scrollbar_bottom - 2)].symbol(), "█");
        let selected_y = area.bottom() - 1 - u16::from(block.is_some());
        assert_eq!(buf[(text_x + 2, selected_y)].symbol(), "a");
        assert_eq!(buf[(text_x + 2, selected_y)].bg, Color::Red);
    }
}

#[test]
fn scrollbar_tolerates_tiny_areas() {
    let picker = ListView::default();
    let selected = 3;
    for area in [Rect::ZERO, Rect::new(0, 0, 1, 1)] {
        picker.render(
            selected,
            ["a", "b", "c", "d"].map(Line::raw),
            ListRender::new(area, &mut Buffer::empty(area)),
        );
        picker.render(
            selected,
            ["a", "b", "c", "d"].map(Line::raw),
            ListRender {
                block: Some(Block::bordered()),
                ..ListRender::new(area, &mut Buffer::empty(area))
            },
        );
    }

    let area = Rect::new(0, 0, 6, 2);
    let mut buf = Buffer::empty(area);
    ListView::default().render(
        0,
        ["abcdef", "abcdef", "abcdef"].map(Line::raw),
        ListRender::new(area, &mut buf),
    );
    assert_eq!(buf[(area.right() - 1, area.y)].symbol(), "d");
}

#[test]
fn selected_row_uses_last_draw_and_excludes_hidden_selections() {
    let area = Rect::new(2, 3, 10, 4);
    let block = Block::bordered();
    let picker = ListView::default();
    let mut selected = 4;
    picker.render(
        selected,
        ["a", "b", "c", "d", "e"].map(Line::raw),
        ListRender {
            block: Some(block.clone()),
            ..ListRender::new(area, &mut Buffer::empty(area))
        },
    );
    assert_eq!(picker.offset(), 3);
    assert_eq!(
        picker.selected_row(Some(selected), area, Some(&block), 5),
        Some(Rect::new(3, 5, 8, 1))
    );
    assert_eq!(
        picker.selected_row(Some(selected), area, Some(&block), 0),
        None
    );
    selected = 2;
    assert_eq!(
        picker.selected_row(Some(selected), area, Some(&block), 5),
        None
    );
    picker.reset_scroll();
    assert_eq!(
        picker.selected_row(Some(selected), area, Some(&block), 5),
        None
    );
    selected = 0;
    assert_eq!(
        picker.selected_row(Some(selected), area, None, 5),
        Some(Rect::new(2, 3, 9, 1))
    );
    assert_eq!(
        picker.selected_row(Some(selected), Rect::ZERO, None, 5),
        None
    );
}
