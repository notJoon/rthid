use super::*;

#[test]
fn rgb_blur_offsets_the_dithered_dots_before_png_scaling() {
    let source = RgbaImage::from_fn(8, 8, |x, _| {
        let v = if x == 3 { 255 } else { 0 };
        image::Rgba([v, v, v, 255])
    });
    let mut app = App::builtin(source, Some("preview.png".into()));
    let plain = encoded_export(jobs(&mut app).pop().unwrap()).1;
    let version = app.grid_cache.dithered.version();
    select(&mut app, Setting::RgbBlur);
    for offset in [1, 2] {
        press(&mut app, KeyCode::Right);
        assert_eq!(app.settings.rgb_blur, offset);
        assert_eq!(app.grid_cache.dithered.version(), version);
        let Some(Pixels::Blurred { dots, .. }) = app.displayed() else {
            panic!("missing screen preview")
        };
        let image = RgbaImage::from_fn(8, 8, |x, y| {
            let [r, g, b] = dots.rgb(x, y);
            image::Rgba([r, g, b, 255])
        });
        let scale = plain.width() / image.width();
        for x in 0..image.width() {
            let v = |distance: i32| if x as i32 == 3 + distance { 255 } else { 0 };
            assert_eq!(image.get_pixel(x, 0).0, [v(-offset), v(0), v(offset), 255]);
        }
        let expected = image;
        let png = encoded_export(jobs(&mut app).pop().unwrap()).1;
        for (x, y, pixel) in png.enumerate_pixels() {
            assert_eq!(pixel, expected.get_pixel(x / scale, y / scale));
        }
    }
    press(&mut app, KeyCode::Char('d'));
    assert_eq!(plain, encoded_export(jobs(&mut app).pop().unwrap()).1);
}

#[test]
fn switching_cards_keeps_the_explicit_png_destination() {
    let path = PathBuf::from("explicit.png");
    let mut app = App::builtin(RgbaImage::new(8, 12), Some(path.clone()));
    for card in [crate::settings::CARDS[0], BUSINESS_CARD] {
        app.settings.card = card;
        app.refresh(false);
        assert!(
            matches!(jobs(&mut app).as_slice(), [Job::Export { path: output, .. }] if output == &path)
        );
    }
}

#[test]
fn card_change_at_identical_dimensions_clears_the_previous_png_notice() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(
        Some(("photo.png".into(), RgbaImage::new(250, 450))),
        Some(dir.path().into()),
        None,
        Some(25),
        Loaded::default(),
    );
    let previous = dir.path().join("photo-image-25dpi.png");
    let current = dir.path().join("photo-business-portrait-25dpi.png");
    let error = |path| {
        IoOutcome::Exported(Err(IoError {
            path,
            op: IoOp::Encode,
            cause: IoCause::Io(std::io::Error::other("disk full")),
        }))
    };
    jobs(&mut app);
    app.complete(done(&app, error(previous.clone())));
    assert!(app.notice().unwrap().ends_with(previous.to_str().unwrap()));
    let version = app.grid_cache.grid_version();
    app.settings.card = BUSINESS_CARD;
    app.refresh(false);
    assert_eq!(app.grid_cache.grid_version(), version);
    assert!(matches!(jobs(&mut app).as_slice(), [Job::Export { path, .. }] if path == &current));
    assert!(!app.complete(done(&app, error(previous))));
    assert!(app.notice().is_none());
    app.complete(done(&app, error(current.clone())));
    assert!(app.notice().unwrap().ends_with(current.to_str().unwrap()));
}

