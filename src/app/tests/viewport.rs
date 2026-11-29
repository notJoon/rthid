use super::*;

#[test]
fn pan_keys_use_pixels_and_visible_pages() {
    for (codes, expected) in [
        ([KeyCode::Left, KeyCode::Char('h')], (-1, 0)),
        ([KeyCode::Right, KeyCode::Char('l')], (1, 0)),
        ([KeyCode::Up, KeyCode::Char('k')], (0, -1)),
        ([KeyCode::Down, KeyCode::Char('j')], (0, 1)),
    ] {
        for code in codes {
            assert_eq!(pan_delta(code, (20, 12), (1, 1)), Some(expected));
        }
    }
    for (code, expected) in [
        ('H', (-18, 0)),
        ('L', (18, 0)),
        ('K', (0, -10)),
        ('J', (0, 10)),
    ] {
        assert_eq!(
            pan_delta(KeyCode::Char(code), (20, 12), (1, 1)),
            Some(expected)
        );
    }
    for visible in [(0, 0), (1, 1), (2, 2)] {
        assert_eq!(
            pan_delta(KeyCode::Char('H'), visible, (1, 1)),
            Some((-1, 0))
        );
        assert_eq!(pan_delta(KeyCode::Char('J'), visible, (1, 1)), Some((0, 1)));
    }
    for code in ['m', 'z', 'q'] {
        assert_eq!(pan_delta(KeyCode::Char(code), (20, 12), (1, 1)), None);
    }
    for (code, expected) in [('h', (-2, 0)), ('j', (0, 5)), ('L', (16, 0)), ('J', (0, 5))] {
        assert_eq!(
            pan_delta(KeyCode::Char(code), (20, 12), (2, 5)),
            Some(expected),
            "{code}"
        );
    }

    let mut app = App::builtin(RgbaImage::new(4, 4), None);
    app.focus = Focus::Preview;
    for zoom in [Zoom::Fit, Zoom::Out(2), Zoom::In(4)] {
        app.viewport.zoom = zoom;
        for code in [
            KeyCode::Left,
            KeyCode::Char('J'),
            KeyCode::Char('+'),
            KeyCode::Char('-'),
        ] {
            app.handle_key(
                KeyEvent::new(code, KeyModifiers::NONE),
                &app.geometry(Rect::default()),
            );
        }
    }
}

#[test]
fn sync_clamps_after_layout_and_grid_changes() {
    let mut app = App::builtin(RgbaImage::new(120, 80), None);
    app.viewport.zoom = Zoom::In(1);
    for (screen, dot, rotation, expected) in [
        (Rect::new(0, 0, 41, 9), 100, Rotation::R0, (110, 70)),
        (Rect::new(0, 0, 100, 40), 100, Rotation::R0, (51, 8)),
        (Rect::new(0, 0, 100, 40), 200, Rotation::R0, (0, 0)),
        (Rect::new(0, 0, 100, 40), 100, Rotation::R90, (0, 8)),
    ] {
        app.settings.card = Settings::for_pixels(120, 80).card;
        app.settings.dot = dot;
        app.settings.rotation = rotation;
        app.viewport.x = 999;
        app.viewport.y = 999;
        app.sync(crate::ui::layout(screen, 0).preview);
        assert_eq!(
            (app.viewport.x, app.viewport.y),
            expected,
            "screen={screen:?}, dot={dot}, rotation={rotation:?}"
        );
        assert_eq!(
            app.grid_cache.grid.get().unwrap().dimensions(),
            app.grid_size()
        );
    }
}

#[test]
fn grid_resize_preserves_the_relative_view_center() {
    let area = Rect::new(0, 0, 20, 10);
    let mut app = App::builtin(RgbaImage::new(240, 240), None);
    app.settings = Settings::for_pixels(240, 240);
    app.viewport = Viewport {
        zoom: Zoom::In(1),
        x: 180,
        y: 180,
        ..Viewport::default()
    };
    app.sync(area);

    app.settings = Settings::for_pixels(120, 120);
    app.sync(area);
    assert_eq!((app.viewport.x, app.viewport.y), (85, 85));

    app.settings = Settings::for_pixels(240, 240);
    app.sync(area);
    assert_eq!((app.viewport.x, app.viewport.y), (180, 180));
}

