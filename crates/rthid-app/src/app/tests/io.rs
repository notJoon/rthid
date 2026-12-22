use super::*;

#[test]
fn confirmed_open_failure_restores_the_dialog() {
    let temp = tempfile::tempdir().unwrap();
    let missing = temp.path().join("missing.png");
    let photo = temp.path().join("photo.png");
    let mut app = App::builtin(RgbaImage::new(2, 3), None);
    app.settings.flip = true;
    app.open_dialog(temp.path().to_path_buf());
    let dialog = app.dialog();
    app.request_open(missing, Some(temp.path().to_path_buf()));
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(app.dialog(), dialog);
    assert!(matches!(app.modal, Some(Modal::OpenFile(_))));
    app.take_jobs();
    app.complete(done(
        &app,
        IoOutcome::Opened(Err(failure(rthid_io::io::Op::Decode))),
    ));
    assert!(matches!(app.modal, Some(Modal::OpenFile(_))));
    assert!(app.notice().is_some());
    app.request_open(photo, Some(temp.path().to_path_buf()));
    press(&mut app, KeyCode::Char('y'));
    app.take_jobs();
    app.complete(done(&app, opened_photo()));
    assert!(app.modal.is_none());
}

#[test]
fn completions_route_images_directories_listings_and_errors() {
    use rthid_io::{dir::Listing, io::Op};
    let listing = || Listing {
        dir: "/images".into(),
        entries: vec![],
    };
    let mut app = App::empty();
    app.settings.card = BUSINESS_CARD;
    app.set_notice("retained".into());
    assert!(!app.complete(done(&app, IoOutcome::Listed(Ok(listing())))));
    assert_eq!(app.notice(), Some("retained"));
    assert!(app.modal.is_none());
    app.request_open("/images".into(), None);
    assert!(app.complete(done(&app, IoOutcome::Opened(Ok(Opened::Dir(listing()))))));
    assert!(app.notice().is_none());
    let Some(Modal::OpenFile(picker)) = &app.modal else {
        panic!("open dialog expected")
    };
    assert_eq!(picker.dir, PathBuf::from("/images"));
    for (outcome, expected) in [
        (
            IoOutcome::Opened(Err(failure(Op::Decode))),
            "open: denied: failed.png",
        ),
        (
            IoOutcome::Listed(Err(IoError {
                op: IoOp::List,
                path: "/images".into(),
                cause: IoCause::Io(std::io::Error::other("denied")),
            })),
            "open: denied: /images",
        ),
    ] {
        if matches!(outcome, IoOutcome::Opened(_)) {
            app.request_open("failed.png".into(), None);
        }
        assert!(app.complete(done(&app, outcome)));
        assert_eq!(app.notice(), Some(expected));
        assert!(matches!(app.modal, Some(Modal::OpenFile(_))));
    }
    assert!(app.complete(done(&app, IoOutcome::Listed(Ok(listing())))));
    assert!(app.notice().is_none());
    app.request_open("photo.png".into(), None);
    assert!(app.complete(done(&app, opened_photo())));
    assert!(app.modal.is_none());
    assert!(app.notice().is_none());
    assert_eq!(app.source_path(), Some(std::path::Path::new("photo.png")));
    assert_eq!(app.grid_size(), (250, 450));
}

#[test]
fn results_for_a_closed_dialog_leave_a_reopened_dialog_alone() {
    use rthid_io::dir::Listing;
    let reply = |tag, outcome| Done::new(tag, std::time::Duration::ZERO, outcome);
    let listing = |dir: &str| Listing {
        dir: dir.into(),
        entries: vec![Entry {
            file_name: "a.png".into(),
            name: "a.png".into(),
            dir: false,
        }],
    };
    let mut app = App::empty();
    press(&mut app, KeyCode::Char('o'));
    app.apply(Effect::ListDir("/first".into())).unwrap();
    app.apply(Effect::Open("a.png".into(), "/first".into()))
        .unwrap();
    let tags: Vec<u64> = app.take_jobs().into_iter().map(|(_, tag)| tag).collect();
    let [_, listed, opened] = tags[..] else {
        panic!("list, list and open expected")
    };
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('o'));
    let before = app.dialog();
    assert!(before.is_some_and(|generation| generation != listed));
    assert!(!app.complete(reply(listed, IoOutcome::Listed(Ok(listing("/first"))))));
    assert!(app.complete(reply(
        opened,
        IoOutcome::Opened(Ok(Opened::Image {
            original: None,
            path: "/first/a.png".into(),
            image: RgbaImage::new(2, 3),
        })),
    )));
    assert!(app.sessions.open_request.is_none());
    assert_eq!(
        app.source_path(),
        Some(std::path::Path::new("/first/a.png"))
    );
    assert_eq!(app.dialog(), before);
    let Some(Modal::OpenFile(picker)) = &app.modal else {
        panic!("open dialog expected")
    };
    assert_eq!(picker.dir, PathBuf::from("."));
    assert!(picker.entries.is_empty());
}

