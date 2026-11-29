use super::*;

#[test]
fn brush_rows_adjust_reset_and_leave_layers_addressable() {
    let mut app = App::empty();
    press(&mut app, KeyCode::Char('b'));
    assert!(!app.brush_on);
    for (index, row) in BrushRow::ALL.into_iter().enumerate() {
        app.focus = Focus::Brush;
        app.brush_picker.select(index);
        press(&mut app, KeyCode::Char('h'));
        assert!(row.changed(app.brush));
        press(&mut app, KeyCode::Char('l'));
        if row != BrushRow::Mode {
            assert!(!row.changed(app.brush));
        }
        press(&mut app, KeyCode::Right);
        assert!(row.changed(app.brush));
        press(&mut app, KeyCode::Char('d'));
        assert!(!row.changed(app.brush));
        press(&mut app, KeyCode::Left);
        press(&mut app, KeyCode::Char('d'));
    }
    assert_eq!(app.brush, Brush::default());
}

#[test]
fn brush_stroke_is_one_undo_and_rebuilds_brighter_grid() {
    let mut app = App::builtin(
        RgbaImage::from_pixel(128, 128, image::Rgba([100, 100, 100, 255])),
        None,
    );
    let screen = Rect::new(0, 0, 100, 40);
    let layout = crate::ui::layout(screen, 0);
    app.viewport.zoom = Zoom::In(1);
    app.sync(layout.preview);
    press(&mut app, KeyCode::Char('b'));
    assert!(app.brush_on);
    let geometry = app.geometry(layout.preview);
    let (x, y) = (geometry.target.x + 4, geometry.target.y + 4);
    let center = app.source_point(&geometry, x, y).unwrap();
    app.document.add_layer("Layer 1".into());
    let before = app.document.clone();
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        x,
        y,
        &geometry,
        screen,
    );
    assert!(app.stroke.is_some());
    assert_eq!(app.document.layers()[0].name, "Layer 1");
    let version = app.grid_cache.grid_version();
    app.sync(layout.preview);
    assert!(app.grid_cache.grid_version() > version);
    let grid = app.grid_cache.grid().unwrap();
    assert!(grid.get_pixel(center.0.round() as u32, center.1.round() as u32)[0] > 100);
    for offset in [3, 7, 15] {
        app.mouse_at(
            MouseEventKind::Drag(MouseButton::Left),
            x + offset,
            y,
            &geometry,
            screen,
        );
        app.sync(layout.preview);
    }
    app.mouse_at(
        MouseEventKind::Up(MouseButton::Left),
        x + 15,
        y,
        &geometry,
        screen,
    );
    assert!(app.stroke.is_none());
    assert_eq!((app.viewport.x, app.viewport.y), (0, 0));
    let painted = app.document.clone();
    press(&mut app, KeyCode::Char('u'));
    crate::document::assert_same_content(&app.document, &before);
    assert!(
        !app.document
            .target()
            .is_some_and(|index| app.document.can_undo(index))
    );
    press(&mut app, KeyCode::Char('U'));
    crate::document::assert_same_content(&app.document, &painted);
    assert!(app.brush_on);
    app.sync(layout.preview);
    let before = app.document.clone();
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        x,
        y,
        &geometry,
        screen,
    );
    app.mouse_at(
        MouseEventKind::Drag(MouseButton::Left),
        x + 5,
        y + 2,
        &geometry,
        screen,
    );
    app.mouse_at(
        MouseEventKind::Up(MouseButton::Left),
        x + 5,
        y + 2,
        &geometry,
        screen,
    );
    press(&mut app, KeyCode::Char('u'));
    crate::document::assert_same_content(&app.document, &before);
}

#[test]
fn brush_drag_without_a_dab_keeps_revision() {
    let mut app = App::builtin(RgbaImage::new(128, 128), None);
    let screen = Rect::new(0, 0, 100, 40);
    let area = crate::ui::layout(screen, 0).preview;
    app.viewport.zoom = Zoom::In(1);
    app.brush_on = true;
    app.brush.radius = 256;
    let geometry = app.geometry(area);
    let (x, y) = (geometry.target.x + 4, geometry.target.y + 4);
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        x,
        y,
        &geometry,
        screen,
    );
    let revision = app.document.revision();
    assert!(!app.mouse_at(
        MouseEventKind::Drag(MouseButton::Left),
        x + 1,
        y,
        &geometry,
        screen,
    ));
    assert_eq!(app.document.revision(), revision);
}