#[test]
fn grid_resize_then_pan_before_sync_uses_the_resized_viewport() {
    let area = Rect::new(0, 0, 20, 10);
    let mut app = App::builtin(RgbaImage::new(240, 240), None);
    app.settings = Settings::for_pixels(240, 240);
    app.sync(area);
    app.viewport = Viewport {
        zoom: Zoom::In(1),
        x: 180,
        y: 180,
        ..Viewport::default()
    };

    app.set_settings(Settings::for_pixels(120, 120), app.view)
        .unwrap();
    app.focus = Focus::Preview;
    app.handle_key(
        KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
        &app.geometry(area),
    );

    assert_eq!((app.viewport.x, app.viewport.y), (86, 85));
}

#[test]
fn rotation_and_flip_keep_the_same_image_point_centered() {
    let area = Rect::new(0, 0, 20, 10);
    let mut app = App::builtin(RgbaImage::new(240, 120), None);
    app.viewport = Viewport {
        zoom: Zoom::In(1),
        x: 181,
        y: 13,
        ..Viewport::default()
    };
    app.sync(area);
    // Source pixel under the preview center, mapped by the placement inverse.
    let image_center = |app: &App| {
        let geometry = app.geometry(area);
        let dot = (
            f64::from(geometry.origin.0) + f64::from(geometry.visible.0) / 2.0,
            f64::from(geometry.origin.1) + f64::from(geometry.visible.1) / 2.0,
        );
        app.grid_cache
            .placement(&app.settings)
            .unwrap()
            .source_point(dot, app.source_size())
            .unwrap()
    };
    let press_at = |app: &mut App, code| {
        app.handle_key(KeyEvent::new(code, KeyModifiers::NONE), &app.geometry(area));
        app.sync(area);
    };
    let start = (app.viewport.x, app.viewport.y);
    let point = image_center(&app);

    press_at(&mut app, KeyCode::Char('r'));
    let rotated = image_center(&app);
    assert!(
        (rotated.0 - point.0).abs() < 2.0,
        "{rotated:?} vs {point:?}"
    );
    assert!(
        (rotated.1 - point.1).abs() < 2.0,
        "{rotated:?} vs {point:?}"
    );
    press_at(&mut app, KeyCode::Char('R'));
    assert_eq!((app.viewport.x, app.viewport.y), start);

    press_at(&mut app, KeyCode::Char('f'));
    let flipped = image_center(&app);
    assert!(
        (flipped.0 - point.0).abs() < 2.0,
        "{flipped:?} vs {point:?}"
    );
    assert!(
        (flipped.1 - point.1).abs() < 2.0,
        "{flipped:?} vs {point:?}"
    );
    press_at(&mut app, KeyCode::Char('f'));
    assert_eq!((app.viewport.x, app.viewport.y), start);
}

#[test]
fn grid_resize_does_not_drift_or_forget_a_fitted_center() {
    let area = Rect::new(0, 0, 20, 10);
    let mut app = App::builtin(RgbaImage::new(240, 240), None);
    app.settings = Settings::for_pixels(240, 240);
    app.viewport = Viewport {
        zoom: Zoom::In(1),
        x: 181,
        y: 181,
        ..Viewport::default()
    };
    app.sync(area);
    let original = app.settings.clone();

    app.settings = Settings::for_pixels(120, 120);
    app.sync(area);
    app.settings = original.clone();
    app.sync(area);
    assert_eq!((app.viewport.x, app.viewport.y), (181, 181));

    app.settings = Settings::for_pixels(8, 8);
    app.sync(area);
    assert_eq!((app.viewport.x, app.viewport.y), (0, 0));
    app.settings = original;
    app.sync(area);
    assert_eq!((app.viewport.x, app.viewport.y), (181, 181));
}

