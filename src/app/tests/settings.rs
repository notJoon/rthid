use super::*;
use crate::{settings::Palettes, ui::Renderer};
use ratatui::layout::Size;

#[test]
fn sync_reports_only_grid_or_dither_rebuilds() {
    let mut app = business_app(RgbaImage::new(4, 2), None);
    let preview = test_layout().preview;
    assert!(!app.sync(preview));
    app.settings.dot = 10;
    assert!(app.sync(preview));
    assert!(!app.sync(preview));
    app.view.mode = View::Dithered;
    assert!(app.sync(preview));
    assert!(!app.sync(preview));
    app.settings.strength = 0.5;
    assert!(app.sync(preview));
    assert!(!app.sync(preview));
    assert!(!App::empty().sync(preview));
}

#[test]
fn template_manager_saves_and_applies_settings() {
    let mut app = app_at(Setting::Strength);
    app.settings.strength = 0.5;
    let saved = app.settings.clone();
    for code in [
        KeyCode::Char('T'),
        KeyCode::Char('n'),
        KeyCode::Char('Z'),
        KeyCode::Enter,
    ] {
        press(&mut app, code);
    }
    assert!(app.modal.is_none() && !take_changes(&mut app).is_empty());
    assert_eq!(
        app.library.templates.get(0),
        Some(&Template::capture("Z".into(), &saved))
    );
    app.settings.strength = 0.9;
    app.settings.flip = true;
    app.settings.rotation = Rotation::R90;
    for code in [KeyCode::Char('T'), KeyCode::Enter] {
        press(&mut app, code);
    }
    assert_eq!(app.settings.strength, 0.5);
    assert!(app.settings.flip);
    assert_eq!(app.settings.rotation, Rotation::R90);
    assert!(
        app.view.mode == View::Dithered && app.modal.is_none() && take_changes(&mut app).is_empty()
    );
}

#[test]
fn preset_editor_saves_and_keeps_failed_save_open() {
    let mut app = app_at(Setting::Palette);
    for code in [KeyCode::Char('P'), KeyCode::Char('n'), KeyCode::Char('s')] {
        press(&mut app, code);
    }
    assert!(app.notice().unwrap().contains("must not be empty"));
    assert!(app.modal.is_some() && take_changes(&mut app).is_empty());
    press(&mut app, KeyCode::Down);
    app.handle_key(
        Key::new(KeyCode::Char('x'), Modifiers::CONTROL),
        &app.geometry(test_layout().preview),
    );
    assert!(
        matches!(&app.modal, Some(Modal::Editor(editor)) if editor.draft.colors == app.settings.palette.hex() && editor.rows.selected(editor.draft.colors.len() + 2) == Some(1) && editor.input.is_none())
    );
    press(&mut app, KeyCode::Up);
    for code in [
        KeyCode::Enter,
        KeyCode::Char('Z'),
        KeyCode::Enter,
        KeyCode::Char('s'),
    ] {
        press(&mut app, code);
    }
    assert_eq!(app.settings.palette.name(), "Z");
    assert!(app.library.palettes.find("Z").is_some());
    assert!(
        app.modal.is_none()
            && !take_changes(&mut app).is_empty()
            && app.view.mode == View::Dithered
    );
}

#[test]
fn dropdowns_start_current_cancel_and_match_arrow_changes() {
    for setting in [Setting::Dither, Setting::Card, Setting::Mode] {
        let mut app = app_at(setting);
        press(&mut app, KeyCode::Right);
        app.view.mode = View::Original;
        let before = app.settings.clone();
        let version = versions(&app);
        press(&mut app, KeyCode::Enter);
        let Some(Modal::Dropdown(dropdown)) = &app.modal else {
            panic!("dropdown expected")
        };
        assert_eq!(dropdown.setting, setting);
        let entries = dropdown.entries();
        assert_eq!(
            entries[dropdown.list.selected(entries.len()).unwrap()].0,
            setting.choice(&before)
        );
        press(&mut app, KeyCode::Down);
        assert!(app.settings == before);
        assert_eq!(versions(&app), version);
        press(&mut app, KeyCode::Esc);
        assert!(app.modal.is_none());
        assert!(app.settings == before);
        assert_eq!(app.view.mode, View::Original);
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Enter);
        assert!(app.settings == before);
        assert_eq!(app.view.mode, View::Original);
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Up);
        press(&mut app, KeyCode::Enter);
        let mut arrows = app_at(setting);
        arrows.settings = before;
        arrows.view.mode = View::Original;
        press(&mut arrows, KeyCode::Left);
        assert!(app.settings == arrows.settings);
        assert_eq!(app.view.mode, arrows.view.mode);
    }
    for setting in Setting::ALL {
        if setting.list_title().is_some() {
            continue;
        }
        let mut app = app_at(setting);
        press(&mut app, KeyCode::Enter);
        assert!(app.modal.is_none(), "{setting:?}");
    }
    let mut app = app_at(Setting::Dither);
    app.focus = Focus::Preview;
    press(&mut app, KeyCode::Enter);
    assert!(app.modal.is_none());
}

