//! Terminal interaction and preview rendering scenarios.
use crate::test_support::TestApp as App;
use crate::test_support::test_layout as standard_layout;
use crate::{
    app::Focus,
    cells,
    input::{KeyCode, PointerButton, PointerKind},
    modal::{Modal, PATH_MAX_CHARS},
    selection::Row,
    settings::{Dither, GROUP_LENS, Rotation, Setting, Settings},
    test_support::*,
    ui::Renderer,
    view::{Pixels, View},
    viewport::Zoom,
};
use image::RgbaImage;
use ratatui::buffer::Buffer;
use ratatui::layout::{Rect, Size};
use rthid_dither::mass;
use rthid_io::io::Job;
use std::path::PathBuf;
use std::sync::Arc;

#[test]
fn layer_click_after_document_change_without_redraw_ignores_stale_layout() {
    for case in ["add", "reorder"] {
        let mut app = App::builtin(RgbaImage::new(4, 4), None);
        press(&mut app, KeyCode::Char('n'));
        if case == "reorder" {
            press(&mut app, KeyCode::Char('n'));
        }
        let layout = standard_layout(100, 40, app.document.layers().len());
        let screen = layout.screen;
        let geometry = app.geometry(layout.preview);
        render_panels(&mut app, screen);
        let mut top = layout.layers.y + 1;
        let mark_x = layout.layers.x + 3;
        if case == "add" {
            press(&mut app, KeyCode::Char('n'));
        } else {
            app.focus = Focus::Layers;
            press(&mut app, KeyCode::Char('['));
        }
        let revision = app.document.revision();
        click(&mut app, mark_x, top, &geometry, screen);
        assert_eq!(app.document.revision(), revision, "{case}");
        if case == "add" {
            assert!(app.document.layers().iter().all(|layer| layer.visible));
        }
        render_panels(&mut app, screen);
        if case == "add" {
            top = crate::ui::layout(screen, app.document.layers().len())
                .layers
                .y
                + 1;
        }
        click(&mut app, mark_x, top, &geometry, screen);
        assert!(app.document.layers()[0].visible);
        assert!(!app.document.layers()[1].visible);
    }
}

#[test]
fn layer_mouse_selects_marks_and_drag_does_not_undo() {
    let mut app = App::builtin(RgbaImage::new(4, 4), None);
    for _ in 0..3 {
        press(&mut app, KeyCode::Char('n'));
    }
    let layout = standard_layout(100, 40, app.document.layers().len());
    let screen = layout.screen;
    let geometry = app.geometry(layout.preview);
    render_panels(&mut app, screen);
    let top = layout.layers.y + 1;
    let x = layout.layers.x + 5;
    let click = PointerKind::Down(PointerButton::Left);
    app.mouse_at(click, x, top + 1, &geometry, screen);
    assert_eq!(app.document.selected(), Some(1));
    release(&mut app, x, top + 1, &geometry, screen);
    app.mouse_at(click, x, top + 1, &geometry, screen);
    assert_eq!(app.document.selected(), Some(1));
    release(&mut app, x, top + 1, &geometry, screen);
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
    assert!(!app.has_layer_drag());
    drag(&mut app, x, top + 2, &geometry, screen);
    assert_eq!(app.document.layers()[1].name, "Layer 2");
    assert_eq!(app.document.revision(), toggled);
    app.mouse_at(click, x, top, &geometry, screen);
    release(&mut app, x, top, &geometry, screen);
    app.mouse_at(click, x, top, &geometry, screen);
    assert_eq!(app.document.selected(), Some(2));
    let revision = app.document.revision();
    let drag = PointerKind::Drag(PointerButton::Left);
    app.mouse_at(drag, x, top + 1, &geometry, screen);
    app.mouse_at(drag, x, top + 2, &geometry, screen);
    // The release after a moved drag redraws so the panel accepts clicks again.
    assert!(release(&mut app, x, top + 2, &geometry, screen));
    assert!(!app.has_layer_drag());
    assert_ne!(app.document.revision(), revision);
    assert_eq!(
        app.document
            .layers()
            .iter()
            .map(|layer| layer.name.as_str())
            .collect::<Vec<_>>(),
        ["Layer 3", "Layer 1", "Layer 2"]
    );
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
    let layout = standard_layout(100, 40, app.document.layers().len());
    let screen = layout.screen;
    let geometry = app.geometry(layout.preview);
    render_panels(&mut app, screen);
    let top = layout.layers.y + 1;
    let x = layout.layers.x + 5;
    click(&mut app, x, top, &geometry, screen);
    drag(&mut app, x, top + 1, &geometry, screen);
    drag(&mut app, x, top, &geometry, screen);
    release(&mut app, x, top, &geometry, screen);
    rthid_app::document::assert_same_content(&app.document, &before);
    press(&mut app, KeyCode::Char('U'));
    assert!(!app.document.layers()[1].visible);
    press(&mut app, KeyCode::Char('u'));
    assert!(!app.document.layers()[1].visible);
}