#[test]
fn global_zoom_and_preview_pans_skip_redithering() {
    let mut app = App::builtin(RgbaImage::new(400, 400), None);
    app.settings = Settings::for_pixels(400, 400);
    app.refresh(false);
    for focus in [false, true] {
        app.focus = if focus {
            Focus::Preview
        } else {
            Focus::Parameters
        };
        assert!(!press(&mut app, KeyCode::Char('0')));
        assert_eq!(app.viewport.zoom, Zoom::Fit);
        assert!(!press(&mut app, KeyCode::Char('+')));
        assert_eq!(app.viewport.zoom, Zoom::Out(4));
        assert!(!press(&mut app, KeyCode::Char('=')));
        assert_eq!(app.viewport.zoom, Zoom::Out(3));
        assert!(!press(&mut app, KeyCode::Char('-')));
        assert_eq!(app.viewport.zoom, Zoom::Out(4));
        assert!(!press(&mut app, KeyCode::Char('m')));
    }
    app.viewport.zoom = Zoom::Out(2);
    app.viewport.x = 0;
    app.viewport.y = 0;
    assert!(!press(&mut app, KeyCode::Right));
    assert_eq!(app.viewport.x, 2);
    assert!(!press(&mut app, KeyCode::Char('L')));
    assert_eq!(app.viewport.x, 18);
    assert!(!press(&mut app, KeyCode::Down));
    assert_eq!(app.viewport.y, 5);
    for _ in 0..100 {
        press(&mut app, KeyCode::Char('J'));
    }
    assert_eq!(app.viewport.y, 378);
    press(&mut app, KeyCode::Char('0'));
    press(&mut app, KeyCode::Right);
    assert_eq!(app.viewport.x, 0);
    assert_eq!(app.viewport.zoom, Zoom::Fit);
    press(&mut app, KeyCode::Char('z'));
    assert_eq!(app.viewport.zoom, Zoom::Fit);
    press(&mut app, KeyCode::Tab);
    assert!(press(&mut app, KeyCode::Right));
    assert_eq!(app.settings.card, BUSINESS_CARD);
}

#[test]
fn mouse_centers_pans_and_scrolls_without_focus_or_redithering() {
    let mut app = App::builtin(RgbaImage::new(120, 120), None);
    app.settings = Settings::for_pixels(120, 120);
    app.refresh(false);
    let area = Rect::new(2, 3, 48, 18);
    app.viewport.zoom = Zoom::In(1);
    let map = app.geometry(area).minimap.unwrap().map;
    let layout = test_layout();
    let mouse = |app: &mut App, kind, column, row| {
        let version = versions(app);
        app.handle_mouse(mouse_event(kind, column, row), &app.geometry(area), &layout);
        app.refresh(false);
        assert_eq!(versions(app), version);
        assert!(app.focus != Focus::Preview);
    };
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        map.x + 4,
        map.y + 1,
    );
    assert_eq!((app.viewport.x, app.viewport.y), (36, 27));
    mouse(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        map.right() - 1,
        map.bottom() - 1,
    );
    assert_eq!((app.viewport.x, app.viewport.y), (72, 84));
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), 10, 10);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 10, 10);
    assert!(!app.dragging());
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), 13, 12);
    assert!(app.dragging());
    assert_eq!((app.viewport.x, app.viewport.y), (69, 80));
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), 13, 12);
    assert!(!app.dragging());
    mouse(&mut app, MouseEventKind::ScrollUp, 13, 12);
    assert_eq!(app.viewport.y, 68);
    mouse(&mut app, MouseEventKind::ScrollDown, 13, 12);
    assert_eq!(app.viewport.y, 80);
    mouse(&mut app, MouseEventKind::ScrollLeft, 13, 12);
    assert_eq!(app.viewport.x, 63);
    mouse(&mut app, MouseEventKind::ScrollRight, 13, 12);
    assert_eq!(app.viewport.x, 69);
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Right),
        map.x,
        map.y,
    );
    mouse(&mut app, MouseEventKind::ScrollDown, 0, 0);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), 14, 13);
    assert_eq!((app.viewport.x, app.viewport.y), (69, 80));
    app.viewport.zoom = Zoom::Fit;
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        map.x,
        map.y,
    );
    mouse(&mut app, MouseEventKind::ScrollDown, 13, 12);
    assert_eq!((app.viewport.x, app.viewport.y), (69, 80));
    app.viewport.zoom = Zoom::In(1);
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        map.right() - 1,
        map.bottom() - 1,
    );
    mouse(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        map.x,
        map.y,
    );
    assert_eq!((app.viewport.x, app.viewport.y), (0, 0));
}

