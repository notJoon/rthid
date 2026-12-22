//! List interactions exercised against the same terminal caches used by the app.

use super::*;
use crate::input::{
    KeyCode, Modifiers as KeyModifiers, Pointer as MouseEvent, PointerButton as MouseButton,
    PointerKind as MouseEventKind,
};
use crate::modal::Confirm;
use crate::selection::{Outcome, Outline, Row};
use crate::test_support::key;
use ratatui::{
    buffer::Buffer,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Borders,
};
use rthid_widgets::{Hint, ListRender, ListView, render_outline};

struct ListFixture {
    state: Selection,
    cache: DrawnList,
}
impl ListFixture {
    fn new(index: usize) -> Self {
        Self {
            state: Selection::test_new(index),
            cache: Default::default(),
        }
    }
    fn render<'a>(&self, items: impl IntoIterator<Item = Line<'a>>, target: ListRender<'_>) {
        self.cache
            .prepare(&self.state)
            .render(self.state.index(), items, target);
    }
    fn handle_mouse(&mut self, mouse: Pointer, len: usize) -> Outcome<usize> {
        self.state
            .test_act(self.cache.hit(&self.state, len, mouse), len)
    }
    fn selected_row(&self, area: Rect, block: Option<&Block<'_>>, len: usize) -> Option<Rect> {
        self.cache
            .view
            .selected_row(self.state.selected(len), area, block, len)
    }
}

struct OutlineFixture {
    state: Outline,
    cache: DrawnList,
}
impl OutlineFixture {
    fn new(lens: &[usize]) -> Self {
        Self {
            state: Outline::test_new(lens),
            cache: Default::default(),
        }
    }
    fn render<'a>(
        &self,
        groups: impl IntoIterator<Item = (Line<'a>, Vec<Line<'a>>)>,
        target: ListRender<'_>,
    ) {
        self.render_iter(
            groups
                .into_iter()
                .map(|(title, items)| (title, items.into_iter())),
            target,
        )
    }
    fn render_iter<'a, I: ExactSizeIterator<Item = Line<'a>>>(
        &self,
        groups: impl IntoIterator<Item = (Line<'a>, I)>,
        target: ListRender<'_>,
    ) {
        render_outline(
            self.cache.prepare(&self.state.cursor),
            self.state.cursor.index(),
            groups
                .into_iter()
                .enumerate()
                .map(|(i, (title, items))| (title, items, self.state.is_collapsed(i))),
            target,
        )
    }
    fn selected_row(&self, area: Rect, block: Option<&Block<'_>>, lens: &[usize]) -> Option<Rect> {
        let len = self.state.rows(lens).count();
        self.cache
            .view
            .selected_row(self.state.cursor.selected(len), area, block, len)
    }
    fn row_at(&self, pos: Position, lens: &[usize]) -> Option<Row> {
        if !self.cache.view.matches_groups(lens) {
            return None;
        }
        let mouse = mouse(MouseEventKind::Down(MouseButton::Left), pos.x, pos.y);
        let ListHit::Click(index) =
            self.cache
                .hit(&self.state.cursor, self.state.rows(lens).count(), mouse)?
        else {
            return None;
        };
        self.state.rows(lens).nth(index)
    }
    fn handle_mouse(&mut self, mouse: Pointer, lens: &[usize]) -> Outcome<usize> {
        let action = self
            .cache
            .view
            .matches_groups(lens)
            .then(|| {
                self.cache
                    .hit(&self.state.cursor, self.state.rows(lens).count(), mouse)
            })
            .flatten();
        self.state.test_act(action, lens)
    }
}

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> Pointer {
    Pointer {
        kind,
        x: column,
        y: row,
        modifiers: KeyModifiers::NONE,
    }
}
#[test]
fn changed_counts_and_invalidated_rows_ignore_mouse_until_rendered() {
    let area = Rect::new(0, 0, 10, 4);
    let mut picker = ListFixture::new(0);
    let render = |picker: &ListFixture, len| {
        picker.render(
            vec![Line::raw("item"); len],
            ListRender::new(area, &mut Buffer::empty(area)),
        )
    };
    render(&picker, 2);
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        x: 1,
        y: 0,
        modifiers: KeyModifiers::NONE,
    };
    assert_eq!(picker.handle_mouse(click, 3), Outcome::Ignored);
    render(&picker, 3);
    assert_eq!(picker.handle_mouse(click, 3), Outcome::Submit(0));
    picker.state.test_invalidate();
    assert_eq!(picker.handle_mouse(click, 3), Outcome::Ignored);
    render(&picker, 3);
    assert_eq!(picker.handle_mouse(click, 3), Outcome::Submit(0));
}

