//! rthid previews dithering of an image in the terminal.
//!
//! The source is loaded and shrunk once. `grid::GridCache` places it inside
//! the grid and, when Dithered or a companion PNG needs it, dithers the grid
//! into palette indices. `app::App` holds `settings::Settings` and the
//! `viewport::Viewport`. `ui::draw` turns them into a frame through `cells` (cell glyphs) or `graphics`
//! (terminal images), and the exporters write companion PNG and SVG files.
//!
//! Glossary:
//! - Grid: the composed card image. Its pixels are also called dots.
//! - Cell: one terminal character position.
//! - Half block: the `▀` glyph whose fg and bg colors show two stacked dots in one cell.
//! - Sextant and Quadrant: glyph sets for the sampled Dithered preview and minimap that split a
//!   cell into 2x3 or 2x2 subcells painted in the cell fg or bg color.
//! - Fit: the whole grid fitted to the preview.
//! - Zoom levels: Fit, 25%, 33%, 50%, 100%, 200%, 300% and 400%.
//! - 1:1: 100 percent, one dot per half cell.
//! - Minimap: a fitted inset when the image overflows, dimmed outside the visible region.
//! - Approximate: some sampled cell used more than two palette colors, so
//!   the extra samples took the nearer kept color.
//! - Companion PNG: the optional `--preview-png` file, rewritten after each new dither.
//! - Mass SVG: the optional `--mass-svg` analysis sheet, rewritten after each mass build.

/// Interactive state and input handling.
mod app;
/// Source pixel brush controls and strokes.
mod brush;
/// Cell rendering for Fit, zoom levels and the minimap.
mod cells;
/// Source exposure layers and document history.
mod document;
/// Companion PNG and mass-study SVG writers and their status.
mod export;
/// Terminal image detection, placement and cleanup (Kitty, iTerm2, Sixel) for Original at Fit.
mod graphics;
/// Source image, card grid and dithered indices caches.
mod grid;
/// Single entry caches with build versions.
mod memo;
/// Modal input and preset editing.
mod modal;
/// Physical card composition.
mod print;
/// Editing session directories.
mod session;
/// Editable settings and palette presets.
mod settings;
/// Configuration storage and independent settings templates.
mod store;
/// Screen layout, panels and status line.
mod ui;
/// Preview coordinates for Fit, zoom levels and the minimap.
mod viewport;