#[test]
fn mass_minimap_builds_at_fit_in_glyph_mode() {
    let mut app = App::builtin(RgbaImage::new(400, 400), None);
    let area = Rect::new(0, 0, 69, 36);
    assert!(app.view.mass_minimap);
    let [graphics, ..] = rthid_graphics::Graphics::fakes();
    let image = Renderer::new(Some(graphics)).preview_surface(&app, area);
    assert!(!app.core.sync(image));
    assert_eq!(app.grid_cache.mass_version(), 0);
    assert!(app.core.geometry(image).minimap.is_none());
    let renderer = Renderer {
        minimap_inner: Some(Size::new(24, 12)),
        ..Renderer::default()
    };
    let surface = renderer.preview_surface(&app, area);
    assert!(app.core.sync(surface));
    let inset = app.core.geometry(surface).minimap.unwrap();
    assert_eq!(inset.viewport, inset.map);
    assert_eq!(inset.map.width, 24);
    assert!(matches!(
        app.inset(),
        Some(Pixels::Rgb {
            view: View::Mass,
            ..
        })
    ));
}

#[test]
#[ignore = "release timing benchmark"]
fn bench_rgb_blur_preview() {
    use ratatui::buffer::Buffer;
    use std::{hint::black_box, time::Instant};

    for (w, h) in [(250, 450), (1024, 1024), (2000, 2000)] {
        eprintln!("{w}x{h} preview");
        let source = RgbaImage::from_fn(w, h, |x, y| {
            let v = (x ^ y) as u8;
            image::Rgba([v, v, v, 255])
        });
        let mut app = App::builtin(source, None);
        app.view.mode = View::Dithered;
        let area = Rect::new(0, 0, 80, 24);
        app.sync(area); // Dithering is independent of the blur offset.
        assert_eq!(app.grid_size(), (w, h));
        let mut buffer = Buffer::empty(area);
        let mut caches = crate::cells::OverviewCaches::default();
        for zoom in [Zoom::Fit, Zoom::In(1), Zoom::In(4)] {
            app.view.viewport.zoom = zoom;
            let mut times = Vec::new();
            for i in 0..32 {
                app.settings.rgb_blur = 1 + i % 2;
                let start = Instant::now();
                app.sync(area);
                crate::cells::render(
                    app.displayed().unwrap(),
                    app.inset().unwrap(),
                    crate::cells::Glyphs::default(),
                    &app.geometry(area),
                    &mut buffer,
                    &mut caches,
                );
                black_box(&buffer);
                let elapsed = start.elapsed();
                if i == 0 {
                    eprintln!("{zoom:?} first frame {elapsed:?}");
                } else {
                    times.push(elapsed);
                }
            }
            times.sort_unstable();
            eprintln!("{zoom:?} {:?}", times[15]);
        }
    }
}