#[test]
fn sized_export_samples_original_detail_and_preview_coordinate_exposure() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("stripes.png");
    RgbaImage::from_fn(2048, 16, |x, _| {
        let value = if x % 2 == 0 { 0 } else { 255 };
        image::Rgba([value, value, value, 255])
    })
    .save(&path)
    .unwrap();
    let (preview, original) = rthid_io::image::load_with_original(&path).unwrap();
    assert_eq!(preview.dimensions(), (1024, 8));
    let make_app = |original| {
        let mut app = App::new(None, Some("out.png".into()), None, None, Loaded::default());
        app.settings = Settings::for_pixels(1024, 8);
        app.open_image(path.clone(), preview.clone(), original);
        app
    };
    let mut full = make_app(original);
    let mut small = make_app(None);
    let png = |app: &mut App| encoded_bytes(jobs(app).pop().unwrap()).1;
    assert_eq!(png(&mut full), png(&mut small));
    for app in [&mut full, &mut small] {
        app.settings.zoom = 200;
        app.refresh(false);
    }
    let detail = png(&mut full);
    let fallback = png(&mut small);
    assert!(detail != fallback);
    let before = image::load_from_memory(&detail).unwrap().to_rgba8();
    full.settings.rgb_blur = 1;
    full.refresh(false);
    let screened = encoded_export(jobs(&mut full).pop().unwrap()).1;
    // The full-resolution worker shifts by one dot (two output pixels).
    let (x, y) = (578, 4);
    assert_eq!(
        screened.get_pixel(x, y).0,
        [
            before.get_pixel(x + 2, y)[0],
            before.get_pixel(x, y)[1],
            before.get_pixel(x - 2, y)[2],
            255
        ]
    );
    assert_ne!(screened.get_pixel(x, y), before.get_pixel(x, y));
    full.settings.rgb_blur = 0;
    full.refresh(false);
    assert_eq!(png(&mut full), detail);
    let layer = full.document.add_layer("Burn".into());
    full.document
        .paint(layer, |map| map.add(400, 3, -16 * crate::document::STOP));
    full.refresh(false);
    let after = encoded_export(jobs(&mut full).pop().unwrap()).1;
    // Original (801, 6) is inside the dab. Placement crops (512, 4) and PNG scale is two.
    assert_eq!(before.get_pixel(578, 4)[0], 255);
    assert_eq!(after.get_pixel(578, 4)[0], 0);
    assert_eq!(after.get_pixel(582, 4)[0], 255);
    assert_eq!(after.get_pixel(578, 8)[0], 255);
    full.document.target_mut().unwrap().name = "Renamed".into();
    full.refresh(false);
    assert!(jobs(&mut full).is_empty());

    // The preview rounds this extra exposure to the same pixel value.
    let version = full.grid_cache.grid_version();
    full.document.paint(layer, |map| map.add(401, 3, 1));
    full.refresh(false);
    assert_eq!(full.grid_cache.grid_version(), version);
    assert_eq!(jobs(&mut full).len(), 1);

    full.document.set_visible(layer, false);
    full.refresh(false);
    assert_eq!(png(&mut full), detail);
    full.settings.card = crate::settings::CARDS[0];
    full.refresh(false);
    assert_eq!(png(&mut full), fallback);
}

#[test]
fn image_export_updates_for_dot_size_and_rotation() {
    let mut app = App::new(
        Some(("test.png".into(), RgbaImage::new(30, 20))),
        Some("preview.png".into()),
        None,
        Some(254),
        Loaded::default(),
    );
    assert_eq!(
        encoded_export(jobs(&mut app).pop().unwrap()).1.dimensions(),
        (60, 40)
    );
    app.view.mode = View::Mass;
    app.refresh(false);
    assert!(jobs(&mut app).is_empty());
    let before = versions(&app);
    let mass_version = app.grid_cache.mass_version();
    app.settings.dot = 40;
    app.refresh(false);
    assert_eq!(versions(&app), before);
    assert_eq!(app.grid_cache.mass_version(), mass_version);
    assert_eq!(app.view.mode, View::Mass);
    assert_eq!(app.grid_size(), (30, 20));
    assert_eq!(
        encoded_export(jobs(&mut app).pop().unwrap()).1.dimensions(),
        (120, 80)
    );
    app.settings.rotation = Rotation::R90;
    app.refresh(false);
    assert_eq!(app.grid_size(), (20, 30));
    assert_eq!(
        encoded_export(jobs(&mut app).pop().unwrap()).1.dimensions(),
        (80, 120)
    );
    app.settings.margin = 20;
    app.settings.bleed = 3;
    app.refresh(false);
    assert_eq!(
        encoded_export(jobs(&mut app).pop().unwrap()).1.dimensions(),
        (184, 224)
    );
    app.refresh(false);
    assert!(jobs(&mut app).is_empty());

    let mut app = App::builtin(RgbaImage::new(30, 20), Some("preview.png".into()));
    jobs(&mut app);
    let before = versions(&app);
    app.settings.dot = 40;
    app.refresh(false);
    assert_eq!(versions(&app), before);
    assert!(jobs(&mut app).is_empty());
}