use std::{
    fmt::Display,
    fs::File,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use clap::{Parser, ValueEnum};
use ratatui::crossterm::event::{self, Event};
use rthid_io::{
    image::{check_not_source, load_image},
    io::{Done, IO, Outcome},
};
use rthid_term::{BufferedTerminal, SessionOptions, run_terminal_with_options, synchronized_draw};

use crate::{app::App, cells::Glyphs, graphics::Mode as Graphics, ui::Renderer};

#[derive(Parser)]
#[command(version, about)]
struct Args {
    /// Source image or session directory to preview.
    image: Option<PathBuf>,
    /// Save the dithered preview to a PNG file.
    #[arg(long, value_name = "PATH")]
    preview_png: Option<PathBuf>,
    /// Save the mass study analysis sheet to an SVG file.
    #[arg(long, value_name = "PATH")]
    mass_svg: Option<PathBuf>,
    /// Size the PNG at N DPI (1 to 4800), requiring --preview-png.
    #[arg(long, value_name = "N", requires = "preview_png", value_parser = clap::value_parser!(u32).range(1..=4800))]
    dpi: Option<u32>,
    /// Load user presets and templates from this TOML file.
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,
    /// Glyph set for the sampled Dithered preview and minimap.
    #[arg(long, value_enum)]
    glyphs: Option<CliGlyphs>,
    /// Tone colors for the mass study layer, from the dither palette or a fixed set.
    #[arg(long, value_enum)]
    mass_tones: Option<CliMassTones>,
    /// Treat light pixels as ink in the mass study, for light subjects on dark backgrounds.
    /// With `--mass-tones palette` the darkest palette color becomes the background; fixed tone sets keep their order.
    #[arg(long)]
    mass_invert: bool,
    /// Detect terminal graphics or use glyph rendering.
    #[arg(long, value_enum, default_value = "auto")]
    graphics: CliGraphics,
}

// TODO: These enums mirror cells::Glyphs and graphics::Mode to keep clap out of lower modules.
// Revisit deriving ValueEnum on domain enums if that separation stops mattering.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum CliGlyphs {
    Sextant,
    Quadrant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum CliMassTones {
    Palette,
    Mono,
    Warm,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum CliGraphics {
    Auto,
    Off,
}

// Writes one timing line in milliseconds, followed by the path when there is one.
fn log_timing(
    debug_log: &mut Option<&mut File>,
    op: impl Display,
    elapsed: Duration,
    path: Option<&Path>,
) -> io::Result<()> {
    if let Some(log) = debug_log {
        let ms = elapsed.as_millis();
        match path {
            Some(path) => writeln!(log, "[timing] {op} {ms} {}", path.display())?,
            None => writeln!(log, "[timing] {op} {ms}")?,
        }
    }
    Ok(())
}

fn log_done(done: &Done, debug_log: &mut Option<&mut File>) -> io::Result<()> {
    log_timing(debug_log, done.op(), done.elapsed, Some(done.path()))
}

fn apply_mass_flags(app: &mut App, mass_tones: Option<CliMassTones>, mass_invert: bool) {
    if let Some(tones) = mass_tones {
        app.mass_tones = match tones {
            CliMassTones::Palette => None,
            CliMassTones::Mono => Some(rthid_dither::mass::MONO),
            CliMassTones::Warm => Some(rthid_dither::mass::WARM),
        };
    }
    if mass_invert {
        app.mass.invert = true;
    }
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (std::path::absolute(a), std::path::absolute(b)),
            (Ok(a), Ok(b)) if a == b
        )
        || matches!((resolve(a), resolve(b)), (Some(a), Some(b)) if a == b)
}

// Canonical path, or canonical parent plus file name when the file does not exist yet.
fn resolve(path: &Path) -> Option<PathBuf> {
    path.canonicalize().ok().or_else(|| {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        Some(parent.canonicalize().ok()?.join(path.file_name()?))
    })
}

fn run() -> io::Result<()> {
    let Args {
        image: path,
        preview_png,
        mass_svg,
        dpi,
        config,
        glyphs,
        mass_tones,
        mass_invert,
        graphics,
    } = Args::parse();
    let glyphs = glyphs.map(|glyphs| match glyphs {
        CliGlyphs::Sextant => Glyphs::Sextant,
        CliGlyphs::Quadrant => Glyphs::Quadrant,
    });
    let graphics = match graphics {
        CliGraphics::Auto => Graphics::Auto,
        CliGraphics::Off => Graphics::Off,
    };
    if let Some(path) = &path {
        let protected: Vec<&Path> = preview_png
            .iter()
            .chain(&mass_svg)
            .map(PathBuf::as_path)
            .collect();
        check_not_source(path, &protected).map_err(|cause| {
            io::Error::new(io::ErrorKind::InvalidInput, format!("export path: {cause}"))
        })?;
    }
    if let (Some(png), Some(svg)) = (&preview_png, &mass_svg)
        && same_path(png, svg)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "--preview-png and --mass-svg must use different paths",
        ));
    }
    let mut debug_log = std::env::var_os("RTHID_DEBUG_LOG")
        .map(|path| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
        })
        .transpose()?;
    let mut restored = None;
    let source = if let Some(path) = path {
        let path = session::containing(&path).unwrap_or(path);
        let started = Instant::now();
        let image = if path.is_dir() && path.extension().is_some_and(|ext| ext == "rthid") {
            session::read(&path)
                .and_then(|session| {
                    let protected: Vec<_> = preview_png.iter().chain(&mass_svg).collect();
                    session::check_exports(&path, &protected)?;
                    for source in [&session.source_path, &path.join("manifest.toml")] {
                        check_not_source(source, &protected)
                            .map_err(|cause| io::Error::other(cause.to_string()))?;
                    }
                    let image = session.source.clone();
                    restored = Some((path.clone(), session));
                    Ok(image)
                })
                .map_err(image::ImageError::IoError)
        } else {
            load_image(&path)
        };
        log_timing(
            &mut debug_log.as_mut(),
            "decode",
            started.elapsed(),
            Some(&path),
        )?;
        let image = image.unwrap_or_else(|error| {
            eprintln!("Could not load {}: {error}", path.display());
            std::process::exit(1);
        });
        Some((path, image))
    } else {
        None
    };
    let config_path = store::config_path(config);
    let loaded = store::load_or_builtin(config_path.as_deref());
    let mut app = App::new(
        if restored.is_some() { None } else { source },
        preview_png.clone(),
        mass_svg.clone(),
        dpi,
        loaded,
    );
    let term_program = std::env::var("TERM_PROGRAM").ok();
    app.glyphs = glyphs.unwrap_or_else(|| Glyphs::for_terminal(term_program.as_deref()));
    if let Some((path, session)) = restored {
        app.open_session(path, session);
    }
    apply_mass_flags(&mut app, mass_tones, mass_invert);
    app.record_saved();
    let mut io = IO::new(std::env::var_os("HOME").map(PathBuf::from))?;
    let worker_panic = Arc::new(Mutex::new(None::<String>));
    #[allow(clippy::needless_update, reason = "Keep future input modes disabled.")]
    let options = SessionOptions {
        mouse_capture: true,
        bracketed_paste: true,
        ..SessionOptions::default()
    };
    let mut terminal_result = run_terminal_with_options(options, |terminal| {
        let panic_log = debug_log.as_ref().map(File::try_clone).transpose()?;
        let worker_panic = Arc::clone(&worker_panic);
        let previous = std::panic::take_hook();
        // The hook must record the message because IO::poll drops superseded results.
        std::panic::set_hook(Box::new(move |info| {
            if std::thread::current().name() == Some(rthid_io::io::WORKER_NAME) {
                let message = rthid_io::io::panic_message(info.payload());
                *worker_panic.lock().unwrap() = Some(message.lines().next().unwrap_or("").into());
                if let Some(mut log) = panic_log.as_ref() {
                    let _ = writeln!(log, "IO worker panic: {info}");
                }
            } else {
                previous(info);
            }
        }));
        // Detection queries stdout directly, before any frame output is buffered.
        let mut renderer = ui::Renderer::new(graphics::detect(graphics, term_program.as_deref()));
        app.set_cell_aspect(renderer.cell_aspect());
        event_loop(
            terminal,
            &mut app,
            &mut renderer,
            debug_log.as_mut(),
            config_path.as_deref(),
            &mut io,
        )
    });
    app.finish();
    for (job, tag) in app.take_jobs() {
        io.submit(job, tag);
    }
    for done in io.finish() {
        terminal_result = terminal_result.and(log_done(&done, &mut debug_log.as_mut()));
        if let Outcome::Saved(Err(error)) = &done.outcome {
            terminal_result = terminal_result.and(Err(io::Error::other(error.to_string())));
        }
        if matches!(
            done.outcome,
            Outcome::Exported(_) | Outcome::Updated(_) | Outcome::Saved(_)
        ) {
            app.complete(done);
        }
    }
    // Edits whose background save did not finish are saved here.
    terminal_result = terminal_result.and(save_on_quit(
        config_path.as_deref(),
        &app.library.unsaved(),
        &mut debug_log.as_mut(),
    ));
    if debug_log.is_none()
        && let Some(message) = worker_panic.lock().unwrap().as_ref()
    {
        eprintln!("IO worker panicked: {message}");
    }
    terminal_result.and(app.export_result())
}