#[test]
fn grid_cache_rebuilds_only_stale_stages() {
    let mut app = business_app(RgbaImage::new(20, 10), None);
    assert_eq!(app.grid_cache.grid.version(), 1);
    assert_eq!(app.grid_cache.dithered.version(), 0);
    app.view.mode = View::Dithered;
    app.sync(test_layout().preview);
    assert_eq!(app.grid_cache.dithered.version(), 1);
    app.sync(test_layout().preview);
    assert_eq!(app.grid_cache.grid.version(), 1);
    assert_eq!(app.grid_cache.dithered.version(), 1);
    app.settings.strength = 0.5;
    app.sync(test_layout().preview);
    assert_eq!(app.grid_cache.grid.version(), 1);
    assert_eq!(app.grid_cache.dithered.version(), 2);
    app.view.mode = View::Original;
    app.settings.rotation = Rotation::R180;
    app.settings.dot = 19;
    app.sync(test_layout().preview);
    assert_eq!(app.grid_cache.grid.version(), 2);
    assert_eq!(app.grid_cache.dithered.version(), 2);
    app.view.mode = View::Dithered;
    app.sync(test_layout().preview);
    assert_eq!(app.grid_cache.dithered.version(), 3);
    assert_eq!(app.grid_size(), (263, 474));
    let (w, h) = app.grid_size();
    assert_eq!(app.grid_cache.dithered().unwrap().len(), (w * h) as usize);
    let before = versions(&app);
    let replacement = RgbaImage::from_pixel(20, 10, image::Rgba([255, 255, 255, 255]));
    app.document = Document::new(replacement.width(), replacement.height());
    app.grid_cache.set_source(replacement);
    assert!(app.grid_cache.grid().is_none());
    assert!(app.grid_cache.dithered().is_none());
    assert_eq!(versions(&app), before);
    app.sync(test_layout().preview);
    assert_eq!(versions(&app), (before.0 + 1, before.1 + 1));
    assert_eq!(app.grid_size(), (w, h));
    assert_eq!(app.grid_cache.grid().unwrap().get_pixel(0, 0).0, [255; 4]);
}

#[test]
fn rotation_and_flip_report_invalid_dimensions() {
    for code in [KeyCode::Char('r'), KeyCode::Char('R'), KeyCode::Char('f')] {
        let mut app = App::builtin(RgbaImage::new(10, 10), None);
        app.settings.dot = 0;
        let settings = app.settings.clone();
        app.handle_key(key(code), &app.geometry(Rect::new(0, 0, 20, 10)));
        assert_eq!(
            app.notice.as_ref().map(|notice| notice.text.as_str()),
            Some("invalid print dimensions")
        );
        assert!(app.settings == settings);
    }
}

#[test]
fn rejected_arrow_adjustment_keeps_settings_and_reports_the_dimension_error() {
    let mut app = App::builtin(RgbaImage::new(2000, 2000), None);
    select(&mut app, Setting::Margin);
    let settings = app.settings.clone();
    assert!(settings.dimensions(app.source_size()).is_ok());

    app.handle_key(key(KeyCode::Right), &app.geometry(test_layout().preview));

    assert!(app.settings == settings);
    assert_eq!(app.notice(), Some("grid exceeds four million dots"));
}

#[test]
fn rejected_parameter_reset_keeps_settings_and_reports_the_dimension_error() {
    let mut app = App::builtin(RgbaImage::new(1950, 1950), None);
    app.settings.dot = 60;
    app.settings.margin = 100;
    select(&mut app, Setting::Dot);
    let settings = app.settings.clone();
    assert!(settings.dimensions(app.source_size()).is_ok());

    app.handle_key(
        key(KeyCode::Char('d')),
        &app.geometry(test_layout().preview),
    );

    assert!(app.settings == settings);
    assert_eq!(app.notice(), Some("grid exceeds four million dots"));
    assert_eq!(app.view.mode, View::Original);
}

#[test]
fn rejected_dropdown_choice_closes_and_reports_the_dimension_error() {
    let mut app = business_app(RgbaImage::new(2001, 2001), None);
    select(&mut app, Setting::Card);
    let settings = app.settings.clone();
    assert!(settings.dimensions(app.source_size()).is_ok());

    for code in [KeyCode::Enter, KeyCode::Up, KeyCode::Enter] {
        app.handle_key(key(code), &app.geometry(test_layout().preview));
    }

    assert!(app.settings == settings);
    assert_eq!(app.notice(), Some("grid exceeds four million dots"));
    assert!(app.modal.is_none());
}

