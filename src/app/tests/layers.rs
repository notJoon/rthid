use super::*;

#[test]
fn layer_creation_and_history_work_from_every_focus() {
    for focus in [
        Focus::Preview,
        Focus::Parameters,
        Focus::Brush,
        Focus::Layers,
    ] {
        let mut app = App::builtin(RgbaImage::new(4, 4), None);
        app.focus = focus;
        press(&mut app, KeyCode::Char('n'));
        assert_eq!(app.focus, focus);
        assert_eq!(app.layers.selected(1), Some(0));
        app.document.paint(0, |map| map.add(0, 0, 256));
        app.document.commit_stroke(0, ExposureMap::new(4, 4));
        press(&mut app, KeyCode::Char('u'));
        assert!(app.document.can_redo(0));
        press(&mut app, KeyCode::Char('U'));
        assert!(app.document.can_undo(0));
        ctrl(&mut app, 'z');
        assert!(app.document.can_redo(0));
        ctrl(&mut app, 'y');
        assert!(app.document.can_undo(0));
    }
}

#[test]
fn undo_keys_stay_on_the_target_layer_and_name_it() {
    let mut app = App::builtin(RgbaImage::new(8, 8), None);
    app.start_stroke((4.0, 4.0));
    app.end_stroke();
    let first = app.document.layers()[0].exposure.clone();
    press(&mut app, KeyCode::Char('n'));
    app.start_stroke((4.0, 4.0));
    app.end_stroke();
    app.document.select(None);
    ctrl(&mut app, 'z');
    assert_eq!(app.notice(), Some("Layer 2: undo"));
    ctrl(&mut app, 'z');
    assert_eq!(app.notice(), Some("Layer 2: nothing to undo"));
    assert_eq!(app.document.layers()[0].exposure, first);
    assert!(app.document.layers()[1].exposure.is_empty());
    ctrl(&mut app, 'y');
    assert_eq!(app.notice(), Some("Layer 2: redo"));
    ctrl(&mut app, 'y');
    assert_eq!(app.notice(), Some("Layer 2: nothing to redo"));
    app.document.select(Some(0));
    ctrl(&mut app, 'z');
    assert_eq!(app.notice(), Some("Layer 1: undo"));
    assert!(app.document.layers()[0].exposure.is_empty());
    assert!(!app.document.layers()[1].exposure.is_empty());
}

#[test]
fn hidden_target_refuses_undo_and_redo() {
    for undo in [true, false] {
        let mut app = App::builtin(RgbaImage::new(8, 8), None);
        app.start_stroke((4.0, 4.0));
        app.end_stroke();
        if !undo {
            assert!(app.document.undo(0));
        }
        app.document.set_visible(0, false);
        let before = app.document.clone();

        press(&mut app, KeyCode::Char(if undo { 'u' } else { 'U' }));

        crate::document::assert_same_content(&app.document, &before);
        assert_eq!(app.notice(), Some("target layer is hidden"));
    }
}

#[test]
fn layer_delete_requires_y_and_cannot_be_undone() {
    for key in [
        KeyCode::Char('n'),
        KeyCode::Char('x'),
        KeyCode::Char('Y'),
        KeyCode::Enter,
        KeyCode::Esc,
        KeyCode::Char('y'),
    ] {
        let mut app = App::builtin(RgbaImage::new(8, 8), None);
        press(&mut app, KeyCode::Char('n'));
        app.start_stroke((4.0, 4.0));
        app.end_stroke();
        press(&mut app, KeyCode::Char('n'));
        app.start_stroke((4.0, 4.0));
        app.end_stroke();
        let before = app.document.clone();
        let revision = app.document.revision();
        app.focus = Focus::Layers;
        press(&mut app, KeyCode::Char('x'));
        assert_eq!(app.document.revision(), revision);
        let Some(Modal::Confirm { question, .. }) = &app.modal else {
            panic!("missing confirmation")
        };
        assert_eq!(question.message(), "Delete Layer 2?");
        assert_eq!(
            question.lines()[0].to_string(),
            "Its brush strokes and their undo history are lost."
        );
        assert_eq!(question.hints()[0].label, "delete");
        press(&mut app, key);
        assert!(app.modal.is_none());
        if key == KeyCode::Char('y') {
            assert_eq!(app.document.layers().len(), 1);
            assert_ne!(app.document.revision(), revision);
            ctrl(&mut app, 'z');
            assert_eq!(app.document.layers().len(), 1);
            assert_eq!(app.notice(), Some("Layer 1: undo"));
        } else {
            assert_eq!(app.document, before);
            assert!(app.document.can_undo(1));
        }
    }
}

