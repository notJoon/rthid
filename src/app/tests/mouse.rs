use super::*;

#[test]
fn focus_click_does_not_submit_selected_dither_or_toggle_selected_layer() {
    let mut app = app_at(Setting::Dither);
    let screen = Rect::new(0, 0, 100, 40);
    let layout = crate::ui::layout(screen, 0);
    let geometry = app.geometry(layout.preview);
    render_panel(&app, layout.parameters);
    let row = app
        .panel
        .selected_row(
            layout.parameters,
            Some(&ratatui::widgets::Block::bordered()),
            &GROUP_LENS,
        )
        .unwrap();
    app.focus = Focus::Brush;
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        app.mouse_at(kind, row.x + 5, row.y, &geometry, screen);
    }
    assert_eq!(app.focus, Focus::Parameters);
    assert_eq!(app.selected_setting(), Some(Setting::Dither));
    assert!(app.modal.is_none());
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        row.x + 5,
        row.y,
        &geometry,
        screen,
    );
    assert!(matches!(app.modal, Some(Modal::Dropdown(_))));
    app.modal = None;

    press(&mut app, KeyCode::Char('n'));
    render_layers(&mut app, screen);
    let layout = crate::ui::layout(screen, app.document.layers().len());
    let target = app.document.selected();
    assert!(target.is_some());
    app.focus = Focus::Parameters;
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        app.mouse_at(
            kind,
            layout.layers.x + 5,
            layout.layers.y + 1,
            &geometry,
            screen,
        );
    }
    assert_eq!(app.focus, Focus::Layers);
    assert_eq!(app.layers.selected(app.document.layers().len()), Some(0));
    assert_eq!(app.document.selected(), target);
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        app.mouse_at(
            kind,
            layout.layers.x + 5,
            layout.layers.y + 1,
            &geometry,
            screen,
        );
    }
    assert_eq!(app.document.selected(), None);
}

#[test]
fn mouse_click_and_wheel_focus_each_block_and_keep_other_cursors() {
    let mut app = App::builtin(RgbaImage::new(4, 4), None);
    for _ in 0..12 {
        press(&mut app, KeyCode::Char('n'));
    }
    let screen = Rect::new(0, 0, 100, 40);
    let layout = crate::ui::layout(screen, 12);
    render_panel(&app, layout.parameters);
    render_layers(&mut app, screen);
    app.brush_picker.render(
        BrushRow::ALL.map(|row| ratatui::text::Line::raw(row.label(app.brush))),
        Some(ratatui::widgets::Block::bordered()),
        ratatui::style::Style::default(),
        layout.brush,
        &mut ratatui::buffer::Buffer::empty(layout.brush),
    );
    let geometry = app.geometry(layout.preview);
    for (area, focus) in [
        (layout.parameters, Focus::Parameters),
        (layout.brush, Focus::Brush),
        (layout.layers, Focus::Layers),
    ] {
        let y = area.y + if focus == Focus::Parameters { 2 } else { 1 };
        app.focus = Focus::Preview;
        assert!(app.mouse_at(
            MouseEventKind::Down(MouseButton::Left),
            area.x + 5,
            y,
            &geometry,
            screen
        ));
        assert_eq!(app.focus, focus);
        assert!(app.modal.is_none());
        app.mouse_at(
            MouseEventKind::Up(MouseButton::Left),
            area.x + 5,
            y,
            &geometry,
            screen,
        );
        app.focus = Focus::Preview;
        assert!(app.mouse_at(MouseEventKind::ScrollDown, area.x + 5, y, &geometry, screen));
        assert_eq!(app.focus, focus);
    }
    assert_eq!(app.panel.selected(&GROUP_LENS), Some(Row::Item(1)));
    assert_eq!(app.brush_picker.selected(3), Some(1));
    app.focus = Focus::Layers;
    for _ in 0..11 {
        press(&mut app, KeyCode::Down);
    }
    render_layers(&mut app, screen);
    assert!(app.layers.offset() > 0);
    let visible = app.layers.offset();
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        layout.layers.x + 3,
        layout.layers.y + 1,
        &geometry,
        screen,
    );
    assert!(!app.document.layers()[11 - visible].visible);
    assert_eq!(app.brush_picker.selected(3), Some(1));
}

#[test]
fn second_click_opens_each_parameter_list() {
    for setting in [Setting::Dither, Setting::Card, Setting::Mode] {
        let mut app = app_at(setting);
        select(&mut app, Setting::Brightness);
        let screen = Rect::new(0, 0, 100, 60);
        let layout = crate::ui::layout(screen, 0);
        render_panel(&app, layout.parameters);
        let index = Setting::ALL
            .iter()
            .position(|item| *item == setting)
            .unwrap();
        let group = if index < GROUP_LENS[0] { 1 } else { 2 };
        let row = layout.parameters.y + 1 + index as u16 + group;
        let geometry = app.geometry(layout.preview);
        app.mouse_at(
            MouseEventKind::Down(MouseButton::Left),
            layout.parameters.x + 3,
            row,
            &geometry,
            screen,
        );
        assert!(app.modal.is_none());
        assert_eq!(app.selected_setting(), Some(setting));
        app.mouse_at(
            MouseEventKind::Down(MouseButton::Left),
            layout.parameters.x + 3,
            row,
            &geometry,
            screen,
        );
        assert!(matches!(app.modal, Some(Modal::Dropdown(_))));
    }
}

#[test]
fn panel_mouse_toggles_headers_and_leaves_seed_and_numeric_rows_unchanged() {
    let mut app = App::empty();
    let screen = Rect::new(0, 0, 80, 40);
    let layout = crate::ui::layout(screen, 0);
    render_panel(&app, layout.parameters);
    let geometry = app.geometry(layout.preview);
    assert!(app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        layout.parameters.x + 1,
        layout.parameters.y + 1,
        &geometry,
        screen,
    ));
    assert!(app.panel.is_collapsed(0));

    let mut app = App::empty();
    app.settings.dither = Dither::Noise;
    app.settings.seed = 7;
    render_panel(&app, layout.parameters);
    let geometry = app.geometry(layout.preview);
    let seed_row = layout.parameters.y + 15;
    for _ in 0..2 {
        app.mouse_at(
            MouseEventKind::Down(MouseButton::Left),
            layout.parameters.x + 2,
            seed_row,
            &geometry,
            screen,
        );
    }
    assert_eq!(app.selected_setting(), Some(Setting::Seed));
    assert_eq!(app.settings.seed, 7);

    let mut app = App::builtin(RgbaImage::new(120, 120), None);
    app.settings = Settings::for_pixels(120, 120);
    app.refresh(false);
    app.viewport.zoom = Zoom::In(1);
    app.focus = Focus::Preview;
    render_panel(&app, layout.parameters);
    let geometry = app.geometry(layout.preview);
    let viewport = (app.viewport.x, app.viewport.y);
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        layout.parameters.x + 2,
        layout.parameters.y + 17,
        &geometry,
        screen,
    );
    assert_eq!(app.selected_setting(), Some(Setting::Brightness));
    assert!(app.focus != Focus::Preview);
    app.focus = Focus::Preview;
    assert!(app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        layout.parameters.x + 2,
        layout.parameters.y + 17,
        &geometry,
        screen,
    ));
    assert!(app.focus != Focus::Preview);
    assert!(press(&mut app, KeyCode::Right));
    assert_eq!((app.viewport.x, app.viewport.y), viewport);
    assert_eq!(app.settings.tone.brightness, 0.05);
}