#[test]
fn preview_toggle_and_adjustments_select_view_without_extra_redithering() {
    let mut app = App::builtin(RgbaImage::new(20, 10), None);
    select(&mut app, Setting::Strength);
    assert_eq!(app.view.mode, View::Original);
    for (focus, rebuilt) in [(false, true), (true, false)] {
        app.focus = if focus {
            Focus::Preview
        } else {
            Focus::Parameters
        };
        assert_eq!(press(&mut app, KeyCode::Char(' ')), rebuilt);
        assert_eq!(app.view.mode, View::Dithered);
        assert!(!press(&mut app, KeyCode::Char(' ')));
        assert_eq!(app.view.mode, View::Original);
    }
    app.focus = Focus::Parameters;
    assert!(!press(&mut app, KeyCode::Right));
    assert_eq!(app.view.mode, View::Original);
    assert!(press(&mut app, KeyCode::Left));
    assert_eq!(app.view.mode, View::Dithered);
    assert!(!press(&mut app, KeyCode::Char(' ')));
    app.panel = Outline::new(&GROUP_LENS);
    assert!(press(&mut app, KeyCode::Left));
    assert_eq!(app.view.mode, View::Original);
    for code in [KeyCode::Char('r'), KeyCode::Char('d')] {
        assert!(press(&mut app, code));
        assert_eq!(app.view.mode, View::Original);
    }
    app.view.mode = View::Mass;
    select(&mut app, Setting::Strength);
    let strength = app.settings.strength;
    press(&mut app, KeyCode::Left);
    assert_ne!(app.settings.strength, strength);
    assert_eq!(app.view.mode, View::Mass);
    app.apply(Effect::Preview(app.settings.clone())).unwrap();
    assert_eq!(app.view.mode, View::Mass);
}

#[test]
fn mass_toggle_builds_rgb_and_redraws_without_rebuilding_grid() {
    for focus in [false, true] {
        let mut app = App::builtin(RgbaImage::new(20, 10), None);
        app.focus = if focus {
            Focus::Preview
        } else {
            Focus::Parameters
        };
        app.settings = Settings::for_pixels(8, 10);
        app.settings.rotation = Rotation::R90;
        let area = test_layout().preview;
        app.sync(area);
        let grid_version = app.grid_cache.grid_version();
        app.handle_key(key(KeyCode::Char('a')), &app.geometry(area));
        assert_eq!(app.view.mode, View::Mass);
        assert!(app.sync(area));
        assert_eq!(app.grid_cache.grid_version(), grid_version);
        assert_eq!(app.grid_cache.dithered.version(), 0);
        let Some(Pixels::Rgb {
            image,
            version,
            view: View::Mass,
        }) = app.displayed()
        else {
            panic!("expected mass RGB pixels");
        };
        assert_eq!(image.dimensions(), (8, 10));
        assert_eq!(version, app.grid_cache.mass_version());
        assert!(!app.sync(area));
        assert!(!press(&mut app, KeyCode::Char('a')));
        assert_eq!(app.view.mode, View::Original);
        press(&mut app, KeyCode::Char('a'));
        press(&mut app, KeyCode::Char(' '));
        assert_eq!(app.view.mode, View::Dithered);
        press(&mut app, KeyCode::Char('a'));
        assert_eq!(app.view.mode, View::Mass);
        press(&mut app, KeyCode::Char('a'));
        assert_eq!(app.view.mode, View::Dithered);
        press(&mut app, KeyCode::Char('a'));
        app.open_image(PathBuf::from("next.png"), RgbaImage::new(20, 10), None);
        assert_eq!(
            (app.view.mode, app.view.mass_return),
            (View::Original, View::Original)
        );
    }
}

#[test]
fn image_grid_edits_use_the_loaded_source() {
    for (source, margin, expected_margin, expected_card, dot_margin, expected_dot) in [
        (None, 95, 100, crate::settings::CARDS[0], 400, 8),
        (Some((1, 1)), 95, 100, crate::settings::CARDS[0], 400, 8),
        (Some((16, 16)), 95, 100, crate::settings::CARDS[0], 400, 8),
        (
            Some((1024, 1024)),
            95,
            100,
            crate::settings::CARDS[0],
            400,
            9,
        ),
        (Some((1774, 1774)), 95, 95, BUSINESS_CARD, 0, 8),
    ] {
        let mut app = App::empty();
        if let Some((w, h)) = source {
            app.open_image("source.png".into(), RgbaImage::new(w, h), None);
        }
        app.settings.dot = 8;
        app.settings.margin = margin;
        select(&mut app, Setting::Margin);
        app.adjust(1);
        assert_eq!(app.settings.margin, expected_margin);

        app.settings.card = BUSINESS_CARD;
        app.settings.margin = 100;
        select(&mut app, Setting::Card);
        app.adjust(-1);
        assert_eq!(app.settings.card, expected_card);

        app.settings.card = crate::settings::CARDS[0];
        app.settings.dot = 9;
        app.settings.margin = dot_margin;
        select(&mut app, Setting::Dot);
        app.adjust(-1);
        assert_eq!(app.settings.dot, expected_dot);
        assert_eq!(app.settings.margin, dot_margin);
    }
}