#[test]
fn mouse_uses_block_content_and_ignores_border() {
    let area = Rect::new(2, 3, 10, 4);
    let block = Block::bordered();
    let mut picker = ListFixture::new(1);
    let mut buf = Buffer::empty(area);
    picker.render(
        ["a", "b"].map(Line::raw),
        ListRender {
            block: Some(block.clone()),
            ..ListRender::new(area, &mut buf)
        },
    );
    assert_eq!(buf[(area.x + 3, area.y + 1)].symbol(), "a");
    let mut mouse = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        x: area.x + 3,
        y: area.y,
        modifiers: KeyModifiers::NONE,
    };
    assert_eq!(
        picker
            .cache
            .view
            .row_at_in(Position::new(mouse.x, mouse.y), area, Some(&block), 2),
        None
    );
    assert_eq!(picker.handle_mouse(mouse, 2), Outcome::Ignored);
    assert_eq!(picker.state.selected(2), Some(1));
    mouse.y += 1;
    assert_eq!(
        picker
            .cache
            .view
            .row_at_in(Position::new(mouse.x, mouse.y), area, Some(&block), 2),
        Some(0)
    );
    assert_eq!(picker.handle_mouse(mouse, 2), Outcome::Consumed);
    assert_eq!(picker.state.selected(2), Some(0));
}

#[test]
fn mouse_is_ignored_until_a_nonempty_area_is_rendered() {
    let mut picker = ListFixture::new(0);
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        x: 0,
        y: 0,
        modifiers: KeyModifiers::NONE,
    };
    assert_eq!(picker.handle_mouse(click, 1), Outcome::Ignored);
}

#[test]
fn scrollbar_reserves_a_non_border_column_for_drawing_and_hit_testing() {
    let area = Rect::new(0, 0, 8, 6);
    let block = Block::new().borders(Borders::TOP);
    let mut picker = ListFixture::new(0);
    let mut buf = Buffer::empty(area);
    picker.render(
        (0..8).map(|_| Line::raw("abcde")),
        ListRender {
            block: Some(block.clone()),
            ..ListRender::new(area, &mut buf)
        },
    );

    let scrollbar = Position::new(area.right() - 1, area.y + 1);
    assert_eq!(buf[(area.right() - 2, area.y + 1)].symbol(), "e");
    assert_eq!(buf[(scrollbar.x, scrollbar.y)].symbol(), "▲");
    assert_eq!(
        picker
            .cache
            .view
            .row_at_in(scrollbar, area, Some(&block), 8),
        None
    );
    assert_eq!(
        picker.selected_row(area, Some(&block), 8),
        Some(Rect::new(area.x, area.y + 1, area.width - 1, 1))
    );
    assert_eq!(
        picker.handle_mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                x: scrollbar.x,
                y: scrollbar.y,
                modifiers: KeyModifiers::NONE,
            },
            8,
        ),
        Outcome::Ignored
    );
}

#[test]
fn selection_matches_drawing_after_items_are_removed() {
    let picker = ListFixture::new(4);
    let area = Rect::new(0, 0, 5, 2);
    assert_eq!(picker.state.selected(5), Some(4));
    let mut buf = Buffer::empty(area);
    picker.render(["a", "b"].map(Line::raw), ListRender::new(area, &mut buf));
    assert_eq!(picker.state.selected(2), Some(1));
    assert_eq!(buf, Buffer::with_lines(["  a  ", "> b  "]));
    picker.render([], ListRender::new(area, &mut Buffer::empty(area)));
    assert_eq!(picker.state.selected(0), None);
}