#[test]
fn open_dialog_requests_listing_and_retains_failed_open() {
    for source in [None, Some(PathBuf::from("/images/photo.png"))] {
        let mut app = App::empty();
        app.source = source.clone().map(|p| LoadedSource::from_image(p, None));
        press(&mut app, KeyCode::Char('o'));
        let dir = if source.is_some() { "/images" } else { "." };
        assert!(
            matches!(jobs(&mut app).as_slice(), [Job::List(path)] if path == &PathBuf::from(dir))
        );
        app.set_listing(
            PathBuf::from(dir),
            vec![Entry {
                file_name: "bad.png".into(),
                name: "bad.png".into(),
                dir: false,
            }],
        );
        press(&mut app, KeyCode::Enter);
        assert!(
            matches!(jobs(&mut app).as_slice(), [Job::Open { path, dir: Some(base), protect }]
                if protect.is_empty() && path == &PathBuf::from("bad.png") && base == &PathBuf::from(dir))
        );
        app.complete(done(
            &app,
            IoOutcome::Opened(Err(failure(rthid_io::io::Op::Decode))),
        ));
        assert!(matches!(app.modal, Some(Modal::OpenFile(_))));
        assert!(app.notice().unwrap().starts_with("open:"));
        assert_eq!(app.paste("'/tmp/My Photo.png'"), Paste::Replaced);
        assert!(jobs(&mut app).is_empty());
        let Some(Modal::OpenFile(picker)) = &app.modal else {
            panic!("open dialog expected")
        };
        assert_eq!(picker.input.as_str(), "/tmp/My Photo.png");
        assert!(picker.typed);
        assert_eq!(app.paste(" suffix"), Paste::Insert);
        app.set_pasted_text("/tmp/My Photo.png suffix".into());
        assert_eq!(app.text_field().unwrap().value, "/tmp/My Photo.png suffix");
        for path in ["/typed.png", "relative.png"] {
            app.handle_paste(path);
            press(&mut app, KeyCode::Enter);
            assert!(
                matches!(jobs(&mut app).as_slice(), [Job::Open { path: entered, dir: Some(base), protect }]
                    if protect.is_empty() && entered == &PathBuf::from(path) && base == &PathBuf::from(dir))
            );
        }
    }
}

#[test]
fn directory_completion_opens_modal_and_ends_drag() {
    let mut app = App::drag_fixture();
    let area = preview_area();
    for (kind, column) in [
        (PointerKind::Down(PointerButton::Left), 10),
        (PointerKind::Drag(PointerButton::Left), 9),
    ] {
        app.mouse_at(kind, column, area.y + 1, &app.geometry(area.into()));
    }
    assert!(app.dragging());
    assert!(app.modal.is_none());
    let temp = tempfile::tempdir().unwrap();
    app.request_open(temp.path().to_path_buf(), None);
    assert!(!matches!(app.modal, Some(Modal::Confirm { .. })));
    let outcome = IoOutcome::Opened(Ok(Opened::Dir(rthid_io::dir::Listing {
        dir: "/images".into(),
        entries: vec![],
    })));
    assert!(app.complete(done(&app, outcome)));
    assert!(matches!(app.modal, Some(Modal::OpenFile(_))));
    assert!(!app.dragging());
}

#[test]
fn open_file_routes_typed_text_then_returns_to_selection() {
    let mut app = App::empty();
    app.modal = Some(crate::test_util::listed_open_file());
    app.set_text("~/raw path.png".into());
    let mut release = key(KeyCode::Down);
    release.kind = KeyKind::Release;
    app.handle_key(release, &app.geometry(preview_area().into()));
    assert!(matches!(app.modal.as_ref().unwrap(),Modal::OpenFile(p) if p.typed));
    press(&mut app, KeyCode::Enter);
    assert!(
        matches!(app.take_jobs().as_slice(),[(rthid_io::io::Job::Open{path,dir:Some(dir),..},_)] if path == std::path::Path::new("~/raw path.png") && dir == std::path::Path::new("/images"))
    );
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert!(
        matches!(app.take_jobs().as_slice(),[(rthid_io::io::Job::Open{path,..},_)] if path == std::path::Path::new("photo.png"))
    );
}

#[test]
fn open_file_routes_selected_directories_and_files() {
    let mut app = App::empty();
    app.modal = Some(crate::test_util::listed_open_file());
    press(&mut app, KeyCode::Enter);
    assert!(
        matches!(app.take_jobs().as_slice(),[(rthid_io::io::Job::List(path),_)] if path == std::path::Path::new("/images/album"))
    );
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert!(
        matches!(app.take_jobs().as_slice(),[(rthid_io::io::Job::Open{path,dir:Some(dir),..},_)] if path == std::path::Path::new("photo.png") && dir == std::path::Path::new("/images"))
    );
}