#[test]
fn mass_error_notice_follows_view_and_minimap_visibility() {
    let mut app = App::builtin(RgbaImage::new(400, 400), None);
    let area = Rect::new(0, 0, 69, 36);
    app.view.mass.sigma = -1.0;
    app.view.mode = View::Mass;
    app.sync(area);
    let expected = format!("mass study: {}", app.grid_cache.mass_error().unwrap().0);
    assert_eq!(app.notice(), Some(expected.as_str()));
    assert!(!app.sync(area));
    assert_eq!(app.notice(), Some(expected.as_str()));
    app.set_notice("retained".into());
    assert_eq!(app.notice(), Some("retained"));
    app.notice = None;
    assert_eq!(app.notice(), Some(expected.as_str()));

    app.view.mode = View::Original;
    app.sync(area);
    assert_eq!(app.notice(), Some(expected.as_str()));
    app.view.viewport.zoom = Zoom::In(2);
    app.sync(area);
    assert_eq!(app.notice(), Some(expected.as_str()));
    app.view.mass_minimap = false;
    app.sync(area);
    assert!(app.notice().is_none());
    app.view.mass_minimap = true;
    app.view.viewport.hide_minimap = true;
    app.sync(area);
    assert!(app.notice().is_none());

    app.view.mode = View::Mass;
    app.view.mass = MassOptions::default();
    app.sync(area);
    assert!(app.notice().is_none());
}