/// Asserts the cursor row, selection and edit target are the named layer.
fn assert_cursor_targets(app: &App, name: &str) {
    let row = app.layers.selected(app.document.layers().len()).unwrap();
    let index = app.layer_index(row).unwrap();
    assert_eq!(app.document.layers()[index].name, name);
    assert_eq!(app.document.selected(), Some(index));
    assert_eq!(app.document.target(), Some(index));
}

#[test]
fn deleting_bottom_layer_targets_layer_above_at_cursor() {
    let mut app = App::builtin(RgbaImage::new(4, 4), None);
    for _ in 0..3 {
        press(&mut app, KeyCode::Char('n'));
    }
    app.focus = Focus::Layers;
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('['));
    assert_eq!(
        app.document
            .layers()
            .iter()
            .rev()
            .map(|layer| layer.name.as_str())
            .collect::<Vec<_>>(),
        ["Layer 3", "Layer 1", "Layer 2"]
    );
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Char('y'));

    assert_cursor_targets(&app, "Layer 1");
}

#[test]
fn deleting_middle_layer_targets_layer_below_at_cursor() {
    let mut app = App::builtin(RgbaImage::new(4, 4), None);
    for _ in 0..3 {
        press(&mut app, KeyCode::Char('n'));
    }
    app.focus = Focus::Layers;
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Char('y'));

    assert_cursor_targets(&app, "Layer 1");
}

#[test]
fn deleting_non_target_layer_targets_layer_below_at_cursor() {
    let mut app = App::builtin(RgbaImage::new(4, 4), None);
    for _ in 0..4 {
        press(&mut app, KeyCode::Char('n'));
    }
    app.focus = Focus::Layers;
    for _ in 0..3 {
        press(&mut app, KeyCode::Down);
    }
    press(&mut app, KeyCode::Enter);
    assert_eq!(
        app.document.layers()[app.document.target().unwrap()].name,
        "Layer 1"
    );
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Char('y'));

    assert_cursor_targets(&app, "Layer 2");
}

#[test]
fn layer_keys_history_targets_names_and_cursor() {
    let mut app = App::builtin(RgbaImage::new(4, 4), None);
    press(&mut app, KeyCode::Char('u'));
    assert_eq!(app.notice(), Some("nothing to undo"));
    press(&mut app, KeyCode::Char('U'));
    assert_eq!(app.notice(), Some("nothing to redo"));
    for _ in 0..2 {
        press(&mut app, KeyCode::Char('n'));
    }
    assert_eq!(app.document.layers()[0].name, "Layer 1");
    assert_eq!(app.document.layers()[1].name, "Layer 2");
    assert_eq!(app.layer_index(0), Some(1));
    assert_eq!(app.layer_index(1), Some(0));
    app.focus = Focus::Layers;
    let revision = app.document.revision();
    let versions = versions(&app);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.document.selected(), None);
    assert_eq!(app.document.target(), Some(1));
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.document.selected(), Some(1));
    assert_eq!(app.document.revision(), revision);
    assert_eq!(versions, self::versions(&app));
    press(&mut app, KeyCode::Char(']'));
    assert_eq!(app.document.revision(), revision);
    press(&mut app, KeyCode::Char('['));
    assert_eq!(app.document.layers()[0].name, "Layer 2");
    assert_eq!(
        app.layers.selected(app.document.layers().len()),
        Some(app.document.layers().len() - 1)
    );
    let revision = app.document.revision();
    press(&mut app, KeyCode::Char('['));
    assert_eq!(app.document.revision(), revision);
    press(&mut app, KeyCode::Char(']'));
    press(&mut app, KeyCode::Char('v'));
    assert!(!app.document.layers()[1].visible);
    app.select_layer_row(0);
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(app.layers.selected(app.document.layers().len()), Some(0));
    assert_eq!(app.document.target(), Some(0));
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.document.layers()[1].name, "Layer 1");
    app.focus = Focus::Preview;
    press(&mut app, KeyCode::Char('u'));
    assert_eq!(app.document.layers().len(), 2);
    assert_eq!(
        app.layers.selected(app.document.layers().len()),
        Some(app.document.layers().len() - 1 - 1)
    );
    press(&mut app, KeyCode::Char('U'));
    assert_eq!(app.document.layers().len(), 2);
    app.layers.select(1);
    app.open_image("next.png".into(), RgbaImage::new(2, 2));
    app.document.add_layer("First".into());
    app.document.add_layer("Second".into());
    assert_eq!(app.layers.selected(app.document.layers().len()), Some(1));
    assert_eq!(app.document.target(), Some(1));
    assert!(
        !app.document
            .target()
            .is_some_and(|index| app.document.can_undo(index))
    );

    let mut app = App::builtin(RgbaImage::new(4, 4), None);
    for _ in 0..3 {
        press(&mut app, KeyCode::Char('n'));
    }
    app.focus = Focus::Layers;
    app.layers.select(1);
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(app.layers.selected(app.document.layers().len()), Some(1));
    assert_eq!(app.document.target(), Some(0));
    assert_eq!(app.layer_index(1), Some(0));
}