#[test]
fn paste_edits_active_fields_or_requests_an_image() {
    let mut app = App::empty();
    for code in [KeyCode::Char('P'), KeyCode::Char('n'), KeyCode::Enter] {
        press(&mut app, code);
    }
    app.handle_paste("My\n Pa\tlette猫\u{1b}");
    assert_eq!(
        app.modal
            .as_mut()
            .unwrap()
            .text_input_mut()
            .unwrap()
            .as_str(),
        "My Palette猫"
    );
    assert!(jobs(&mut app).is_empty());
    press(&mut app, KeyCode::Esc);
    app.handle_paste("'/tmp/ignored.jpg'");
    assert!(jobs(&mut app).is_empty());

    app.modal = Some(Modal::templates());
    press(&mut app, KeyCode::Char('n'));
    app.handle_paste("Template");
    assert_eq!(
        app.modal
            .as_mut()
            .unwrap()
            .text_input_mut()
            .unwrap()
            .as_str(),
        "Template"
    );
    app.modal = None;
    app.handle_paste("ordinary text");
    app.handle_paste("notes.txt");
    assert!(jobs(&mut app).is_empty());
    app.handle_paste("'/tmp/My Photo.jpg'");
    assert_eq!(app.notice(), Some("Loading My Photo.jpg"));
    press(&mut app, KeyCode::Char('o'));
    app.set_listing(
        "/".into(),
        vec![rthid_io::dir::Entry {
            file_name: "other".into(),
            name: "other".into(),
            dir: true,
        }],
    );
    press(&mut app, KeyCode::Enter);

    assert!(matches!(jobs(&mut app).as_slice(), [
            Job::Open { path, dir: None, protect }, Job::List(_), Job::List(listed)
        ] if protect.is_empty() && path == &PathBuf::from("/tmp/My Photo.jpg") && listed == &PathBuf::from("/other")));
    assert!(jobs(&mut app).is_empty());

    let mut app = App::empty();
    app.modal = Some(Modal::open_file("/images".into(), 1));
    app.handle_paste("'file:///tmp/My%20Photo.png'");
    app.handle_paste(" suffix");
    assert_eq!(
        app.modal.as_mut().unwrap().text_input_mut().unwrap(),
        "/tmp/My Photo.png suffix"
    );
    app.handle_paste(&"猫\n".repeat(100_000));
    let Some(Modal::OpenFile(picker)) = &app.modal else {
        panic!("open dialog expected")
    };
    assert!(picker.typed);
    assert_eq!(picker.input.as_str().chars().count(), PATH_MAX_CHARS);
    app.handle_paste(&format!("/{}.png", "a".repeat(5000)));
    let Some(Modal::OpenFile(picker)) = &app.modal else {
        panic!("open dialog expected")
    };
    assert_eq!(picker.input.as_str().chars().count(), PATH_MAX_CHARS);
}

#[test]
fn mass_raster_and_svg_contours_are_built_by_their_consumers() {
    use crate::ui;
    use ratatui::{Terminal, backend::TestBackend, layout::Rect};
    use rthid_io::io::Job;

    let mut app = App::new(
        Some(("source.png".into(), RgbaImage::new(16, 12))),
        None,
        Some("mass.svg".into()),
        None,
        Default::default(),
    );
    app.view.mass_minimap = false;
    let layout = ui::layout(Rect::new(0, 0, 80, 24), 0);
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let mut renderer = ui::Renderer::default();
    app.sync(layout.preview);
    let frame = terminal
        .draw(|f| ui::draw(f, &app, &layout, &mut renderer))
        .unwrap();
    ui::log_minimap(
        renderer.glyphs,
        &app,
        &mut std::io::sink(),
        &frame,
        &app.geometry(layout.preview),
    )
    .unwrap();
    let geometry = Arc::clone(app.grid_cache.mass_geometry().unwrap());
    assert!(geometry.cached_rings().is_none());
    assert!(app.grid_cache.cached_mass().is_none());

    let (Job::Export { write, .. }, _) = app.take_jobs().pop().unwrap() else {
        panic!("missing SVG")
    };
    write(&mut tempfile::tempfile().unwrap()).unwrap();
    assert!(geometry.cached_rings().is_some());
    assert!(app.grid_cache.cached_mass().is_none());

    app.view.mode = View::Mass;
    app.view.mass_tones = Some(mass::WARM);
    app.sync(layout.preview);
    assert!(Arc::ptr_eq(
        &geometry,
        app.grid_cache.mass_geometry().unwrap()
    ));
    assert!(app.grid_cache.cached_mass().is_none());
    terminal
        .draw(|f| ui::draw(f, &app, &layout, &mut renderer))
        .unwrap();
    assert!(app.grid_cache.cached_mass().is_some());
}