#[test]
fn mass_minimap_builds_at_fit_in_glyph_mode() {
    let mut app = App::builtin(RgbaImage::new(400, 400), None);
    let area = Rect::new(0, 0, 69, 36);
    assert!(app.view.mass_minimap);
    let [graphics, ..] = rthid_graphics::Graphics::fakes();
    let image = Renderer::new(Some(graphics)).preview_surface(&app, area);
    assert!(!app.sync(image));
    assert_eq!(app.grid_cache.mass_version(), 0);
    assert!(app.geometry(image).minimap.is_none());
    let mut renderer = Renderer::default();
    renderer.minimap_inner = Some(Size::new(24, 12));
    let area = renderer.preview_surface(&app, area);
    assert!(app.sync(area));
    let inset = app.geometry(area).minimap.unwrap();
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
fn mass_minimap_builds_when_a_hidden_map_becomes_visible() {
    let mut app = App::builtin(RgbaImage::new(400, 400), None);
    let area = Rect::new(0, 0, 69, 36);
    app.view.viewport.hide_minimap = true;
    app.view.viewport.zoom = Zoom::In(2);
    assert!(!app.sync(area));
    assert_eq!(app.grid_cache.mass_version(), 0);
    app.view.viewport.hide_minimap = false;
    assert!(app.sync(area));
    assert_eq!(app.grid_cache.mass_version(), 1);
    assert!(matches!(
        app.inset(),
        Some(Pixels::Rgb {
            view: View::Mass,
            ..
        })
    ));
    assert!(matches!(
        app.displayed(),
        Some(Pixels::Rgb {
            view: View::Original,
            ..
        })
    ));
}

#[test]
fn hidden_mass_minimap_retains_cache_and_switches_inset_with_view() {
    let mut app = App::builtin(RgbaImage::new(400, 400), None);
    let area = Rect::new(0, 0, 69, 36);
    app.view.viewport.zoom = Zoom::In(2);
    assert!(app.sync(area));
    app.view.viewport.hide_minimap = true;
    assert!(!app.sync(area));
    assert_eq!(app.grid_cache.mass_version(), 1);
    // The cached mass inset is retained while the hidden minimap is not drawn.
    assert!(app.geometry(area).minimap.is_none());
    assert!(matches!(
        app.inset(),
        Some(Pixels::Rgb {
            view: View::Mass,
            ..
        })
    ));
    app.view.mass_minimap = false;
    assert!(matches!(
        app.inset(),
        Some(Pixels::Rgb {
            view: View::Original,
            ..
        })
    ));
    app.view.mode = View::Dithered;
    app.sync(area);
    assert!(matches!(app.inset(), Some(Pixels::Indexed { .. })));
    assert!(matches!(app.displayed(), Some(Pixels::Indexed { .. })));
}

#[test]
fn mass_minimap_refreshes_after_card_grid_changes() {
    let mut app = App::builtin(RgbaImage::new(400, 400), None);
    let area = Rect::new(0, 0, 69, 36);
    app.view.viewport.zoom = Zoom::In(2);
    assert!(app.sync(area));
    app.settings = Settings::for_pixels(200, 200);
    assert!(app.sync(area));
    let Some(Pixels::Rgb {
        image,
        view: View::Mass,
        ..
    }) = app.inset()
    else {
        panic!("expected mass inset");
    };
    assert_eq!(image.dimensions(), (200, 200));
    assert_eq!(image.dimensions(), app.grid_size());
    assert_eq!(app.grid_cache.mass_version(), 2);
}

#[test]
fn mass_minimap_toggle_preserves_grid_and_visibility() {
    for focus in [false, true] {
        let mut app = App::builtin(RgbaImage::new(400, 400), None);
        let area = Rect::new(0, 0, 69, 36);
        app.focus = if focus {
            Focus::Preview
        } else {
            Focus::Parameters
        };
        app.view.viewport.zoom = Zoom::In(2);
        assert!(app.sync(area));
        let before = versions(&app);
        for enabled in [false, true] {
            app.handle_key(key(KeyCode::Char('M')), &app.geometry(area));
            assert_eq!(app.view.mass_minimap, enabled);
            assert!(!app.sync(area));
            assert_eq!(versions(&app), before);
            assert_eq!(app.grid_cache.mass_version(), 1);
            assert!(!app.view.viewport.hide_minimap);
            assert_eq!(app.view.mode, View::Original);
        }
    }
}

#[test]
fn image_template_apply_uses_the_loaded_source() {
    for (through_library, source, margin, rejected) in [
        (true, None, 100, false),
        (true, Some((16, 16)), 100, false),
        (true, Some((1774, 1774)), 100, true),
        (false, Some((1, 1)), 400, false),
        (false, Some((16, 16)), 400, false),
        (false, Some((1024, 1024)), 400, true),
    ] {
        let name = format!("library {through_library} source {source:?}");
        let (expected_dot, expected_margin, notice) = if rejected {
            (20, 0, Some("grid exceeds four million dots"))
        } else {
            (8, margin, None)
        };
        let mut app = App::empty();
        if let Some((w, h)) = source {
            app.open_image("source.png".into(), RgbaImage::new(w, h), None);
        }
        let settings = Settings {
            dot: 8,
            margin,
            ..Settings::default()
        };
        let template = Template::capture("Border".into(), &settings);
        if through_library {
            app.library
                .commit(Change::UpsertTemplate(template))
                .unwrap();
            press(&mut app, KeyCode::Char('T'));
            press(&mut app, KeyCode::Enter);
        } else {
            app.modal = Some(Modal::templates());
            app.apply_step(Step {
                next: Next::Close,
                effect: Some(Effect::Preview(template.apply(&app.settings).unwrap())),
            });
        }
        assert!(
            app.settings
                == Settings {
                    dot: expected_dot,
                    margin: expected_margin,
                    ..Settings::default()
                },
            "{name}"
        );
        assert_eq!(app.modal.is_some(), rejected, "{name}");
        assert_eq!(app.notice(), notice, "{name}");
    }
}

#[test]
fn oversized_loaded_image_reports_the_limit_until_corrected() {
    let mut app = App::empty();
    app.settings.dot = 8;
    app.settings.margin = 400;
    app.open_image("large.png".into(), RgbaImage::new(1024, 1024), None);
    assert!(app.grid_cache.has_source());
    assert_eq!(app.notice(), Some("grid exceeds four million dots"));
    press(&mut app, KeyCode::Down);
    assert_eq!(app.notice(), Some("grid exceeds four million dots"));
    press(&mut app, KeyCode::Char('d'));
    assert!(app.grid_cache.placement(&app.settings).is_some());
    assert!(app.notice().is_none());
}

#[test]
fn mass_tones_follow_palette_changes() {
    let mut app = App::builtin(RgbaImage::new(20, 10), None);
    assert_eq!(app.view.mass_tones, None);
    app.view.mode = View::Mass;
    let area = test_layout().preview;
    app.sync(area);
    let version = app.grid_cache.mass_version();
    app.settings.palette = crate::settings::Palette::custom(&["#0a141e", "#d2dce6"]);
    assert!(app.sync(area));
    assert_eq!(app.grid_cache.mass_version(), version + 1);
    assert_eq!(
        app.grid_cache.mass().unwrap().get_pixel(0, 0).0,
        [210, 220, 230, 255]
    );
}

#[test]
fn original_preserves_rgb_and_alpha() {
    let source = RgbaImage::from_raw(8, 8, [255, 0, 0, 0, 25, 26, 128, 255].repeat(32)).unwrap();
    let expected = source.as_raw().clone();
    let mut app = App::builtin(source, None);
    app.settings = Settings::for_pixels(8, 8);
    app.refresh(false);
    let Some(Pixels::Rgb { image: pixels, .. }) = app.displayed() else {
        panic!("expected original RGB pixels");
    };
    assert_eq!(pixels.as_raw(), &expected);
    assert_eq!(app.grid_cache.grid.get().unwrap(), pixels);
}

#[test]
fn navigation_stays_in_range_and_skips_redither() {
    let mut app = app_at(Setting::Card);
    assert!(!press(&mut app, KeyCode::Up));
    assert_eq!(app.panel.selected(&GROUP_LENS), Some(Row::Header(0)));
    assert!(!press(&mut app, KeyCode::Up));
    assert_eq!(app.panel.selected(&GROUP_LENS), Some(Row::Header(0)));
    for _ in 0..Setting::ALL.len() + 4 {
        assert!(!press(&mut app, KeyCode::Char('j')));
    }
    assert_eq!(app.selected_setting(), Setting::ALL.last().copied());
    for code in [KeyCode::Char('x'), KeyCode::Esc] {
        assert!(!press(&mut app, code));
        assert_eq!(
            app.panel.selected(&GROUP_LENS),
            Some(Row::Item(Setting::ALL.len() - 1))
        );
        assert!(!app.quit);
    }
}

#[test]
fn keyboard_navigation_skips_inactive_rows_in_both_directions() {
    let mut app = app_at(Setting::Serpentine);
    app.settings.dither = Dither::Atkinson;
    press(&mut app, KeyCode::Down);
    assert_eq!(app.selected_setting(), Some(Setting::RgbBlur));
    press(&mut app, KeyCode::Up);
    assert_eq!(app.selected_setting(), Some(Setting::Serpentine));

    select(&mut app, Setting::Dither);
    app.settings.dither = Dither::Noise;
    press(&mut app, KeyCode::Down);
    assert_eq!(app.selected_setting(), Some(Setting::Seed));
}

#[test]
fn inactive_selected_row_stays_until_navigation() {
    let mut app = app_at(Setting::Seed);
    app.settings.dither = Dither::Atkinson;
    app.sync(test_layout().preview);
    let settings = app.settings.clone();
    press(&mut app, KeyCode::Right);
    assert!(app.settings == settings);
    assert_eq!(app.selected_setting(), Some(Setting::Seed));
    select(&mut app, Setting::Serpentine);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.selected_setting(), Some(Setting::RgbBlur));
}