#[test]
fn layer_keys_require_source_and_modal_keeps_input() {
    let mut app = App::empty();
    for code in ['n', 'u', 'U', 'v', 'x', '[', ']'] {
        press(&mut app, KeyCode::Char(code));
    }
    assert!(app.document.layers().is_empty());
    assert!(app.notice().is_none());
    let mut app = App::builtin(RgbaImage::new(4, 4), None);
    app.show_modal(Modal::templates());
    let revision = app.document.revision();
    for code in ['n', 'u', 'U', 'v', 'x', '[', ']'] {
        press(&mut app, KeyCode::Char(code));
    }
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.document.revision(), revision);
    assert!(app.document.layers().is_empty());
}

#[test]
fn layer_click_after_adding_without_redraw_ignores_stale_layout() {
    let mut app = App::builtin(RgbaImage::new(4, 4), None);
    press(&mut app, KeyCode::Char('n'));
    let screen = Rect::new(0, 0, 100, 40);
    let layout = crate::ui::layout(screen, app.document.layers().len());
    let geometry = app.geometry(layout.preview);
    render_layers(&mut app, screen);
    let top = layout.layers.y + 1;
    let mark_x = layout.layers.x + 3;
    press(&mut app, KeyCode::Char('n'));
    let revision = app.document.revision();
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        mark_x,
        top,
        &geometry,
        screen,
    );
    assert_eq!(app.document.revision(), revision);
    assert!(app.document.layers().iter().all(|layer| layer.visible));
    render_layers(&mut app, screen);
    let top = crate::ui::layout(screen, app.document.layers().len())
        .layers
        .y
        + 1;
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        mark_x,
        top,
        &geometry,
        screen,
    );
    assert!(app.document.layers()[0].visible);
    assert!(!app.document.layers()[1].visible);
}

#[test]
fn layer_click_after_reorder_without_redraw_ignores_stale_layout() {
    let mut app = App::builtin(RgbaImage::new(4, 4), None);
    press(&mut app, KeyCode::Char('n'));
    press(&mut app, KeyCode::Char('n'));
    let screen = Rect::new(0, 0, 100, 40);
    let layout = crate::ui::layout(screen, app.document.layers().len());
    let geometry = app.geometry(layout.preview);
    render_layers(&mut app, screen);
    let top = layout.layers.y + 1;
    let mark_x = layout.layers.x + 3;
    app.focus = Focus::Layers;
    press(&mut app, KeyCode::Char('['));
    let revision = app.document.revision();
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        mark_x,
        top,
        &geometry,
        screen,
    );
    assert_eq!(app.document.revision(), revision);
    render_layers(&mut app, screen);
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        mark_x,
        top,
        &geometry,
        screen,
    );
    assert!(!app.document.layers()[1].visible);
    assert!(app.document.layers()[0].visible);
}