#[test]
fn brush_drag_across_margin_does_not_join_exit_and_entry() {
    let mut app = App::builtin(RgbaImage::new(128, 128), None);
    let screen = Rect::new(0, 0, 100, 40);
    let area = crate::ui::layout(screen, 0).preview;
    app.viewport.zoom = Zoom::In(1);
    app.brush_on = true;
    app.brush.radius = 1;
    app.brush.strength = 100;
    let geometry = app.geometry(area);
    let (x, y) = (geometry.target.x + 4, geometry.target.y + 4);
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        x,
        y,
        &geometry,
        screen,
    );
    let before = app.document.clone();
    let outside = geometry.target.x - 1;
    assert!(app.source_point(&geometry, outside, y).is_none());
    assert!(!app.mouse_at(
        MouseEventKind::Drag(MouseButton::Left),
        outside,
        y,
        &geometry,
        screen,
    ));
    assert!(app.mouse_at(
        MouseEventKind::Drag(MouseButton::Left),
        x + 24,
        y,
        &geometry,
        screen,
    ));
    let entry = app.source_point(&geometry, x + 24, y).unwrap();
    let map = &app.document.layers()[0].exposure;
    assert!(map.get(entry.0.round() as u32, entry.1.round() as u32) > 0);
    for column in x + 2..x + 23 {
        let point = app.source_point(&geometry, column, y).unwrap();
        let (px, py) = (point.0.round() as u32, point.1.round() as u32);
        assert_eq!(map.get(px, py), before.layers()[0].exposure.get(px, py));
    }
    app.mouse_at(
        MouseEventKind::Up(MouseButton::Left),
        x + 24,
        y,
        &geometry,
        screen,
    );
    assert!(app.document.undo(0));
    assert!(app.document.layers()[0].exposure.is_empty());
    assert!(
        !app.document
            .target()
            .is_some_and(|index| app.document.can_undo(index))
    );
}

#[test]
fn unchanged_strokes_keep_redo_and_auto_created_layer() {
    let mut app = App::builtin(RgbaImage::new(8, 8), None);
    app.brush.strength = 0;
    app.start_stroke((4.0, 4.0));
    app.end_stroke();
    assert_eq!(app.document.layers().len(), 1);
    assert!(!app.document.can_undo(0));
    app.brush.strength = 50;
    app.start_stroke((4.0, 4.0));
    app.end_stroke();
    assert!(app.document.undo(0));
    app.brush.strength = 0;
    app.start_stroke((4.0, 4.0));
    app.end_stroke();
    assert!(app.document.can_redo(0));
    assert!(app.document.redo(0));
}

#[test]
fn brush_toggle_ends_stroke_and_history_chords_exclude_ctrl_shift_z() {
    let mut empty = App::empty();
    press(&mut empty, KeyCode::Char('B'));
    assert_eq!(empty.brush.mode.name(), "Dodge");
    let mut app = App::builtin(RgbaImage::new(16, 16), None);
    press(&mut app, KeyCode::Char('B'));
    assert_eq!(app.brush.mode.name(), "Burn");
    assert!(!app.brush_on);
    app.brush_on = true;
    let screen = Rect::new(0, 0, 100, 40);
    let geometry = app.geometry(crate::ui::layout(screen, 0).preview);
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        geometry.target.x,
        geometry.target.y,
        &geometry,
        screen,
    );
    assert!(app.stroke.is_some());
    press(&mut app, KeyCode::Char('B'));
    assert!(app.stroke.is_none());
    assert_eq!(app.brush.mode.name(), "Dodge");
    let painted = app.document.clone();
    ctrl(&mut app, 'z');
    assert!(app.document.layers()[0].exposure.is_empty());
    for unbound in [
        KeyEvent::new(
            KeyCode::Char('z'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        ),
        KeyEvent::new(
            KeyCode::Char('Z'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        ),
    ] {
        app.handle_key(unbound, &geometry);
        assert!(app.document.layers()[0].exposure.is_empty());
    }
    ctrl(&mut app, 'y');
    crate::document::assert_same_content(&app.document, &painted);
    ctrl(&mut app, 'z');
    app.handle_key(
        KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL),
        &geometry,
    );
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        geometry.target.x,
        geometry.target.y,
        &geometry,
        screen,
    );
    assert!(app.stroke.is_some());
    ctrl(&mut app, 'z');
    assert!(app.stroke.is_none());
    crate::document::assert_same_content(&app.document, &painted);
    for overlay in [false, true] {
        app.keys_open = overlay;
        app.modal = (!overlay).then(Modal::templates);
        let revision = app.document.revision();
        for c in ['z', 'y'] {
            ctrl(&mut app, c);
        }
        assert_eq!(app.document.revision(), revision);
    }
    app.keys_open = false;
    app.modal = None;
    ctrl(&mut app, 'z');
    ctrl(&mut app, 'z');
    assert_eq!(app.notice(), Some("Layer 1: nothing to undo"));
    while app
        .document
        .target()
        .is_some_and(|index| app.document.can_redo(index))
    {
        ctrl(&mut app, 'y');
    }
    ctrl(&mut app, 'y');
    assert_eq!(app.notice(), Some("Layer 1: nothing to redo"));
}