#[test]
fn preview_focus_enter_does_not_toggle_a_group_header() {
    let mut app = App::builtin(RgbaImage::new(4, 4), None);
    app.panel.select(Row::Header(1), &GROUP_LENS);
    app.focus = Focus::Preview;
    assert!(!press(&mut app, KeyCode::Enter));
    assert!(!app.panel.is_collapsed(1));
    assert_eq!(app.panel.selected(&GROUP_LENS), Some(Row::Header(1)));
}

#[test]
fn bayer_ignores_inactive_diffusion_rows() {
    let mut app = app_at(Setting::Strength);
    press(&mut app, KeyCode::Left);
    app.settings.serpentine = false;
    app.settings.dither = Dither::Bayer4;
    app.settings.seed = 42;
    app.sync(test_layout().preview);
    app.view.mode = View::Original;
    for setting in [Setting::Strength, Setting::Serpentine] {
        select(&mut app, setting);
        for key in [
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::Enter,
            KeyCode::Char('d'),
        ] {
            let before = app.settings.clone();
            assert!(!press(&mut app, key));
            assert!(app.settings == before);
            assert_eq!(app.view.mode, View::Original);
        }
    }
}

#[test]
fn resetting_bayer_retains_other_diffusion_values() {
    let mut app = app_at(Setting::Strength);
    press(&mut app, KeyCode::Left);
    app.settings.serpentine = false;
    app.settings.dither = Dither::Bayer4;
    app.settings.seed = 42;
    app.sync(test_layout().preview);
    select(&mut app, Setting::Dither);
    app.view.mode = View::Dithered;
    assert!(press(&mut app, KeyCode::Char('d')));
    assert_eq!(app.settings.dither, Dither::Atkinson);
    assert_eq!(app.settings.strength, 0.9);
    assert!(!app.settings.serpentine);
    assert_eq!(app.settings.seed, 42);
}