#[test]
fn layer_mouse_selects_marks_and_drag_does_not_undo() {
    let mut app = App::builtin(RgbaImage::new(4, 4), None);
    for _ in 0..3 {
        press(&mut app, KeyCode::Char('n'));
    }
    let screen = Rect::new(0, 0, 100, 40);
    let layout = crate::ui::layout(screen, app.document.layers().len());
    let geometry = app.geometry(layout.preview);
    render_layers(&mut app, screen);
    let top = layout.layers.y + 1;
    let x = layout.layers.x + 5;
    let click = MouseEventKind::Down(MouseButton::Left);
    app.mouse_at(click, x, top + 1, &geometry, screen);
    assert_eq!(app.document.selected(), Some(1));
    app.mouse_at(
        MouseEventKind::Up(MouseButton::Left),
        x,
        top + 1,
        &geometry,
        screen,
    );
    app.mouse_at(click, x, top + 1, &geometry, screen);
    assert_eq!(app.document.selected(), Some(1));
    app.mouse_at(
        MouseEventKind::Up(MouseButton::Left),
        x,
        top + 1,
        &geometry,
        screen,
    );
    assert_eq!(app.document.selected(), None);
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 40)).unwrap();
    let mut renderer = crate::ui::Renderer::default();
    app.sync(layout.preview);
    terminal
        .draw(|frame| crate::ui::draw(frame, &app, &layout, &mut renderer))
        .unwrap();
    let mark_x = layout.layers.x + 3;
    assert_eq!(terminal.backend().buffer()[(mark_x, top + 1)].symbol(), "●");
    let revision = app.document.revision();
    app.mouse_at(click, mark_x, top + 1, &geometry, screen);
    assert!(!app.document.layers()[1].visible);
    assert_eq!(app.document.selected(), None);
    assert_ne!(app.document.revision(), revision);
    let toggled = app.document.revision();
    assert!(app.layer_drag.is_none());
    app.mouse_at(
        MouseEventKind::Drag(MouseButton::Left),
        x,
        top + 2,
        &geometry,
        screen,
    );
    assert_eq!(app.document.layers()[1].name, "Layer 2");
    assert_eq!(app.document.revision(), toggled);
    app.mouse_at(click, x, top, &geometry, screen);
    app.mouse_at(
        MouseEventKind::Up(MouseButton::Left),
        x,
        top,
        &geometry,
        screen,
    );
    app.mouse_at(click, x, top, &geometry, screen);
    assert_eq!(app.document.selected(), Some(2));
    let revision = app.document.revision();
    let drag = MouseEventKind::Drag(MouseButton::Left);
    app.mouse_at(drag, x, top + 1, &geometry, screen);
    app.mouse_at(drag, x, top + 2, &geometry, screen);
    // The release after a moved drag redraws so the panel accepts clicks again.
    assert!(app.mouse_at(
        MouseEventKind::Up(MouseButton::Left),
        x,
        top + 2,
        &geometry,
        screen,
    ));
    assert!(app.layer_drag.is_none());
    assert_ne!(app.document.revision(), revision);
    assert_eq!(app.document.layers()[0].name, "Layer 3");
    assert_eq!(app.document.selected(), Some(0));
    assert_eq!(app.document.target(), Some(0));
    assert_eq!(
        app.layers.selected(app.document.layers().len()),
        Some(app.document.layers().len() - 1)
    );
    press(&mut app, KeyCode::Char('u'));
    assert_eq!(
        app.document
            .layers()
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>(),
        ["Layer 3", "Layer 1", "Layer 2"]
    );
    press(&mut app, KeyCode::Char('u'));
    assert!(!app.document.layers()[2].visible);
}

#[test]
fn layer_drag_back_to_start_keeps_visibility() {
    let mut app = App::builtin(RgbaImage::new(4, 4), None);
    for _ in 0..2 {
        press(&mut app, KeyCode::Char('n'));
    }
    app.focus = Focus::Layers;
    press(&mut app, KeyCode::Char('v'));
    press(&mut app, KeyCode::Char('u'));
    let before = app.document.clone();
    let screen = Rect::new(0, 0, 100, 40);
    let layout = crate::ui::layout(screen, app.document.layers().len());
    let geometry = app.geometry(layout.preview);
    render_layers(&mut app, screen);
    let top = layout.layers.y + 1;
    let x = layout.layers.x + 5;
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        x,
        top,
        &geometry,
        screen,
    );
    app.mouse_at(
        MouseEventKind::Drag(MouseButton::Left),
        x,
        top + 1,
        &geometry,
        screen,
    );
    app.mouse_at(
        MouseEventKind::Drag(MouseButton::Left),
        x,
        top,
        &geometry,
        screen,
    );
    app.mouse_at(
        MouseEventKind::Up(MouseButton::Left),
        x,
        top,
        &geometry,
        screen,
    );
    crate::document::assert_same_content(&app.document, &before);
    press(&mut app, KeyCode::Char('U'));
    assert!(!app.document.layers()[1].visible);
    press(&mut app, KeyCode::Char('u'));
    assert!(!app.document.layers()[1].visible);
}

#[test]
fn event_ending_a_moved_layer_drag_is_still_handled() {
    let mut app = App::builtin(RgbaImage::new(120, 120), None);
    app.settings = Settings::for_pixels(120, 120);
    app.refresh(false);
    let area = Rect::new(2, 3, 48, 18);
    app.viewport.zoom = Zoom::In(1);
    app.layer_drag = Some(LayerDrag {
        index: 0,
        moved: true,
        toggle: false,
    });
    let y = app.viewport.y;
    let layout = test_layout();
    assert!(app.handle_mouse(
        mouse_event(MouseEventKind::ScrollDown, 13, 12),
        &app.geometry(area),
        &layout,
    ));
    assert!(app.layer_drag.is_none());
    assert_ne!(app.viewport.y, y);
}