#[test]
fn export_size_snapshots_use_preview_or_physical_dimensions() {
    for (dpi, expected) in [(None, (1000, 1800)), (Some(600), (1181, 2126))] {
        let mut app = App::new(
            None,
            Some("preview.png".into()),
            None,
            dpi,
            Loaded::default(),
        );
        app.settings.card = BUSINESS_CARD;
        app.open_image("test.png".into(), RgbaImage::new(4, 4), None);
        let job = jobs(&mut app).pop().unwrap();
        app.settings.bleed = 3;
        assert_eq!(encoded_export(job).1.dimensions(), expected);
        app.refresh(false);
        let expected = if dpi.is_some() {
            (1323, 2268)
        } else {
            (1120, 1920)
        };
        assert_eq!(
            encoded_export(jobs(&mut app).pop().unwrap()).1.dimensions(),
            expected
        );
    }
}

#[test]
fn oversized_png_is_reported_before_submission() {
    let mut app = App::new(
        None,
        Some("preview.png".into()),
        None,
        Some(4800),
        Loaded::default(),
    );
    app.settings.card = crate::settings::Card::from_id("postcard");
    app.open_image("test.png".into(), RgbaImage::new(4, 4), None);
    assert!(jobs(&mut app).is_empty());
    assert_eq!(
        app.export_status(),
        Some("PNG: output size 18898x27969 exceeds 268435456 pixels: preview.png")
    );
    assert!(app.export_result().is_err());
}

#[test]
fn mass_svg_queues_once_and_writes_svg() {
    let path = PathBuf::from("mass.svg");
    let mut app = App::new(
        Some(("test.png".into(), RgbaImage::new(8, 6))),
        None,
        Some(path.clone()),
        None,
        Loaded::default(),
    );
    let queued = jobs(&mut app);
    assert_eq!(queued.len(), 1);
    let (output, bytes) = encoded_bytes(queued.into_iter().next().unwrap());
    assert_eq!(output, path);
    assert!(bytes.starts_with(b"<svg"));
    app.refresh(false);
    assert!(jobs(&mut app).is_empty());
    app.finish();
    assert!(jobs(&mut app).is_empty());
}

fn failed_mass_svg_app() -> (App, PathBuf) {
    let path = PathBuf::from("mass.svg");
    let mut app = App::new(None, None, Some(path.clone()), None, Loaded::default());
    app.view.mass.sigma = -1.0;
    app.open_image("test.png".into(), RgbaImage::new(8, 6), None);
    (app, path)
}

#[test]
fn mass_svg_reports_a_failed_mass_build() {
    let (mut app, _) = failed_mass_svg_app();
    assert!(jobs(&mut app).is_empty());
    assert!(
        app.export_status()
            .is_some_and(|status| status.starts_with("SVG: mass study:"))
    );
    assert!(app.export_result().is_err());
}

#[test]
fn mass_svg_recovers_after_a_failed_mass_build() {
    let (mut app, path) = failed_mass_svg_app();
    app.view.mass = MassOptions::default();
    app.refresh(false);
    assert!(
        matches!(jobs(&mut app).as_slice(), [Job::Export { path: output, .. }] if output == &path)
    );
    app.complete(done(&app, IoOutcome::Exported(Ok(path))));
    assert!(app.export_status().is_none());
    assert!(app.export_result().is_ok());
}

#[test]
fn png_and_mass_svg_queue_together_and_svg_errors_surface() {
    let svg = PathBuf::from("mass.svg");
    let mut app = App::new(
        Some(("test.png".into(), RgbaImage::new(8, 6))),
        Some("preview.png".into()),
        Some(svg.clone()),
        None,
        Loaded::default(),
    );
    let queued = jobs(&mut app);
    assert_eq!(queued.len(), 2);
    assert!(
        queued
            .iter()
            .any(|job| matches!(job, Job::Export { path, .. } if path == &svg))
    );
    let error = rthid_io::io::IoError {
        op: rthid_io::io::Op::Encode,
        path: svg,
        cause: rthid_io::io::Cause::Io(std::io::Error::other("denied")),
    };
    app.complete(done(&app, IoOutcome::Exported(Err(error))));
    assert_eq!(app.export_status(), Some("SVG: denied: mass.svg"));
    app.complete(done(&app, IoOutcome::Exported(Ok("preview.png".into()))));
    assert_eq!(app.notice(), Some("SVG: denied: mass.svg"));
}