#[test]
fn mouse_uses_scrolled_rows_and_ignores_empty_space() {
    let area = Rect::new(2, 3, 10, 3);
    let mut picker = ListFixture::new(4);
    picker.render(
        ["a", "b", "c", "d", "e"].map(Line::raw),
        ListRender::new(area, &mut Buffer::empty(area)),
    );
    assert_eq!(picker.cache.view.offset(), 2);
    let mut mouse = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        x: 2,
        y: 3,
        modifiers: KeyModifiers::NONE,
    };
    assert_eq!(picker.handle_mouse(mouse, 5), Outcome::Consumed);
    assert_eq!(picker.state.selected(5), Some(2));
    assert_eq!(picker.handle_mouse(mouse, 5), Outcome::Submit(2));
    mouse.kind = MouseEventKind::ScrollDown;
    assert_eq!(picker.handle_mouse(mouse, 5), Outcome::Consumed);
    assert_eq!(picker.state.selected(5), Some(3));
    mouse.kind = MouseEventKind::ScrollUp;
    assert_eq!(picker.handle_mouse(mouse, 5), Outcome::Consumed);
    assert_eq!(picker.state.selected(5), Some(2));
    mouse.x = 1;
    assert_eq!(picker.handle_mouse(mouse, 5), Outcome::Ignored);
    mouse.x = area.right() - 1;
    assert_eq!(picker.handle_mouse(mouse, 5), Outcome::Ignored);
    mouse.x = 2;
    mouse.y = 5;
    mouse.kind = MouseEventKind::Down(MouseButton::Left);
    assert_eq!(picker.handle_mouse(mouse, 3), Outcome::Ignored);
    assert_eq!(picker.handle_mouse(mouse, 0), Outcome::Ignored);
}

#[test]
fn retains_render_offset_and_resets_it() {
    let mut picker = ListFixture::new(4);
    let area = Rect::new(0, 0, 5, 2);
    let mut buf = Buffer::empty(area);
    let draw = |picker: &ListFixture, buf: &mut Buffer| {
        picker.render(
            ["a", "b", "c", "d", "e"].map(Line::raw),
            ListRender::new(area, buf),
        );
    };
    draw(&picker, &mut buf);
    assert_eq!(picker.cache.view.offset(), 3);
    assert_eq!(buf, Buffer::with_lines(["  d  ", "> e  "]));
    let _ = picker.state.test_handle_key(key(KeyCode::Up), 5);
    draw(&picker, &mut buf);
    assert_eq!(picker.cache.view.offset(), 3);
    let top = Position::new(0, 0);
    assert_eq!(picker.cache.view.row_at(top, 5), Some(3));
    picker.cache.view.reset_scroll();
    assert_eq!(picker.cache.view.offset(), 0);
    assert_eq!(picker.cache.view.row_at(top, 5), None);
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        x: top.x,
        y: top.y,
        modifiers: KeyModifiers::NONE,
    };
    assert_eq!(picker.handle_mouse(click, 5), Outcome::Ignored);
    let _ = picker.state.test_handle_key(key(KeyCode::Enter), 1);
    draw(&picker, &mut buf);
    assert_eq!(picker.cache.view.row_at(top, 5), Some(0));
    assert_eq!(picker.cache.view.offset(), 0);
    picker.render([], ListRender::new(area, &mut buf));
    assert_eq!(picker.cache.view.offset(), 0);
}
#[test]
fn selected_row_forwards_the_visible_scroll_position() {
    let lens = [4];
    let mut outline = OutlineFixture::new(&lens);
    outline.state.test_select(Row::Item(3), &lens);
    let area = Rect::new(2, 3, 12, 4);
    let block = Block::bordered();
    outline.render(
        [(Line::raw("Group"), vec![Line::raw("item"); 4])],
        ListRender {
            block: Some(block.clone()),
            ..ListRender::new(area, &mut Buffer::empty(area))
        },
    );
    assert_eq!(
        outline.selected_row(area, Some(&block), &lens),
        Some(Rect::new(3, 5, 10, 1))
    );
    outline.state.test_select(Row::Item(0), &lens);
    assert_eq!(outline.selected_row(area, Some(&block), &lens), None);
    assert_eq!(outline.selected_row(Rect::ZERO, None, &lens), None);
}