#[test]
fn previews_only_allocate_the_representation_they_consume() {
    let mut app = App::builtin(RgbaImage::new(128, 96), None);
    app.view.mode = View::Dithered;
    app.view.viewport.hide_minimap = true;
    app.settings.rgb_blur = 1;
    let area = Rect::new(0, 0, 24, 12);
    let mut caches = cells::OverviewCaches::default();
    for zoom in [Zoom::In(2), Zoom::Fit] {
        app.view.viewport.zoom = zoom;
        app.sync(area);
        cells::render(
            app.displayed().unwrap(),
            app.inset().unwrap(),
            crate::cells::Glyphs::default(),
            &app.geometry(area),
            &mut Buffer::empty(area),
            &mut caches,
        );
        let preview = app.grid_cache.blurred().unwrap();
        assert_eq!(preview.cached_sums().is_some(), zoom == Zoom::Fit);
        assert!(!preview.has_cached_image());
    }
    let sums = app
        .grid_cache
        .blurred()
        .unwrap()
        .cached_sums()
        .unwrap()
        .as_ptr();
    app.settings.rgb_blur = 16;
    app.sync(area);
    assert_eq!(
        app.grid_cache
            .blurred()
            .unwrap()
            .cached_sums()
            .unwrap()
            .as_ptr(),
        sums
    );
    let png = app.grid_cache.blurred_png().unwrap();
    assert!(Arc::ptr_eq(&png, &app.grid_cache.blurred_png().unwrap()));
    app.settings.palette = crate::settings::Palette::custom(&["#030", "#f48", "#fed"]);
    app.sync(area);
    let preview = app.grid_cache.blurred().unwrap();
    assert!(preview.cached_sums().is_none() && !preview.has_cached_image());
}

