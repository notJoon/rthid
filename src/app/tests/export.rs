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
    app.view = View::Mass;
    app.refresh(false);
    assert!(jobs(&mut app).is_empty());
    let before = versions(&app);
    let mass_version = app.grid_cache.mass_version();
    app.settings.dot = 40;
    app.refresh(false);
    assert_eq!(versions(&app), before);
    assert_eq!(app.grid_cache.mass_version(), mass_version);
    assert_eq!(app.view, View::Mass);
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
    app.mass.sigma = -1.0;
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
    app.mass = MassOptions::default();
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
    let Job::Export { path, write } = job else {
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
    app.view = View::Dithered;
    app.refresh(false);
    let settings = app.settings.clone();
    let before = versions(&app);
    app.viewport.zoom = Zoom::In(2);
    app.viewport.x = 1;
    app.viewport.hide_minimap = true;
    app.last_drag = Some(Drag {
        point: (3, 4),
        origin: (1, 0),
        moved: true,
        minimap: false,
    });
    let path = PathBuf::from("replacement.png");
    app.open_image(path.clone(), RgbaImage::new(3, 5), None);
    assert_eq!(app.source_path(), Some(path.as_path()));
    assert_eq!(app.viewport.zoom, Zoom::Fit);
    assert_eq!((app.viewport.x, app.viewport.y), (0, 0));
    assert!(!app.viewport.hide_minimap);
    assert!(app.last_drag.is_none() && app.view == View::Original);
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