#[test]
fn collapse_and_invalidate_ignore_hits_until_render() {
    let mut outline = OutlineFixture::new(&[1, 1]);
    let area = Rect::new(0, 0, 12, 4);
    let render = |outline: &OutlineFixture| {
        let previous = outline.row_at(Position::new(2, 1), &[1, 1]);
        let groups = ["A", "B"].into_iter().enumerate().map(|(group, title)| {
            let items = std::iter::once_with(move || {
                assert_eq!(outline.row_at(Position::new(2, 1), &[1, 1]), previous);
                assert!(
                    !outline.state.is_collapsed(group),
                    "collapsed row evaluated"
                );
                Line::raw("item")
            });
            (Line::raw(title), items)
        });
        outline.render_iter(groups, ListRender::new(area, &mut Buffer::empty(area)));
    };
    render(&outline);
    assert_eq!(
        outline.row_at(Position::new(2, 2), &[1, 1]),
        Some(Row::Header(1))
    );
    outline.state.test_select(Row::Header(0), &[1, 1]);
    assert_eq!(
        outline.state.test_handle_key(key(KeyCode::Left), &[1, 1]),
        Outcome::Consumed
    );
    assert_eq!(outline.row_at(Position::new(2, 1), &[1, 1]), None);
    render(&outline);
    assert_eq!(
        outline.row_at(Position::new(2, 1), &[1, 1]),
        Some(Row::Header(1))
    );
    assert_eq!(
        outline.row_at(Position::new(2, 2), &[1, 1]),
        Some(Row::Item(1))
    );
    render(&outline);
    outline.state.cursor.test_invalidate();
    assert_eq!(outline.row_at(Position::new(2, 1), &[1, 1]), None);
}

#[test]
fn hit_rows_follow_rendered_scroll_and_exclude_borders_and_blanks() {
    let lens = [3, 0];
    let mut outline = OutlineFixture::new(&lens);
    assert_eq!(outline.row_at(Position::new(1, 1), &lens), None);
    let area = Rect::new(0, 0, 10, 4);
    outline.state.test_select(Row::Header(1), &lens);
    outline.render(
        [
            (Line::raw("A"), vec![Line::raw("a"); 3]),
            (Line::raw("B"), vec![]),
        ],
        ListRender {
            block: Some(Block::bordered()),
            ..ListRender::new(area, &mut Buffer::empty(area))
        },
    );
    assert_eq!(outline.row_at(Position::new(1, 0), &lens), None);
    assert_eq!(outline.row_at(Position::new(0, 1), &lens), None);
    assert_eq!(
        outline.row_at(Position::new(1, 1), &lens),
        Some(Row::Item(2))
    );
    assert_eq!(
        outline.row_at(Position::new(1, 2), &lens),
        Some(Row::Header(1))
    );
}

#[test]
fn mouse_ignores_counts_that_differ_from_the_last_render() {
    let area = Rect::new(0, 0, 12, 6);
    let mut outline = OutlineFixture::new(&[1, 1]);
    for lens in [[1, 1], [2, 0]] {
        outline.render(
            lens.map(|len| (Line::raw("Group"), vec![Line::raw("item"); len])),
            ListRender::new(area, &mut Buffer::empty(area)),
        );
        let position = Position::new(2, 1);
        let other = if lens == [1, 1] { [2, 0] } else { [1, 1] };
        let selected = outline.state.selected(&lens);
        assert_eq!(outline.row_at(position, &other), None);
        for kind in [
            MouseEventKind::Down(MouseButton::Left),
            MouseEventKind::ScrollDown,
        ] {
            assert_eq!(
                outline.handle_mouse(mouse(kind, 2, 1), &other),
                Outcome::Ignored
            );
        }
        assert_eq!(outline.state.selected(&lens), selected);
        assert_eq!(outline.row_at(position, &lens), Some(Row::Item(0)));
        assert_eq!(
            outline.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), 2, 1), &lens),
            Outcome::Submit(0)
        );
    }
}

#[test]
fn hints_are_owned_only_for_the_selected_header_state() {
    let lens = [1];
    let mut outline = OutlineFixture::new(&lens);
    assert_eq!(super::super::header_hints(&outline.state, &lens), &[]);
    outline.state.test_select(Row::Header(0), &lens);
    assert_eq!(
        super::super::header_hints(&outline.state, &lens),
        &[ListView::COLLAPSE, ListView::TOGGLE]
    );
    let _ = outline.state.test_handle_key(key(KeyCode::Left), &lens);
    assert_eq!(
        super::super::header_hints(&outline.state, &lens),
        &[ListView::EXPAND, ListView::TOGGLE]
    );
    assert_eq!(
        super::super::header_hints(&Outline::test_new(&[]), &[]),
        &[]
    );
}