fn encoded_bytes(job: Job) -> (PathBuf, Vec<u8>) {
    let Job::Export { path, write, .. } = job else {
        panic!("expected export");
    };
    let mut file = tempfile::tempfile().unwrap();
    write(&mut file).unwrap();
    use std::io::{Read, Seek};
    file.rewind().unwrap();
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).unwrap();
    (path, bytes)
}

fn encoded_export(job: Job) -> (PathBuf, image::RgbaImage) {
    let (path, bytes) = encoded_bytes(job);
    (path, image::load_from_memory(&bytes).unwrap().to_rgba8())
}

#[test]
fn export_jobs_protect_the_destination_and_retain_errors_until_success() {
    use rthid_io::io::Op;
    let path = PathBuf::from("preview.png");
    let mut app = business_app(RgbaImage::new(4, 2), Some(path.clone()));
    app.request_open("photo.png".into(), Some("/images".into()));
    let mut queued = jobs(&mut app);
    let (output, image) = encoded_export(queued.remove(0));
    assert_eq!(output, path);
    assert_eq!(image.dimensions(), (1000, 1800));
    assert!(
        image
            .pixels()
            .all(|pixel| pixel.0[..3] == app.settings.palette.colors()[0].rgb)
    );
    assert!(
        matches!(queued.as_slice(), [Job::Open { path: source, dir: Some(dir), protect }]
            if protect == &vec![path.clone()] && source == &PathBuf::from("photo.png") && dir == &PathBuf::from("/images"))
    );
    app.complete(done(&app, IoOutcome::Opened(Err(failure(Op::Decode)))));
    assert!(app.complete(done(&app, IoOutcome::Exported(Err(failure(Op::Encode))))));
    let error = app.export_status().unwrap().to_owned();
    assert_eq!(app.notice(), Some(error.as_str()));
    assert!(app.export_result().is_err());
    let grid_version = app.grid_cache.grid.version();
    for code in [KeyCode::Char('r'), KeyCode::Char('q'), KeyCode::Char('y')] {
        app.handle_key(key(code), &app.geometry(test_layout().preview));
    }
    assert!(app.quit);
    assert_eq!(app.grid_cache.grid.version(), grid_version);
    jobs(&mut app);
    app.finish();
    assert!(matches!(jobs(&mut app).as_slice(), [Job::Export { .. }]));
    assert_eq!(app.export_status(), Some(error.as_str()));
    assert!(!app.complete(done(&app, IoOutcome::Exported(Err(failure(Op::Encode))))));
    let mut timeout = failure(Op::Encode);
    timeout.cause = rthid_io::io::Cause::TimedOut;
    assert!(app.complete(done(&app, IoOutcome::Exported(Err(timeout)))));
    assert!(
        app.export_result()
            .unwrap_err()
            .to_string()
            .contains("did not finish before quitting")
    );
    assert!(app.complete(done(&app, IoOutcome::Exported(Ok(path.clone())))));
    assert!(app.export_status().is_none());
    assert!(app.notice().is_none());
    assert!(app.export_result().is_ok());
    assert!(!app.complete(done(&app, IoOutcome::Exported(Ok(path)))));
}

#[test]
fn open_image_resets_navigation_and_rewrites_companion() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("preview.png");
    let mut app = business_app(RgbaImage::new(4, 2), Some(output.clone()));
    let (path, image) = encoded_export(jobs(&mut app).pop().unwrap());
    assert_eq!(path, output);
    assert_eq!(image.dimensions(), (1000, 1800));
    app.settings = app
        .settings
        .with_preset(app.library.palettes.get(1).unwrap());
    app.settings.tone.brightness = 0.2;
    app.settings.rotation = Rotation::R90;
    app.settings.zoom = 150;
    app.settings.pan_x = 25;
    app.settings.pan_y = -40;
    app.settings.flip = true;
    app.view.mode = View::Dithered;
    app.refresh(false);
    let settings = app.settings.clone();
    let before = versions(&app);
    app.view.viewport.zoom = Zoom::In(2);
    app.view.viewport.x = 1;
    app.view.viewport.hide_minimap = true;
    app.pointer.set_preview(Drag {
        point: (3, 4),
        origin: (1, 0),
        moved: true,
        minimap: false,
    });
    let path = PathBuf::from("replacement.png");
    app.open_image(path.clone(), RgbaImage::new(3, 5), None);
    assert_eq!(app.source_path(), Some(path.as_path()));
    assert_eq!(app.view.viewport.zoom, Zoom::Fit);
    assert_eq!((app.view.viewport.x, app.view.viewport.y), (0, 0));
    assert!(!app.view.viewport.hide_minimap);
    assert!(app.pointer.preview_drag().is_none() && app.view.mode == View::Original);
    assert_eq!(app.settings.rotation, Rotation::R0);
    assert!(!app.settings.flip);
    assert_eq!(
        (app.settings.zoom, app.settings.pan_x, app.settings.pan_y),
        (100, 0, 0)
    );
    assert_eq!(app.settings.options(), settings.options());
    assert_eq!(app.settings.palette, settings.palette);
    assert_eq!(app.grid_size(), (250, 450));
    assert_eq!(versions(&app), (before.0 + 1, before.1 + 1));
    let (path, image) = encoded_export(jobs(&mut app).pop().unwrap());
    assert_eq!(path, output);
    assert_eq!(image.dimensions(), (1000, 1800));
}