#[test]
fn seed_steps_and_enter_only_change_noise() {
    let mut app = app_at(Setting::Seed);
    let before = app.settings.clone();
    assert!(!press(&mut app, KeyCode::Enter));
    assert!(app.settings == before);
    assert_eq!(app.view.mode, View::Original);
    app.settings.dither = Dither::Noise;
    app.settings.seed = 0;
    assert!(!press(&mut app, KeyCode::Left));
    assert_eq!(app.settings.seed, 0);
    assert_eq!(app.view.mode, View::Original);
    assert!(press(&mut app, KeyCode::Right));
    assert_eq!(app.settings.seed, 1);
    let seed = app.settings.seed;
    app.view.mode = View::Original;
    assert!(press(&mut app, KeyCode::Enter));
    assert_ne!(app.settings.seed, seed);
    assert_eq!(app.view.mode, View::Dithered);
    assert!(press(&mut app, KeyCode::Char('d')));
    assert_eq!(app.settings.seed, 0);
}

#[test]
fn numeric_settings_clamp_without_redither() {
    type Getter = fn(&Settings) -> f64;
    let cases: [(Setting, Getter); 8] = [
        (Setting::Dot, |p| f64::from(p.dot)),
        (Setting::Strength, |p| p.strength),
        (Setting::Brightness, |p| p.tone.brightness),
        (Setting::Contrast, |p| p.tone.contrast),
        (Setting::Gamma, |p| p.tone.gamma),
        (Setting::Black, |p| p.tone.black),
        (Setting::White, |p| p.tone.white),
        (Setting::Sharpen, |p| p.tone.sharpen),
    ];
    for (setting, get) in cases {
        let (_, low, high) = setting.range().unwrap();
        let mut app = app_at(setting);
        for (key, limit) in [(KeyCode::Left, low), (KeyCode::Right, high)] {
            for _ in 0..100 {
                press(&mut app, key);
            }
            assert_eq!(get(&app.settings), limit, "{setting:?}");
            assert!(
                !press(&mut app, key),
                "{setting:?} re-dithered at its limit"
            );
        }
    }
}

#[test]
fn toggles_and_palette_cycle() {
    let mut app = app_at(Setting::Mode);
    assert!(press(&mut app, KeyCode::Char('l')));
    assert!(matches!(app.settings.mode, Mode::Color));
    let mut app = app_at(Setting::Serpentine);
    press(&mut app, KeyCode::Right);
    let serpentine = app.settings.serpentine;
    assert!(!serpentine);
    let mut app = app_at(Setting::Palette);
    let palettes = Palettes::builtin();
    let expected: Vec<_> = palettes.iter().collect();
    // Wrapping back lands on the last built-in and applies its mode, if it has one.
    press(&mut app, KeyCode::Left);
    assert_eq!(
        app.settings.palette,
        Settings::default()
            .with_preset(expected.last().unwrap())
            .palette
    );
    assert_eq!(
        app.settings.mode,
        expected
            .last()
            .unwrap()
            .mode
            .unwrap_or(Settings::default().mode)
    );
    press(&mut app, KeyCode::Right);
    assert_eq!(
        app.settings.palette,
        Settings::default()
            .with_preset(expected.first().unwrap())
            .palette
    );
}

#[test]
fn reset_only_redithers_changed_values_and_preserves_pending_changes() {
    for (setting, dither) in Setting::ALL
        .into_iter()
        .map(|setting| (setting, Dither::Atkinson))
        .chain([(Setting::Seed, Dither::Noise)])
    {
        let mut app = App::builtin(RgbaImage::new(20, 10), None);
        select(&mut app, setting);
        assert!(!press(&mut app, KeyCode::Char('d')), "{setting:?}");
        app.settings.dither = dither;
        app.settings.seed = 0;
        app.sync(test_layout().preview);
        if !setting.is_active(&app.settings) {
            let before = app.settings.clone();
            app.view.mode = View::Original;
            for key in [
                KeyCode::Left,
                KeyCode::Right,
                KeyCode::Enter,
                KeyCode::Char('d'),
            ] {
                assert!(!press(&mut app, key));
                assert!(app.settings == before);
                assert_eq!(app.view.mode, View::Original);
            }
            continue;
        }
        if setting == Setting::RgbBlur {
            app.view.mode = View::Dithered;
            app.sync(test_layout().preview);
        }
        let change = if matches!(
            setting,
            Setting::Black
                | Setting::Sharpen
                | Setting::Seed
                | Setting::Margin
                | Setting::Bleed
                | Setting::RgbBlur
        ) {
            KeyCode::Right
        } else {
            KeyCode::Left
        };
        let rebuilds = !matches!(setting, Setting::Dot | Setting::RgbBlur);
        assert_eq!(press(&mut app, change), rebuilds, "{setting:?}");
        assert_eq!(press(&mut app, KeyCode::Char('d')), rebuilds, "{setting:?}");
        assert!(!press(&mut app, KeyCode::Char('d')), "{setting:?}");
    }
    let mut app = app_at(Setting::Card);
    press(&mut app, KeyCode::Char('r'));
    assert!(!press(&mut app, KeyCode::Char('d')));
    app.handle_key(key(KeyCode::Right), &app.geometry(test_layout().preview));
    app.handle_key(
        key(KeyCode::Char('d')),
        &app.geometry(test_layout().preview),
    );
    let version = versions(&app);
    app.refresh(false);
    assert_eq!(versions(&app), version);

    let mut app = app_at(Setting::Card);
    press(&mut app, KeyCode::Char('f'));
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Char('r'));
    select(&mut app, Setting::Mode);
    press(&mut app, KeyCode::Right);
    assert!(press(&mut app, KeyCode::Char('d')));
    assert!(matches!(app.settings.mode, Mode::Tone));
    assert!(app.settings.flip);
    assert_eq!(
        (app.settings.card, app.settings.rotation),
        (BUSINESS_CARD, Rotation::R90)
    );
}