#[test]
fn minimap_drag_centers_after_leaving_map() {
    let mut app = App::drag_fixture();
    app.viewport.hide_minimap = false;
    let area = Rect::new(2, 3, 48, 18);
    let minimap = app.geometry(area).minimap.unwrap();
    let map = minimap.map;
    for outside in [
        (minimap.frame.x, map.y + 1),
        (minimap.frame.x - 1, map.y + 1),
        (0, 0),
    ] {
        let geometry = app.geometry(area);
        assert!(app.mouse_at(
            MouseEventKind::Down(MouseButton::Left),
            map.x + 4,
            map.y + 1,
            &geometry,
            test_layout().screen,
        ));
        let centered = (app.viewport.x, app.viewport.y);
        assert!(!app.mouse_at(
            MouseEventKind::Drag(MouseButton::Left),
            outside.0,
            outside.1,
            &app.geometry(area),
            test_layout().screen,
        ));
        assert_eq!((app.viewport.x, app.viewport.y), centered);
        let point = (map.right() - 1, map.bottom() - 1);
        let geometry = app.geometry(area);
        let mut expected = app.viewport;
        expected.center_on_minimap(point, &geometry);
        assert!(app.mouse_at(
            MouseEventKind::Drag(MouseButton::Left),
            point.0,
            point.1,
            &geometry,
            test_layout().screen,
        ));
        assert_eq!((app.viewport.x, app.viewport.y), (expected.x, expected.y));
        assert!(!app.dragging());
        assert!(!app.mouse_at(
            MouseEventKind::Up(MouseButton::Left),
            point.0,
            point.1,
            &app.geometry(area),
            test_layout().screen,
        ));
        assert!(app.last_drag.is_none());
    }
}

#[test]
fn minimap_drag_pauses_over_panel_and_resumes_outside_the_map() {
    let mut app = App::drag_fixture();
    app.viewport.hide_minimap = false;
    let screen = Rect::new(0, 0, 80, 24);
    let layout = crate::ui::layout(screen, 0);
    let geometry = app.geometry(layout.preview);
    let minimap = geometry.minimap.unwrap();
    let map = minimap.map;
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        map.x + 2,
        map.y + 1,
        &geometry,
        screen,
    );
    let centered = (app.viewport.x, app.viewport.y);
    app.mouse_at(
        MouseEventKind::Drag(MouseButton::Left),
        layout.parameters.x + 2,
        layout.parameters.y + 2,
        &app.geometry(layout.preview),
        screen,
    );
    assert!(app.last_drag.is_some_and(|drag| drag.minimap));
    let back = (minimap.frame.x, minimap.frame.bottom());
    assert!(layout.preview.contains(back.into()));
    assert!(!minimap.frame.contains(back.into()));
    app.mouse_at(
        MouseEventKind::Drag(MouseButton::Left),
        back.0,
        back.1,
        &app.geometry(layout.preview),
        screen,
    );
    assert_eq!((app.viewport.x, app.viewport.y), centered);
    assert!(app.last_drag.is_some_and(|drag| drag.minimap));
}

#[test]
fn preview_drag_continues_over_minimap() {
    let mut app = App::drag_fixture();
    app.viewport.hide_minimap = false;
    app.viewport.x = 60;
    app.viewport.y = 60;
    let area = Rect::new(2, 3, 48, 18);
    let geometry = app.geometry(area);
    let map = geometry.minimap.unwrap().map;
    let start = (map.x - 2, map.y + 2);
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        start.0,
        start.1,
        &geometry,
        test_layout().screen,
    );
    for (point, expected) in [
        ((map.x + 2, map.y + 1), (56, 62)),
        ((map.x + 3, map.y + 2), (55, 60)),
    ] {
        assert!(app.mouse_at(
            MouseEventKind::Drag(MouseButton::Left),
            point.0,
            point.1,
            &app.geometry(area),
            test_layout().screen,
        ));
        assert_eq!((app.viewport.x, app.viewport.y), expected);
        let anchor = app.last_drag.as_ref().unwrap();
        assert_eq!(anchor.point, start);
        assert_eq!(anchor.origin, geometry.origin);
        assert!(app.dragging());
    }
}