#[test]
#[ignore = "release PNG export timing"]
fn time_full_resolution_card_export() {
    use std::{
        hash::{DefaultHasher, Hash, Hasher},
        time::Instant,
    };
    for (w, h, dot, layers, dpi) in [
        (16384, 16, 100, 0, 25),
        (4096, 3072, 20, 0, 25),
        (4096, 3072, 20, 0, 300),
        (16384, 512, 100, 8, 25),
        (16384, 1024, 100, 8, 25),
    ] {
        let source = RgbaImage::from_fn(w, h, |x, y| {
            image::Rgba([x as u8, y as u8, (x ^ y) as u8, 255])
        });
        let preview = image::imageops::resize(
            &source,
            1024,
            (h * 1024 / w).max(1),
            image::imageops::FilterType::Triangle,
        );
        let mut app = App::new(
            None,
            Some("out.png".into()),
            None,
            Some(dpi),
            Loaded::default(),
        );
        app.settings.card = BUSINESS_CARD;
        app.settings.dot = dot;
        app.open_image("photo.png".into(), preview, Some(source.into()));
        for i in 0..layers {
            let layer = app.document.add_layer(format!("Dodge {i}"));
            app.document.paint(layer, |map| map.add(512 + i, 16, 32));
        }
        app.settings.zoom = 400;
        let mut times = Vec::new();
        for n in 0..11 {
            app.settings.pan_x = if n % 2 == 0 { 0 } else { 10 };
            let start = Instant::now();
            app.refresh(false);
            let bytes = encoded_bytes(jobs(&mut app).pop().unwrap()).1;
            times.push(start.elapsed());
            let mut hash = DefaultHasher::new();
            bytes.hash(&mut hash);
            if n < 2 {
                eprintln!("{w}x{h} {dpi}dpi hash {}", hash.finish());
            }
        }
        times.sort();
        eprintln!("{w}x{h} {dpi}dpi median {:?}", times[5]);
    }
}

#[test]
fn export_picker_cycles_formats_validates_dpi_and_uses_the_directory() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::builtin(RgbaImage::new(8, 8), None);
    let mut modal = Modal::export_file(dir.path().into(), 1, "scan.tif".into(), BUSINESS_CARD);
    let submit = |modal: &mut Modal| {
        modal
            .handle_key(key(KeyCode::Enter), app.modal_ctx())
            .effect
    };
    assert!(
        matches!(submit(&mut modal), Some(Effect::Export {path, format: Format::Png, dpi: None}) if path == dir.path().join("scan-business-portrait.png"))
    );
    modal.handle_key(key(KeyCode::Tab), app.modal_ctx());
    modal.handle_key(key(KeyCode::F(2)), app.modal_ctx());
    crate::ui::Fields::default().paste(&mut modal, "4801");
    assert!(matches!(submit(&mut modal), Some(Effect::Notice(_))));
    crate::ui::Fields::default().key(&mut modal, key(KeyCode::Backspace));
    assert!(
        matches!(submit(&mut modal), Some(Effect::Export {path, format: Format::Zip, dpi: Some(480)}) if path == dir.path().join("scan-business-portrait-480dpi.zip"))
    );
    modal.handle_key(key(KeyCode::Tab), app.modal_ctx());
    assert!(
        matches!(submit(&mut modal), Some(Effect::Export {path, format: Format::Svg, dpi: None}) if path == dir.path().join("scan-business-portrait.svg"))
    );
    modal.handle_key(key(KeyCode::Tab), app.modal_ctx());
    modal.handle_key(key(KeyCode::BackTab), app.modal_ctx());
    crate::ui::Fields::default().paste(&mut modal, dir.path().to_str().unwrap());
    app.apply_step(modal.handle_key(key(KeyCode::Enter), app.modal_ctx()));
    let (path, svg) = encoded_bytes(jobs(&mut app).pop().unwrap());
    assert_eq!(path, dir.path().join("test-image.svg"));
    assert!(String::from_utf8(svg).unwrap().contains("<svg"));
}