#[test]
fn focus_click_does_not_submit_selected_dither_or_toggle_selected_layer() {
    let mut app = app_at(Setting::Dither);
    let layout = standard_layout(100, 40, 0);
    let screen = layout.screen;
    let geometry = app.geometry(layout.preview);
    render_panels(&mut app, screen);
    let row = app
        .test_terminal
        .panel_anchor(&app, layout.parameters)
        .unwrap();
    app.focus = Focus::Brush;
    for kind in [
        PointerKind::Down(PointerButton::Left),
        PointerKind::Up(PointerButton::Left),
    ] {
        app.mouse_at(kind, row.x + 5, row.y, &geometry, screen);
    }
    assert_eq!(app.focus, Focus::Parameters);
    assert_eq!(app.selected_setting(), Some(Setting::Dither));
    assert!(app.modal.is_none());
    click(&mut app, row.x + 5, row.y, &geometry, screen);
    assert!(matches!(app.modal, Some(Modal::Dropdown(_))));
    app.modal = None;

    press(&mut app, KeyCode::Char('n'));
    render_panels(&mut app, screen);
    let layout = crate::ui::layout(screen, app.document.layers().len());
    let target = app.document.selected();
    assert!(target.is_some());
    app.focus = Focus::Parameters;
    for kind in [
        PointerKind::Down(PointerButton::Left),
        PointerKind::Up(PointerButton::Left),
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
        PointerKind::Down(PointerButton::Left),
        PointerKind::Up(PointerButton::Left),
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
    let layout = standard_layout(100, 40, 12);
    let screen = layout.screen;
    render_panels(&mut app, screen);
    let geometry = app.geometry(layout.preview);
    for (area, focus) in [
        (layout.parameters, Focus::Parameters),
        (layout.brush, Focus::Brush),
        (layout.layers, Focus::Layers),
    ] {
        let y = area.y + if focus == Focus::Parameters { 2 } else { 1 };
        app.focus = Focus::Preview;
        assert!(click(&mut app, area.x + 5, y, &geometry, screen));
        assert_eq!(app.focus, focus);
        assert!(app.modal.is_none());
        release(&mut app, area.x + 5, y, &geometry, screen);
        app.focus = Focus::Preview;
        assert!(app.mouse_at(PointerKind::ScrollDown, area.x + 5, y, &geometry, screen));
        assert_eq!(app.focus, focus);
    }
    assert_eq!(app.panel.selected(&GROUP_LENS), Some(Row::Item(1)));
    assert_eq!(app.brush.picker.selected(3), Some(1));
    app.focus = Focus::Layers;
    for _ in 0..11 {
        press(&mut app, KeyCode::Down);
    }
    render_panels(&mut app, screen);
    assert!(app.test_terminal.layer_offset() > 0);
    let visible = app.test_terminal.layer_offset();
    click(
        &mut app,
        layout.layers.x + 3,
        layout.layers.y + 1,
        &geometry,
        screen,
    );
    assert!(!app.document.layers()[11 - visible].visible);
    assert_eq!(app.brush.picker.selected(3), Some(1));
}

#[test]
fn second_click_opens_each_parameter_list() {
    for setting in [Setting::Dither, Setting::Card, Setting::Mode] {
        let mut app = app_at(setting);
        select(&mut app, Setting::Brightness);
        let screen = Rect::new(0, 0, 100, 60);
        let layout = crate::ui::layout(screen, 0);
        render_panels(&mut app, screen);
        let index = Setting::ALL
            .iter()
            .position(|item| *item == setting)
            .unwrap();
        let group = if index < GROUP_LENS[0] { 1 } else { 2 };
        let row = layout.parameters.y + 1 + index as u16 + group;
        let geometry = app.geometry(layout.preview);
        click(&mut app, layout.parameters.x + 3, row, &geometry, screen);
        assert!(app.modal.is_none());
        assert_eq!(app.selected_setting(), Some(setting));
        click(&mut app, layout.parameters.x + 3, row, &geometry, screen);
        assert!(matches!(app.modal, Some(Modal::Dropdown(_))));
    }
}

#[test]
fn panel_mouse_toggles_headers_and_leaves_seed_and_numeric_rows_unchanged() {
    let mut app = App::empty();
    let screen = Rect::new(0, 0, 80, 40);
    let layout = crate::ui::layout(screen, 0);
    render_panels(&mut app, screen);
    let geometry = app.geometry(layout.preview);
    assert!(click(
        &mut app,
        layout.parameters.x + 1,
        layout.parameters.y + 1,
        &geometry,
        screen
    ));
    assert!(app.panel.is_collapsed(0));

    let mut app = App::empty();
    app.settings.dither = Dither::Noise;
    app.settings.seed = 7;
    render_panels(&mut app, screen);
    let geometry = app.geometry(layout.preview);
    let seed_row = layout.parameters.y + 15;
    for _ in 0..2 {
        click(
            &mut app,
            layout.parameters.x + 2,
            seed_row,
            &geometry,
            screen,
        );
    }
    assert_eq!(app.selected_setting(), Some(Setting::Seed));
    assert_eq!(app.settings.seed, 7);

    let mut app = App::drag_fixture();
    app.focus = Focus::Preview;
    render_panels(&mut app, screen);
    let geometry = app.geometry(layout.preview);
    let viewport = (app.view.viewport.x, app.view.viewport.y);
    click(
        &mut app,
        layout.parameters.x + 2,
        layout.parameters.y + 18,
        &geometry,
        screen,
    );
    assert_eq!(app.selected_setting(), Some(Setting::Brightness));
    assert!(app.focus != Focus::Preview);
    app.focus = Focus::Preview;
    assert!(click(
        &mut app,
        layout.parameters.x + 2,
        layout.parameters.y + 18,
        &geometry,
        screen
    ));
    assert!(app.focus != Focus::Preview);
    assert!(press(&mut app, KeyCode::Right));
    assert_eq!((app.view.viewport.x, app.view.viewport.y), viewport);
    assert_eq!(app.settings.tone.brightness, 0.05);
}
fn render_panels(app: &mut App, screen: Rect) {
    let layout = crate::ui::layout(screen, app.document.layers().len());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(
        screen.width,
        screen.height,
    ))
    .unwrap();
    let mut renderer = std::mem::take(&mut app.test_terminal);
    app.sync(layout.preview);
    terminal
        .draw(|frame| crate::ui::draw(frame, app, &layout, &mut renderer))
        .unwrap();
    app.test_terminal = renderer;
}