#[test]
fn minimap_press_updates_viewport_and_replaces_preview_drag() {
    let mut app = App::drag_fixture();
    app.viewport.hide_minimap = false;
    app.viewport.x = 60;
    app.viewport.y = 60;
    let area = Rect::new(2, 3, 48, 18);
    let geometry = app.geometry(area);
    let minimap = geometry.minimap.unwrap();
    let map = minimap.map;
    for (name, point, expected_return, expected_viewport, expected_last_drag) in [
        (
            "border",
            (minimap.frame.x, minimap.frame.y),
            false,
            geometry.origin,
            None,
        ),
        ("map", (map.x + 4, map.y + 1), true, (36, 27), Some(true)),
    ] {
        app.viewport.x = geometry.origin.0;
        app.viewport.y = geometry.origin.1;
        app.mouse_at(
            MouseEventKind::Down(MouseButton::Left),
            map.x - 2,
            map.y + 1,
            &geometry,
            test_layout().screen,
        );
        assert!(app.last_drag.is_some(), "{name}");
        assert_eq!(
            app.mouse_at(
                MouseEventKind::Down(MouseButton::Left),
                point.0,
                point.1,
                &geometry,
                test_layout().screen,
            ),
            expected_return,
            "{name}",
        );
        assert_eq!(
            (app.viewport.x, app.viewport.y),
            expected_viewport,
            "{name}",
        );
        assert_eq!(
            app.last_drag.as_ref().map(|drag| drag.minimap),
            expected_last_drag,
            "{name}",
        );
        assert!(!app.dragging(), "{name}");
    }
}

#[test]
fn minimap_toggle_changes_visibility_without_redithering() {
    let mut app = App::builtin(RgbaImage::new(120, 120), None);
    app.focus = Focus::Preview;
    app.viewport.zoom = Zoom::In(1);
    assert!(press(&mut app, KeyCode::Char(' ')));
    for hidden in [true, false] {
        assert!(!press(&mut app, KeyCode::Char('m')));
        assert_eq!(app.viewport.hide_minimap, hidden);
    }
}

#[test]
fn mouse_drag_and_scroll_follow_zoom_without_focus() {
    let area = Rect::new(0, 0, 48, 18);
    let layout = test_layout();
    for (zoom, dragged, scrolled) in [
        (Zoom::Out(2), (106, 109), (118, 136)),
        (Zoom::In(2), (102, 102), (105, 108)),
        (Zoom::In(4), (101, 101), (103, 104)),
    ] {
        let mut app = App::builtin(RgbaImage::new(1000, 1000), None);
        app.viewport = Viewport {
            zoom,
            x: 100,
            y: 100,
            hide_minimap: true,
            center: None,
        };
        for (kind, column, row) in [
            (MouseEventKind::Down(MouseButton::Left), 10, 10),
            (MouseEventKind::Drag(MouseButton::Left), 9, 9),
            (MouseEventKind::Drag(MouseButton::Left), 7, 8),
        ] {
            app.handle_mouse(mouse_event(kind, column, row), &app.geometry(area), &layout);
        }
        assert_eq!((app.viewport.x, app.viewport.y), dragged, "{zoom:?}");
        for kind in [MouseEventKind::ScrollRight, MouseEventKind::ScrollDown] {
            app.handle_mouse(mouse_event(kind, 7, 8), &app.geometry(area), &layout);
        }
        assert_eq!((app.viewport.x, app.viewport.y), scrolled, "{zoom:?}");
        assert!(app.focus != Focus::Preview);
    }
}