#[test]
fn completed_exports_refresh_only_the_requested_export_directory() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    let mut app = App::builtin(RgbaImage::new(1, 1), None);
    press(&mut app, KeyCode::Char('E'));
    let tag = app.dialog().unwrap();
    std::fs::write(dir.path().join("selected.png"), []).unwrap();
    let listing = rthid_io::dir::list_dir(dir.path()).unwrap();
    app.complete(done(&app, IoOutcome::Listed(Ok(listing))));
    press(&mut app, KeyCode::Down);
    jobs(&mut app);
    std::fs::write(dir.path().join("image.png"), []).unwrap();
    for export_tag in [crate::export::COMPANION_TAG, tag] {
        app.complete(Done::new(
            export_tag,
            std::time::Duration::ZERO,
            IoOutcome::Exported(Ok(dir.path().join("image.png"))),
        ));
        assert!(
            matches!(app.take_jobs().as_slice(), [(Job::ListExports(path), requester)]
            if crate::same_path(path, dir.path()) && *requester == tag)
        );
    }
    let listing = rthid_io::dir::list_dir(dir.path()).unwrap();
    app.complete(done(&app, IoOutcome::Listed(Ok(listing))));
    assert_eq!(
        app.notice(),
        Some(format!("exported {}", dir.path().join("image.png").display()).as_str())
    );
    let Some(Modal::OpenFile(picker)) = &app.modal else {
        panic!("expected export picker")
    };
    let index = picker.list.selected(picker.entries.len()).unwrap();
    assert!(!picker.typed);
    assert_eq!(picker.entries[index].name, "selected.png");

    app.request_list(sub.clone());
    jobs(&mut app);
    app.complete(done(
        &app,
        IoOutcome::Exported(Ok(dir.path().join("old.png"))),
    ));
    assert!(jobs(&mut app).is_empty());
    app.complete(done(&app, IoOutcome::Exported(Ok(sub.join("new.png")))));
    assert!(matches!(jobs(&mut app).as_slice(), [Job::ListExports(path)] if path == &sub));

    // User-initiated navigation still clears the status notice once its listing arrives.
    app.request_list(sub.clone());
    jobs(&mut app);
    let sub_listing = rthid_io::dir::list_dir(&sub).unwrap();
    app.complete(done(&app, IoOutcome::Listed(Ok(sub_listing))));
    assert_eq!(app.notice(), None);
}

#[test]
fn pending_interactive_export_is_protected_when_opening_a_session() {
    let dir = tempfile::tempdir().unwrap();
    let session_dir = dir.path().join("work.rthid");
    let saved = App::builtin(RgbaImage::new(2, 2), None);
    crate::session::write(
        &session_dir,
        crate::session::Session {
            source: std::sync::Arc::new(RgbaImage::new(2, 2)),
            source_path: PathBuf::from("test.png"),
            original_path: None,
            document: saved.document.clone(),
            settings: saved.settings.clone(),
            view: saved.view.clone(),
        },
    )
    .unwrap();
    let mut app = App::builtin(RgbaImage::new(2, 2), None);
    let dest = session_dir.join("out.png");
    press(&mut app, KeyCode::Char('E'));
    jobs(&mut app);
    app.handle_paste(dest.to_str().unwrap());
    press(&mut app, KeyCode::Enter);
    let export_tag = match app.take_jobs().as_slice() {
        [(Job::Export { path, .. }, tag)] if path == &dest => *tag,
        other => panic!("expected interactive export job, got {}", other.len()),
    };

    app.request_open(session_dir.clone(), None);
    let load_job = app.take_jobs().pop().expect("load job").0;
    let Job::Load { path, read } = load_job else {
        panic!("expected Job::Load");
    };
    let error = read(&path).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("export destination is inside the session directory"),
        "{error}"
    );

    // Completing the interactive export releases protection so the session can be opened.
    app.complete(Done::new(
        export_tag,
        std::time::Duration::ZERO,
        IoOutcome::Exported(Ok(dest)),
    ));
    app.request_open(session_dir, None);
    let load_job = app.take_jobs().pop().expect("load job").0;
    let Job::Load { path, read } = load_job else {
        panic!("expected Job::Load");
    };
    assert!(read(&path).is_ok());
}