fn jobs(app: &mut App) -> Vec<Job> {
    app.take_jobs().into_iter().map(|(job, _)| job).collect()
}
fn press(app: &mut App, code: KeyCode) -> bool {
    let area = test_layout(41, 9, 0).preview;
    app.handle_key(key(code), &app.geometry(area));
    app.sync(area)
}
fn select(app: &mut App, setting: Setting) {
    app.panel.select(
        Row::Item(Setting::ALL.iter().position(|&s| s == setting).unwrap()),
        &GROUP_LENS,
    );
}
fn app_at(setting: Setting) -> App {
    let mut app = App::builtin(RgbaImage::new(4, 4), None);
    select(&mut app, setting);
    app
}

#[test]
fn sync_clamps_after_layout_and_grid_changes() {
    let mut app = App::builtin(RgbaImage::new(120, 80), None);
    app.view.viewport.zoom = Zoom::In(1);
    for (screen, dot, rotation, expected) in [
        (Rect::new(0, 0, 41, 9), 100, Rotation::R0, (110, 70)),
        (Rect::new(0, 0, 100, 40), 100, Rotation::R0, (51, 8)),
        (Rect::new(0, 0, 100, 40), 200, Rotation::R0, (0, 0)),
        (Rect::new(0, 0, 100, 40), 100, Rotation::R90, (0, 8)),
    ] {
        app.settings.card = Settings::for_pixels(120, 80).card;
        app.settings.dot = dot;
        app.settings.rotation = rotation;
        app.view.viewport.x = 999;
        app.view.viewport.y = 999;
        app.sync(crate::ui::layout(screen, 0).preview);
        assert_eq!(
            (app.view.viewport.x, app.view.viewport.y),
            expected,
            "screen={screen:?}, dot={dot}, rotation={rotation:?}"
        );
        assert_eq!(app.grid_cache.grid().unwrap().dimensions(), app.grid_size());
    }
}

#[test]
fn minimap_drag_pauses_over_panel_and_resumes_outside_the_map() {
    let mut app = App::drag_fixture();
    app.view.viewport.hide_minimap = false;
    let screen = Rect::new(0, 0, 80, 24);
    let layout = crate::ui::layout(screen, 0);
    let geometry = app.geometry(layout.preview);
    let minimap = geometry.minimap.unwrap();
    let map = minimap.map;
    click(&mut app, map.x + 2, map.y + 1, &geometry, screen);
    let centered = (app.view.viewport.x, app.view.viewport.y);
    let geometry = app.geometry(layout.preview);
    drag(
        &mut app,
        layout.parameters.x + 2,
        layout.parameters.y + 2,
        &geometry,
        screen,
    );

    let back = (minimap.frame.x, minimap.frame.bottom());
    assert!(layout.preview.contains(back.into()));
    assert!(!minimap.frame.contains(back));
    let geometry = app.geometry(layout.preview);
    drag(&mut app, back.0, back.1, &geometry, screen);
    assert_eq!((app.view.viewport.x, app.view.viewport.y), centered);
    drag(
        &mut app,
        map.right() - 1,
        map.bottom() - 1,
        &geometry,
        screen,
    );
    assert_ne!((app.view.viewport.x, app.view.viewport.y), centered);
}