#[test]
fn flip_toggles_in_both_focuses_and_views_and_rebuilds_once() {
    for focus in [false, true] {
        for view in [View::Original, View::Dithered, View::Mass] {
            let mut app = App::builtin(RgbaImage::new(16, 12), None);
            app.settings = Settings::for_pixels(16, 12);
            app.focus = if focus {
                Focus::Preview
            } else {
                Focus::Parameters
            };
            app.view.mode = view;
            app.refresh(false);
            assert!(!app.settings.flip);
            for expected in [true, false] {
                let before = versions(&app);
                assert!(press(&mut app, KeyCode::Char('f')));
                assert_eq!(app.settings.flip, expected);
                assert_eq!(app.view.mode, view);
                let after = (before.0 + 1, before.1 + u64::from(view == View::Dithered));
                assert_eq!(versions(&app), after);
                app.refresh(false);
                assert_eq!(versions(&app), after);
            }
            press(&mut app, KeyCode::Char('o'));
            press(&mut app, KeyCode::Char('f'));
            assert!(!app.settings.flip);
        }
    }
}

#[test]
fn rotation_keeps_the_actual_dither_grid() {
    let mut app = business_app(RgbaImage::new(256, 128), None);
    app.view.mode = View::Dithered;
    let size = app.grid_size();
    for (key, expected) in [
        ('r', Rotation::R90),
        ('r', Rotation::R180),
        ('r', Rotation::R270),
        ('r', Rotation::R0),
        ('R', Rotation::R270),
        ('R', Rotation::R180),
        ('R', Rotation::R90),
        ('R', Rotation::R0),
    ] {
        assert!(press(&mut app, KeyCode::Char(key)));
        assert_eq!(app.settings.rotation, expected);
        assert_eq!(app.grid_size(), size);
        assert_eq!(
            app.grid_cache.dithered().unwrap().len(),
            (size.0 * size.1) as usize
        );
    }
}

#[test]
fn print_controls_rebuild_once_and_preserve_the_view() {
    let mut app = business_app(RgbaImage::new(20, 10), None);
    select(&mut app, Setting::Dot);
    let before = versions(&app);
    assert!(press(&mut app, KeyCode::Right));
    assert_eq!(app.grid_size(), (238, 429));
    assert_eq!(versions(&app), (before.0 + 1, before.1));
    assert_eq!(app.view.mode, View::Original);
    assert!(!app.sync(test_layout().preview));
    app.view.mode = View::Dithered;
    app.refresh(false);
    for (setting, key) in [
        (Setting::Zoom, KeyCode::Right),
        (Setting::PanX, KeyCode::Right),
        (Setting::PanY, KeyCode::Left),
    ] {
        select(&mut app, setting);
        let before = versions(&app);
        assert!(press(&mut app, key));
        assert_eq!(versions(&app), (before.0 + 1, before.1 + 1));
        assert_eq!(app.view.mode, View::Dithered);
        assert!(!app.sync(test_layout().preview));
    }
    for setting in [Setting::Zoom, Setting::PanX, Setting::PanY] {
        app.settings.zoom = 400;
        app.settings.pan_x = 100;
        app.settings.pan_y = 100;
        app.refresh(false);
        select(&mut app, setting);
        let before = versions(&app);
        assert!(!press(&mut app, KeyCode::Right));
        assert_eq!(versions(&app), before);
    }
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