#[test]
fn export_requires_overwrite_confirmation_and_reports_the_worker_result() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plates.zip");
    std::fs::write(&path, "previous").unwrap();
    let mut app = App::builtin(RgbaImage::new(8, 8), None);
    press(&mut app, KeyCode::Char('E'));
    assert!(matches!(jobs(&mut app).as_slice(), [Job::ListExports(_)]));
    app.handle_paste(path.to_str().unwrap());
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Enter);
    assert!(matches!(app.modal, Some(Modal::Confirm { .. })));
    assert!(jobs(&mut app).is_empty());
    press(&mut app, KeyCode::Esc);
    assert!(app.dialog().is_some());
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('y'));
    assert!(app.modal.is_none());
    let (job, tag) = app.take_jobs().pop().unwrap();
    let (output, bytes) = encoded_bytes(job);
    assert_eq!(output, path);
    assert!(bytes.starts_with(b"PK"));
    app.complete(Done::new(
        tag,
        std::time::Duration::ZERO,
        IoOutcome::Exported(Ok(path.clone())),
    ));
    assert_eq!(
        app.notice(),
        Some(format!("exported {}", path.display()).as_str())
    );
}

#[test]
fn export_rejects_the_source_session_and_all_companion_destinations() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("photo.png");
    RgbaImage::new(8, 8).save(&source).unwrap();
    let svg = dir.path().join("mass.svg");
    let mut app = App::new(
        Some((source.clone(), RgbaImage::new(8, 8))),
        Some(dir.path().into()),
        Some(svg.clone()),
        None,
        Loaded::default(),
    );
    let session = dir.path().join("photo.rthid");
    std::fs::create_dir(&session).unwrap();
    app.sessions.dir = Some(session.clone());
    jobs(&mut app);
    for path in [
        source,
        session,
        svg,
        dir.path().join("photo-business-portrait.png"),
    ] {
        assert!(
            app.apply(Effect::Export {
                path,
                format: Format::Png,
                dpi: None
            })
            .is_err()
        );
    }
    assert!(jobs(&mut app).is_empty());
}

#[test]
fn one_shot_png_keeps_the_companion_current_and_reports_write_errors() {
    let dir = tempfile::tempdir().unwrap();
    let companion = dir.path().join("companion.png");
    let mut app = App::builtin(RgbaImage::new(8, 8), Some(companion.clone()));
    jobs(&mut app);
    app.settings.flip = true;
    let path = dir.path().join("once.png");
    app.apply(Effect::Export {
        path: path.clone(),
        format: Format::Png,
        dpi: None,
    })
    .unwrap();
    let (job, tag) = app.take_jobs().pop().unwrap();
    let (_, image) = encoded_export(job);
    assert!(image.width() > 0);
    app.refresh(false);
    assert!(matches!(jobs(&mut app).as_slice(), [Job::Export {path, ..}] if path == &companion));
    app.complete(Done::new(
        tag,
        std::time::Duration::ZERO,
        IoOutcome::Exported(Err(IoError {
            path,
            op: IoOp::Encode,
            cause: IoCause::Io(std::io::Error::other("disk full")),
        })),
    ));
    assert!(app.notice().unwrap().contains("disk full"));
    assert!(app.export_status().is_none());
}

#[test]
fn full_resolution_one_shot_skips_the_preview_dither() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = App::empty();
    app.settings = Settings::for_pixels(8, 8);
    app.open_image(
        temp.path().join("source.png"),
        RgbaImage::new(8, 8),
        Some(Arc::new(RgbaImage::from_pixel(
            16,
            16,
            image::Rgba([255; 4]),
        ))),
    );
    app.settings.zoom = 200;
    let before = app.grid_cache.dithered.version();
    app.write_export(temp.path().join("out.png"), Format::Png, None, false)
        .unwrap();
    let (_, output) = encoded_export(jobs(&mut app).pop().unwrap());
    assert_eq!(output.get_pixel(0, 0).0, [255; 4]);
    assert_eq!(app.grid_cache.dithered.version(), before);
}