#[test]
fn mouse_toggles_headers_submits_items_and_ignores_borders() {
    let area = Rect::new(2, 3, 12, 5);
    let block = Block::bordered();
    let lens = [1, 1];
    let mut outline = OutlineFixture::new(&lens);
    let render = |outline: &OutlineFixture| {
        outline.render(
            [
                (Line::raw("A"), vec![Line::raw("a")]),
                (Line::raw("B"), vec![Line::raw("b")]),
            ],
            ListRender {
                block: Some(block.clone()),
                ..ListRender::new(area, &mut Buffer::empty(area))
            },
        );
    };
    render(&outline);
    let border = mouse(MouseEventKind::Down(MouseButton::Left), 3, 3);
    assert_eq!(outline.handle_mouse(border, &lens), Outcome::Ignored);
    let selected_header = mouse(MouseEventKind::Down(MouseButton::Left), 3, 4);
    assert_eq!(
        outline.handle_mouse(selected_header, &lens),
        Outcome::Consumed
    );
    assert!(outline.state.is_collapsed(0));
    assert_eq!(
        outline.handle_mouse(selected_header, &lens),
        Outcome::Ignored
    );
    render(&outline);
    assert_eq!(
        outline.handle_mouse(selected_header, &lens),
        Outcome::Consumed
    );
    assert!(!outline.state.is_collapsed(0));
    render(&outline);
    let header = mouse(MouseEventKind::Down(MouseButton::Left), 3, 6);
    assert_eq!(outline.handle_mouse(header, &lens), Outcome::Consumed);
    assert_eq!(outline.state.selected(&lens), Some(Row::Header(1)));
    assert!(outline.state.is_collapsed(1));
    render(&outline);
    let item = mouse(MouseEventKind::Down(MouseButton::Left), area.right() - 2, 5);
    assert_eq!(outline.handle_mouse(item, &lens), Outcome::Consumed);
    assert_eq!(outline.handle_mouse(item, &lens), Outcome::Submit(0));
    let wheel = mouse(MouseEventKind::ScrollDown, 3, 4);
    assert_eq!(outline.handle_mouse(wheel, &lens), Outcome::Consumed);
    assert_eq!(outline.state.selected(&lens), Some(Row::Header(1)));
}

#[test]
fn render_preserves_styles_indents_and_hides_collapsed_items() {
    let area = Rect::new(0, 0, 12, 4);
    let groups = || {
        [
            (
                Line::from(Span::styled("A", Style::default().fg(Color::Red))),
                vec![Line::from(Span::styled(
                    "a",
                    Style::default().fg(Color::Blue),
                ))],
            ),
            (Line::raw("B"), vec![Line::raw("b")]),
        ]
    };
    let mut outline = OutlineFixture::new(&[1, 1]);
    outline.state.test_select(Row::Header(1), &[1, 1]);
    let _ = outline.state.test_handle_key(key(KeyCode::Left), &[1, 1]);
    let mut buf = Buffer::empty(area);
    outline.render(
        groups(),
        ListRender {
            highlight: Style::default().bg(Color::Green),
            ..ListRender::new(area, &mut buf)
        },
    );
    assert_eq!(buf[(0, 0)].symbol(), "▾");
    assert_eq!(buf[(2, 0)].fg, Color::Red);
    assert_eq!(buf[(2, 1)].symbol(), "a");
    assert_eq!(buf[(2, 1)].fg, Color::Blue);
    assert_eq!(buf[(0, 2)].symbol(), "▸");
    assert_eq!(buf[(0, 2)].bg, Color::Green);
    assert_eq!(buf[(2, 3)].symbol(), " ");

    outline.state.test_select(Row::Item(0), &[1, 1]);
    outline.render(
        groups(),
        ListRender {
            highlight: Style::default().bg(Color::Green),
            ..ListRender::new(area, &mut buf)
        },
    );
    assert_eq!(buf[(0, 1)].symbol(), ">");
    assert_eq!(buf[(2, 1)].symbol(), "a");
    assert_eq!(buf[(2, 1)].fg, Color::Blue);
    assert_eq!(buf[(2, 1)].bg, Color::Green);
}