#[test]
fn brush_at_fit_paints_source_pixels_at_the_drawn_edge() {
    let mut app = App::builtin(RgbaImage::new(16, 16), None);
    let screen = Rect::new(0, 0, 100, 40);
    app.brush_on = true;
    app.brush.radius = 1;
    let geometry = app.geometry(crate::ui::layout(screen, 0).preview);
    assert_eq!(geometry.zoom, Zoom::Fit);
    let (x, y) = (geometry.target.right() - 1, geometry.target.bottom() - 1);
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        x,
        y,
        &geometry,
        screen,
    );
    app.mouse_at(
        MouseEventKind::Up(MouseButton::Left),
        x,
        y,
        &geometry,
        screen,
    );
    assert!(app.document.layers()[0].exposure.get(15, 15) > 0);
}

#[test]
fn saturated_stroke_does_not_add_an_undo_step() {
    for can_undo in [false, true] {
        let mut app = App::builtin(RgbaImage::new(128, 128), None);
        let mut document = Document::new(128, 128);
        document.add_layer(document.next_layer_name());
        let map = &mut document.target_mut().unwrap().exposure;
        for y in 0..128 {
            for x in 0..128 {
                map.add(x, y, i16::MAX);
            }
        }
        app.document = document.clone();
        if can_undo {
            app.document.commit_stroke(0, ExposureMap::new(128, 128));
        }
        let screen = Rect::new(0, 0, 100, 40);
        let area = crate::ui::layout(screen, 0).preview;
        app.viewport.zoom = Zoom::In(1);
        app.brush_on = true;
        let geometry = app.geometry(area);
        let (x, y) = (geometry.target.x + 4, geometry.target.y + 4);
        app.mouse_at(
            MouseEventKind::Down(MouseButton::Left),
            x,
            y,
            &geometry,
            screen,
        );
        app.mouse_at(
            MouseEventKind::Drag(MouseButton::Left),
            x + 8,
            y,
            &geometry,
            screen,
        );
        app.mouse_at(
            MouseEventKind::Up(MouseButton::Left),
            x + 8,
            y,
            &geometry,
            screen,
        );
        crate::document::assert_same_content(&app.document, &document);
        assert_eq!(
            app.document
                .target()
                .is_some_and(|index| app.document.can_undo(index)),
            can_undo
        );
        let revision = app.document.revision();
        app.end_stroke();
        assert_eq!(app.document.revision(), revision);
        if can_undo {
            assert!(app.document.undo(0));
            assert!(app.document.layers()[0].exposure.is_empty());
        }
    }
}