fn save_on_quit(
    path: Option<&Path>,
    pending: &[store::Change],
    debug_log: &mut Option<&mut File>,
) -> io::Result<()> {
    if !pending.is_empty()
        && let Some(path) = path
    {
        let started = Instant::now();
        let result = store::save(path, Duration::from_secs(1), pending);
        log_timing(debug_log, "save", started.elapsed(), Some(path))?;
        result?;
    }
    Ok(())
}

// Syncs and draws when something changed, then waits for input and applies
// every queued event before the next draw. Runs until the app requests quit.
fn event_loop(
    terminal: &mut BufferedTerminal,
    app: &mut App,
    renderer: &mut Renderer,
    mut debug_log: Option<&mut File>,
    config_path: Option<&Path>,
    io: &mut IO,
) -> io::Result<()> {
    let mut layout = ui::layout(terminal.size()?, app.document.layers().len());
    let mut redraw = true;
    while !app.quit {
        while let Some(done) = io.poll() {
            log_done(&done, &mut debug_log)?;
            redraw |= app.complete(done);
        }
        if redraw {
            layout = ui::layout(layout.screen, app.document.layers().len());
            let started = Instant::now();
            let rebuilt = app.sync(layout.preview);
            if rebuilt {
                log_timing(&mut debug_log, "sync", started.elapsed(), None)?;
            }
            synchronized_draw(terminal, |terminal| {
                let frame = terminal.draw(|frame| {
                    ui::draw(frame, app, &layout, renderer);
                })?;
                if let Some(log) = &mut debug_log {
                    ui::log_minimap(app, log, &frame, &app.geometry(layout.preview))?;
                }
                Ok(())
            })?;
        }
        for (job, tag) in app.take_jobs() {
            io.submit(job, tag);
        }
        redraw = false;
        // TODO: The 30 ms tick only polls for worker results. Have the worker wake the event loop
        //       when a job finishes instead.
        let timeout = [
            app.library
                .retry_at()
                .map(|deadline| deadline.saturating_duration_since(Instant::now())),
            io.busy().then_some(Duration::from_millis(30)),
        ]
        .into_iter()
        .flatten()
        .min();
        if timeout.map_or(Ok(true), event::poll)? {
            // Drain queued input so held-down repeats cost one re-dither, not one each.
            loop {
                let event = event::read()?;
                if let Some(log) = &mut debug_log {
                    writeln!(log, "event {event:?}")?;
                }
                match &event {
                    Event::Key(key) => app.handle_key(*key, &app.geometry(layout.preview)),
                    Event::Mouse(mouse) => {
                        redraw |=
                            app.handle_mouse(*mouse, &app.geometry(layout.preview), layout.screen);
                    }
                    Event::Paste(text) => app.handle_paste(text),
                    Event::Resize(width, height) => {
                        app.end_layer_drag();
                        app.end_stroke();
                        layout = ui::layout(
                            ratatui::layout::Size::new(*width, *height),
                            app.document.layers().len(),
                        );
                        app.clamp_viewport(layout.preview);
                    }
                    _ => {}
                }
                redraw |= !matches!(event, Event::Mouse(_));
                if !event::poll(Duration::ZERO)? {
                    break;
                }
            }
        }
        // Quitting saves synchronously instead, so no job is left behind.
        if !app.quit
            && let Some(path) = config_path
        {
            app.queue_save(path, Instant::now());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn explicit_mass_flags_override_restored_state() {
        let mut app = App::builtin(image::RgbaImage::new(2, 3), None);
        app.mass_tones = Some(rthid_dither::mass::WARM);
        app.mass.invert = true;
        apply_mass_flags(&mut app, None, false);
        assert_eq!(app.mass_tones, Some(rthid_dither::mass::WARM));
        assert!(app.mass.invert);
        let args =
            Args::try_parse_from(["rthid", "--mass-tones", "palette", "--mass-invert"]).unwrap();
        app.mass.invert = false;
        apply_mass_flags(&mut app, args.mass_tones, args.mass_invert);
        assert_eq!(app.mass_tones, None);
        assert!(app.mass.invert);
        apply_mass_flags(&mut app, Some(CliMassTones::Mono), false);
        assert_eq!(app.mass_tones, Some(rthid_dither::mass::MONO));
    }

    #[test]
    fn quit_retries_pending_changes_and_returns_save_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let changes = vec![store::Change::UpsertTemplate(settings::Template::capture(
            "Pending".into(),
            &settings::Settings::default(),
        ))];
        std::fs::write(&path, "version = [").unwrap();
        assert!(store::save(&path, Duration::from_millis(50), &changes).is_err());
        assert!(save_on_quit(Some(&path), &changes, &mut None).is_err());
        std::fs::write(&path, "version = 1").unwrap();
        save_on_quit(Some(&path), &changes, &mut None).unwrap();
        assert!(store::load(&path).templates.find("Pending").is_some());
    }

    #[test]
    fn completion_timings_include_operation_duration_and_path() {
        use rthid_io::{
            dir::Listing,
            io::{Opened, Updated},
        };
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("debug.log");
        let mut log = File::create(&log_path).unwrap();
        let path = PathBuf::from("photo.png");
        for outcome in [
            Outcome::Listed(Ok(Listing {
                dir: path.clone(),
                entries: vec![],
            })),
            Outcome::Opened(Ok(Opened::Image {
                path: path.clone(),
                image: image::RgbaImage::new(1, 1),
            })),
            Outcome::Exported(Ok(path.clone())),
            Outcome::Updated(Ok(Updated {
                path,
                text: String::new(),
            })),
        ] {
            log_done(
                &Done::new(0, Duration::from_millis(7), outcome),
                &mut Some(&mut log),
            )
            .unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(log_path).unwrap(),
            "[timing] list 7 photo.png\n[timing] decode 7 photo.png\n[timing] encode 7 photo.png\n[timing] save 7 photo.png\n"
        );
    }

    #[test]
    fn cli_defaults_definition_and_values() {
        Args::command().debug_assert();
        let args = Args::try_parse_from(["rthid"]).unwrap();
        assert_eq!(args.image, None);
        assert_eq!(args.preview_png, None);
        assert_eq!(args.mass_svg, None);
        assert_eq!(args.dpi, None);
        assert_eq!(args.config, None);
        assert!(args.glyphs.is_none());
        assert_eq!(args.mass_tones, None);
        assert!(!args.mass_invert);
        assert!(matches!(args.graphics, CliGraphics::Auto));
        for (value, expected) in [("auto", CliGraphics::Auto), ("off", CliGraphics::Off)] {
            let args = Args::try_parse_from(["rthid", "--graphics", value]).unwrap();
            assert_eq!(args.graphics, expected);
        }
        for (value, expected) in [
            ("sextant", CliGlyphs::Sextant),
            ("quadrant", CliGlyphs::Quadrant),
        ] {
            let args = Args::try_parse_from(["rthid", "--glyphs", value]).unwrap();
            assert_eq!(args.glyphs, Some(expected));
        }
        let args = Args::try_parse_from([
            "rthid",
            "photo.png",
            "--graphics",
            "off",
            "--glyphs",
            "quadrant",
            "--mass-tones",
            "warm",
            "--mass-invert",
            "--preview-png",
            "dots.png",
            "--mass-svg",
            "mass.svg",
            "--config",
            "presets.toml",
        ])
        .unwrap();
        assert_eq!(args.image, Some(PathBuf::from("photo.png")));
        assert_eq!(args.config, Some(PathBuf::from("presets.toml")));
        assert_eq!(args.preview_png, Some(PathBuf::from("dots.png")));
        assert_eq!(args.mass_svg, Some(PathBuf::from("mass.svg")));
        assert_eq!(args.graphics, CliGraphics::Off);
        assert_eq!(args.glyphs, Some(CliGlyphs::Quadrant));
        assert_eq!(args.mass_tones, Some(CliMassTones::Warm));
        assert!(args.mass_invert);
        for args in [
            ["--graphics", "kitty"],
            ["--glyphs", "unknown"],
            ["--mass-tones", "unknown"],
            ["--preview-png", ""],
            ["--mass-svg", ""],
            ["--config", ""],
            ["a", "b"],
        ] {
            assert!(
                Args::try_parse_from(std::iter::once("rthid").chain(args)).is_err(),
                "{args:?}"
            );
        }
    }

    #[test]
    fn cli_validates_dpi_range() {
        for dpi in ["1", "600", "4800"] {
            assert_eq!(
                Args::try_parse_from(["rthid", "--preview-png", "out.png", "--dpi", dpi])
                    .unwrap()
                    .dpi,
                Some(dpi.parse().unwrap())
            );
        }
        assert!(Args::try_parse_from(["rthid", "--dpi", "600"]).is_err());
        for dpi in ["0", "4801", "-1", "1.5", "abc", "4294967296"] {
            assert!(
                Args::try_parse_from(["rthid", "--preview-png", "out.png", "--dpi", dpi]).is_err()
            );
        }
    }

    #[test]
    fn export_paths_reject_equal_and_existing_aliases() {
        assert!(same_path(Path::new("out.svg"), Path::new("out.svg")));
        assert!(same_path(Path::new("out.dat"), Path::new("./out.dat")));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.svg");
        std::fs::write(&path, []).unwrap();
        assert!(same_path(&path, &dir.path().join(".").join("out.svg")));
        assert!(!same_path(&path, &dir.path().join("preview.png")));
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let missing = dir.path().join("missing.dat");
        assert!(same_path(&missing, &dir.path().join("sub/../missing.dat")));
        assert!(!same_path(&missing, &dir.path().join("sub/missing.dat")));
    }

    #[test]
    fn pointer_motion_after_drag_requests_redraw() {
        use ratatui::crossterm::event::{MouseButton, MouseEventKind};
        let mut app = App::drag_fixture();
        let layout = ui::layout(ratatui::layout::Size::new(100, 24), 0);
        for (kind, column, dragging, redraw) in [
            (MouseEventKind::Down(MouseButton::Left), 10, false, false),
            (MouseEventKind::Drag(MouseButton::Left), 9, true, true),
            (MouseEventKind::Drag(MouseButton::Left), 9, true, false),
            (MouseEventKind::Moved, 9, false, true),
            (MouseEventKind::Moved, 10, false, false),
            (MouseEventKind::Up(MouseButton::Left), 10, false, false),
            (MouseEventKind::ScrollUp, 10, false, false),
            (MouseEventKind::ScrollDown, 10, false, true),
            (MouseEventKind::ScrollRight, 10, false, true),
        ] {
            let changed = app.mouse_at(
                kind,
                column,
                layout.preview.y + 1,
                &app.geometry(layout.preview),
                layout.screen,
            );
            assert_eq!(app.dragging(), dragging);
            assert_eq!(changed, redraw);
        }
    }
}