#[test]
fn empty_and_changing_groups_are_safe_and_selection_expands_items() {
    let mut outline = OutlineFixture::new(&[]);
    assert_eq!(outline.state.selected(&[]), None);
    assert_eq!(
        outline.state.test_handle_key(key(KeyCode::Enter), &[]),
        Outcome::Consumed
    );
    assert_eq!(
        outline.state.test_handle_key(key(KeyCode::Esc), &[]),
        Outcome::Cancel
    );
    assert_eq!(
        outline.state.test_handle_key(key(KeyCode::Enter), &[0]),
        Outcome::Consumed
    );
    assert!(outline.state.is_collapsed(0));
    outline.state.test_select(Row::Header(1), &[0, 2]);
    assert_eq!(
        outline.state.test_handle_key(key(KeyCode::Left), &[0, 2]),
        Outcome::Consumed
    );
    assert!(outline.state.is_collapsed(1));
    outline.state.test_select(Row::Header(0), &[0]);
    assert!(outline.state.is_collapsed(1));
    outline.state.test_select(Row::Item(1), &[0, 2]);
    assert_eq!(outline.state.selected(&[0, 2]), Some(Row::Item(1)));
    assert!(!outline.state.is_collapsed(1));
    outline.state.test_select(Row::Item(99), &[0, 2]);
    assert_eq!(outline.state.selected(&[0, 2]), Some(Row::Item(1)));
    outline.state.test_select(Row::Header(99), &[1]);
    assert_eq!(outline.state.selected(&[1]), Some(Row::Header(0)));
    outline.render(
        [(Line::raw("A"), vec![Line::raw("a")])],
        ListRender::new(Rect::ZERO, &mut Buffer::empty(Rect::ZERO)),
    );
}

#[test]
fn retains_scroll_offset_across_frames() {
    let area = Rect::new(0, 0, 8, 2);
    let groups = || {
        [
            (
                Line::raw("A"),
                vec![Line::raw("a"), Line::raw("b"), Line::raw("c")],
            ),
            (Line::raw("B"), vec![]),
        ]
    };
    let lens = [3, 0];
    let mut outline = OutlineFixture::new(&lens);
    outline.state.test_select(Row::Header(1), &lens);
    let mut buf = Buffer::empty(area);
    outline.render(groups(), ListRender::new(area, &mut buf));
    assert_eq!(buf[(2, 0)].symbol(), "c");
    assert_eq!(buf[(0, 1)].symbol(), "▾");

    let item = mouse(MouseEventKind::Down(MouseButton::Left), 0, 0);
    assert_eq!(outline.handle_mouse(item, &lens), Outcome::Consumed);
    assert_eq!(outline.state.selected(&lens), Some(Row::Item(2)));
    outline.render(groups(), ListRender::new(area, &mut buf));
    assert_eq!(buf[(2, 0)].symbol(), "c");

    let header = mouse(MouseEventKind::Down(MouseButton::Left), 0, 1);
    assert_eq!(outline.handle_mouse(header, &lens), Outcome::Consumed);
    assert_eq!(outline.state.selected(&lens), Some(Row::Header(1)));
    assert!(outline.state.is_collapsed(1));
}
#[test]
fn body_has_detail_action_and_bold_keys() {
    let confirm =
        Confirm::test_question("Discard?", "discard changes", Some("Edits will be lost."));
    let lines = super::super::confirm_lines(&confirm);
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0].to_string(), "Edits will be lost.");
    assert_eq!(lines[1].to_string(), "");
    assert_eq!(
        lines[2].to_string(),
        "y  discard changes     Esc / any other key  cancel"
    );
    for index in [0, 4] {
        assert!(
            lines[2].spans[index]
                .style
                .add_modifier
                .contains(Modifier::BOLD)
        );
    }
    assert_eq!(
        super::super::modal::confirm_hints(&confirm),
        [
            Hint::new("y", "discard changes"),
            rthid_widgets::Confirm::CANCEL
        ]
    );
    assert_eq!(
        super::super::confirm_lines(&Confirm::test_question("Continue?", "yes", None)).len(),
        2
    );
}