#[test]
fn brush_rejects_hidden_target_and_minimap_and_paper_presses() {
    let mut app = App::builtin(RgbaImage::new(128, 128), None);
    let screen = Rect::new(0, 0, 100, 40);
    let area = crate::ui::layout(screen, 0).preview;
    app.viewport.zoom = Zoom::In(1);
    app.brush_on = true;
    let geometry = app.geometry(area);
    let map = geometry.minimap.unwrap();
    let revision = app.document.revision();
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        map.map.x,
        map.map.y,
        &geometry,
        screen,
    );
    assert!(app.stroke.is_none());
    assert!(app.document.layers().is_empty());
    assert_eq!(app.document.revision(), revision);
    app.mouse_at(
        MouseEventKind::Drag(MouseButton::Left),
        map.map.right() - 1,
        map.map.bottom() - 1,
        &geometry,
        screen,
    );
    assert!(app.viewport.x > 0 || app.viewport.y > 0);
    app.mouse_at(
        MouseEventKind::Up(MouseButton::Left),
        map.map.x,
        map.map.y,
        &geometry,
        screen,
    );
    press(&mut app, KeyCode::Char('n'));
    app.focus = Focus::Layers;
    press(&mut app, KeyCode::Char('v'));
    let revision = app.document.revision();
    let geometry = app.geometry(area);
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        geometry.target.x,
        geometry.target.y + 4,
        &geometry,
        screen,
    );
    assert_eq!(app.notice(), Some("target layer is hidden"));
    assert!(app.stroke.is_none());
    app.mouse_at(
        MouseEventKind::Drag(MouseButton::Left),
        geometry.target.x + 4,
        geometry.target.y + 4,
        &geometry,
        screen,
    );
    assert_eq!(app.document.revision(), revision);
    assert!(app.document.layers()[0].exposure.is_empty());
    press(&mut app, KeyCode::Char('v'));
    assert!(app.document.layers()[0].visible);
    app.settings.margin = 10;
    app.viewport = Viewport::default();
    let geometry = app.geometry(area);
    let revision = app.document.revision();
    let exposure = app.document.layers()[0].exposure.clone();
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        geometry.target.x,
        geometry.target.y,
        &geometry,
        screen,
    );
    assert!(app.stroke.is_none());
    assert_eq!(app.document.revision(), revision);
    assert_eq!(app.document.layers()[0].exposure, exposure);
    assert_ne!(app.notice(), Some("target layer is hidden"));
}

#[test]
fn stroke_ends_on_unrelated_input_and_paints_at_fit() {
    let mut app = App::builtin(RgbaImage::new(128, 128), None);
    let screen = Rect::new(0, 0, 100, 40);
    let area = crate::ui::layout(screen, 0).preview;
    app.brush_on = true;
    let geometry = app.geometry(area);
    let (x, y) = (geometry.target.x + 2, geometry.target.y + 2);
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        x,
        y,
        &geometry,
        screen,
    );
    app.mouse_at(MouseEventKind::Moved, x, y, &geometry, screen);
    assert!(!app.document.layers()[0].exposure.is_empty());

    let mut app = App::drag_fixture();
    app.brush_on = true;
    app.viewport.x = 20;
    app.viewport.y = 20;
    app.sync(area);
    for event in 0..5 {
        let geometry = app.geometry(area);
        let (x, y) = (geometry.target.x + 2, geometry.target.y + 2);
        app.mouse_at(
            MouseEventKind::Down(MouseButton::Left),
            x,
            y,
            &geometry,
            screen,
        );
        assert!(app.stroke.is_some());
        match event {
            0 => {
                app.mouse_at(MouseEventKind::Moved, x, y, &geometry, screen);
            }
            1 => {
                app.mouse_at(
                    MouseEventKind::Drag(MouseButton::Right),
                    x,
                    y,
                    &geometry,
                    screen,
                );
            }
            2 => app.handle_key(
                KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE),
                &geometry,
            ),
            3 => app.handle_paste("text"),
            _ => app.handle_key(
                KeyEvent::new_with_kind(
                    KeyCode::Char('z'),
                    KeyModifiers::NONE,
                    KeyEventKind::Release,
                ),
                &geometry,
            ),
        }
        assert!(app.stroke.is_none());
        let revision = app.document.revision();
        let viewport = (app.viewport.x, app.viewport.y);
        for column in [x + 2, x + 4] {
            app.mouse_at(
                MouseEventKind::Drag(MouseButton::Left),
                column,
                y,
                &geometry,
                screen,
            );
        }
        assert_eq!(app.document.revision(), revision);
        assert_eq!((app.viewport.x, app.viewport.y), viewport);
    }
    app.focus = Focus::Preview;
    let geometry = app.geometry(area);
    let revision = app.document.revision();
    let x = app.viewport.x;
    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE), &geometry);
    assert!(app.viewport.x > x);
    assert_eq!(app.document.revision(), revision);
}
