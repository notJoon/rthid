//! rthid previews dithering of an image in the terminal.
//!
//! The editor uses a preview capped at 1024 pixels per side. Sized-card PNG exports
//! sample the original in the worker when placement exceeds the preview resolution.
//! `grid::GridCache` places the preview inside
//! the grid and, when Dithered or a companion PNG needs it, dithers the grid
//! into palette indices. `app::App` holds `settings::Settings` and the
//! `viewport::Viewport`. `ui::draw` turns them into a frame through `cells` (cell glyphs) or `rthid_graphics`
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
//!   A directory destination uses the startup source stem, current card ID and optional DPI.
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
/// Source image, card grid and dithered indices caches.
mod grid;
mod input;
/// Easter egg Life animation for the dithered preview.
mod life;
/// Single entry caches with build versions.
mod memo;
/// Modal input and preset editing.
mod modal;
/// Physical card composition.
mod print;
mod render;
/// Editing session directories.
mod selection;
mod session;
/// Editable settings and palette presets.
mod settings;
/// Configuration storage and independent settings templates.
mod store;
#[cfg(test)]
pub(crate) mod test_support;
/// Screen layout, panels and status line.
mod ui;
mod view;
/// Preview coordinates for Fit, zoom levels and the minimap.
mod viewport;

use std::{
    fmt::Display,
    fs::File,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

use clap::{Parser, ValueEnum};
use ratatui::{crossterm::event, layout::Size};
use rthid_io::{
    image::load_with_original,
    io::{Done, IO, Outcome},
};
use rthid_term::{BufferedTerminal, SessionOptions, run_terminal_with_options, synchronized_draw};

use crate::{app::App, cells::Glyphs, ui::Renderer};

#[derive(Parser)]
#[command(
    version,
    about,
    args_conflicts_with_subcommands = true,
    disable_help_subcommand = true
)]
struct Args {
    #[command(subcommand)]
    command: Option<Command>,
    /// Source image or session directory to preview.
    image: Option<PathBuf>,
    /// Write a companion PNG to a file or existing directory. Directories use
    /// `<source>-<current-card>[-<N>dpi].png`.
    #[arg(long, value_name = "PATH")]
    preview_png: Option<PathBuf>,
    /// Save the mass study analysis sheet to an SVG file.
    #[arg(long, value_name = "PATH")]
    mass_svg: Option<PathBuf>,
    /// Size the PNG at N DPI (1 to 4800), requiring --preview-png.
    #[arg(long, value_name = "N", requires = "preview_png", value_parser = settings::parse_dpi)]
    dpi: Option<u32>,
    /// Load user presets and templates from this TOML file.
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,
    /// Glyph set for the sampled Dithered preview and minimap.
    #[arg(long, value_enum)]
    glyphs: Option<CliGlyphs>,
    /// Maximum minimap image size in terminal cells (at least 3x3, excluding the border).
    #[arg(long, value_name = "WIDTHxHEIGHT", value_parser = parse_minimap_size)]
    minimap_size: Option<Size>,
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

#[derive(clap::Subcommand)]
enum Command {
    /// Render images or saved sessions without opening the terminal editor.
    Render(RenderArgs),
}

#[derive(clap::Args)]
struct RenderArgs {
    /// Images or session directories to export.
    #[arg(required = true)]
    inputs: Vec<PathBuf>,
    /// Apply a saved settings template.
    #[arg(long, value_name = "NAME")]
    template: Option<String>,
    /// Raster output resolution in dots per inch.
    #[arg(long, value_name = "N", value_parser = settings::parse_dpi)]
    dpi: Option<u32>,
    /// Directory for the rendered files.
    #[arg(long, value_name = "DIR", default_value = ".")]
    out_dir: PathBuf,
    /// Output file format.
    #[arg(long, value_enum, default_value = "png")]
    format: Format,
    /// Load templates from this TOML file.
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,
}

/// Output formats shared by the editor and batch renderer.
#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum Format {
    /// Composite raster image.
    Png,
    /// Composite and individual ink plates.
    Zip,
    /// Mass study sheet.
    Svg,
}

// TODO: CliGlyphs mirrors cells::Glyphs to keep clap out of lower modules.
// Revisit deriving ValueEnum on the domain enum if that separation stops mattering.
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
        app.view.mass_tones = match tones {
            CliMassTones::Palette => None,
            CliMassTones::Mono => Some(rthid_dither::mass::MONO),
            CliMassTones::Warm => Some(rthid_dither::mass::WARM),
        };
    }
    if mass_invert {
        app.view.mass.invert = true;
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
        || matches!((rthid_io::atomic::destination(a), rthid_io::atomic::destination(b)), (Ok(a), Ok(b)) if a == b)
}

fn check_export_source(
    source: &Path,
    destinations: &[impl AsRef<Path>],
) -> Result<(), rthid_io::io::Cause> {
    if destinations
        .iter()
        .any(|path| same_path(source, path.as_ref()))
    {
        return Err(rthid_io::io::Cause::IsSource(source.to_owned()));
    }
    Ok(())
}

fn parse_minimap_size(value: &str) -> Result<Size, &'static str> {
    let (width, height) = value
        .split_once('x')
        .ok_or("expected WIDTHxHEIGHT, for example 24x12")?;
    let cells = |value: &str| {
        value
            .parse::<u16>()
            .ok()
            .filter(|&n| n >= 3)
            .ok_or("minimap dimensions must be whole numbers of at least 3 cells")
    };
    Ok(Size::new(cells(width)?, cells(height)?))
}

fn run() -> io::Result<()> {
    let Args {
        command,
        image: path,
        preview_png,
        mass_svg,
        dpi,
        config,
        glyphs,
        minimap_size,
        mass_tones,
        mass_invert,
        graphics,
    } = Args::parse();
    if let Some(Command::Render(args)) = command {
        return render::run(args);
    }
    let glyphs = glyphs.map(|glyphs| match glyphs {
        CliGlyphs::Sextant => Glyphs::Sextant,
        CliGlyphs::Quadrant => Glyphs::Quadrant,
    });
    let mut debug_log = std::env::var_os("RTHID_DEBUG_LOG")
        .map(|path| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
        })
        .transpose()?;
    let routed = path.as_deref().and_then(session::route);
    let png =
        preview_png.map(|png| export::Export::new(png, routed.as_deref().or(path.as_deref()), dpi));
    let png_paths = png.as_ref().map_or(&[][..], export::Export::paths);
    let protected: Vec<_> = png_paths.iter().chain(&mass_svg).collect();
    let restored = routed
        .as_deref()
        .map(|dir| {
            let started = Instant::now();
            let session = session::load(dir, &protected);
            log_timing(
                &mut debug_log.as_mut(),
                "decode",
                started.elapsed(),
                Some(dir),
            )?;
            session.map_err(|error| {
                io::Error::other(format!("Could not load {}: {error}", dir.display()))
            })
        })
        .transpose()?;
    if let Some(path) = &path {
        check_export_source(path, &protected).map_err(|cause| {
            io::Error::new(io::ErrorKind::InvalidInput, format!("export path: {cause}"))
        })?;
    }
    if let Some(svg) = &mass_svg
        && png_paths.iter().any(|png| same_path(png, svg))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "--preview-png and --mass-svg must use different paths",
        ));
    }
    let source = if let Some(path) = path.filter(|_| restored.is_none()) {
        let started = Instant::now();
        let image = load_with_original(&path);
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
    let mut app = App::with_exports(png, mass_svg, loaded);
    let term_program = std::env::var("TERM_PROGRAM").ok();
    let glyphs = glyphs.unwrap_or_else(|| Glyphs::for_terminal(term_program.as_deref()));
    if let Some((path, (image, original))) = source {
        app.open_image(path, image, original);
    }
    if let Some((path, session)) = routed.zip(restored) {
        app.open_session(path, session);
    }
    apply_mass_flags(&mut app, mass_tones, mass_invert);
    app.record_saved();
    let (events, inbox) = mpsc::channel();
    let wake = events.clone();
    let mut io = IO::with_wakeup(std::env::var_os("HOME").map(PathBuf::from), move || {
        let _ = wake.send(Wake::Io);
    })?;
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
        let mut renderer = ui::Renderer::new(
            (graphics == CliGraphics::Auto)
                .then(rthid_graphics::detect)
                .flatten(),
        );
        renderer.minimap_inner = minimap_size;
        renderer.glyphs = glyphs;
        event_loop(
            terminal,
            &mut app,
            &mut renderer,
            debug_log.as_mut(),
            config_path.as_deref(),
            &mut io,
            (inbox, terminal_input(events)?),
        )
    });
    app.finish();
    for (job, tag) in app.take_jobs() {
        io.submit(job, tag);
    }
    for done in io.finish() {
        terminal_result = terminal_result.and(log_done(&done, &mut debug_log.as_mut()));
        terminal_result = terminal_result.and(complete_on_quit(&mut app, done));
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

fn complete_on_quit(app: &mut App, done: Done) -> io::Result<()> {
    let result = match &done.outcome {
        Outcome::Saved(Err(error)) => Err(io::Error::other(error.to_string())),
        Outcome::Exported(Err(error)) if done.tag != export::COMPANION_TAG => Err(
            io::Error::other(format!("export: {}: {}", error.cause, error.path.display())),
        ),
        Outcome::Exported(_) | Outcome::Updated(_) | Outcome::Saved(_) => Ok(()),
        _ => return Ok(()),
    };
    app.complete(done);
    result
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

enum Wake {
    Io,
    Input(io::Result<Vec<event::Event>>),
}

// One requested batch at a time keeps the reader idle after a quit key.
fn terminal_input(events: mpsc::Sender<Wake>) -> io::Result<mpsc::Sender<()>> {
    let (request, requests) = mpsc::channel();
    std::thread::Builder::new()
        .name("terminal input".into())
        .spawn(move || {
            while requests.recv().is_ok() {
                let batch = (|| {
                    let mut batch = vec![event::read()?];
                    while event::poll(Duration::ZERO)? {
                        batch.push(event::read()?);
                    }
                    Ok(batch)
                })();
                if events.send(Wake::Input(batch)).is_err() {
                    break;
                }
            }
        })?;
    Ok(request)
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
    (events, input): (mpsc::Receiver<Wake>, mpsc::Sender<()>),
) -> io::Result<()> {
    let mut reading = false;
    let mut layout = ui::layout(terminal.size()?, app.document.layers().len());
    let mut redraw = true;
    while !app.quit {
        while let Some(done) = io.poll() {
            log_done(&done, &mut debug_log)?;
            redraw |= app.complete(done);
        }
        // Life generations redraw without a minimap log record each.
        let ticked = app.tick(Instant::now(), config_path);
        if redraw || ticked {
            layout = ui::layout(layout.screen, app.document.layers().len());
            let started = Instant::now();
            let rebuilt = app.sync(renderer.preview_surface(app, layout.preview));
            if rebuilt {
                log_timing(&mut debug_log, "sync", started.elapsed(), None)?;
            }
            synchronized_draw(terminal, |terminal| {
                let frame = terminal.draw(|frame| {
                    ui::draw(frame, app, &layout, renderer);
                })?;
                if redraw && let Some(log) = &mut debug_log {
                    ui::log_minimap(
                        renderer.glyphs,
                        app,
                        log,
                        &frame,
                        &app.geometry(renderer.preview_surface(app, layout.preview)),
                    )?;
                }
                Ok(())
            })?;
        }
        for (job, tag) in app.take_jobs() {
            io.submit(job, tag);
        }
        redraw = false;
        if !reading {
            input.send(()).map_err(io::Error::other)?;
            reading = true;
        }
        let wake = if let Some(deadline) = app.next_deadline() {
            match events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(wake) => wake,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(error) => return Err(io::Error::other(error)),
            }
        } else {
            events.recv().map_err(io::Error::other)?
        };
        if let Wake::Input(batch) = wake {
            reading = false;
            for event in batch? {
                if let Some(log) = &mut debug_log {
                    writeln!(log, "event {event:?}")?;
                }
                redraw |= match ui::terminal::from_event(event) {
                    Some(input::Input::Key(key)) => {
                        let geometry = app.geometry(renderer.preview_surface(app, layout.preview));
                        renderer.handle_key(app, key, &geometry)
                    }
                    Some(input::Input::Pointer(mouse)) => {
                        let geometry = app.geometry(renderer.preview_surface(app, layout.preview));
                        renderer.pointer(app, mouse, &geometry, &layout)
                    }
                    Some(input::Input::Paste(text)) => renderer.paste(app, &text),
                    Some(input::Input::Resize(width, height)) => {
                        layout = ui::layout(Size::new(width, height), app.document.layers().len());
                        app.surface_changed(renderer.preview_surface(app, layout.preview))
                    }
                    None => true,
                };
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quit_reports_an_unfinished_interactive_export() {
        use rthid_io::io::{Cause, IoError, Op};
        let mut app = App::builtin(image::RgbaImage::new(1, 1), None);
        let error = IoError {
            op: Op::Encode,
            path: "plates.zip".into(),
            cause: Cause::TimedOut,
        };
        let done = Done::new(1, Duration::ZERO, Outcome::Exported(Err(error)));
        let error = complete_on_quit(&mut app, done).unwrap_err().to_string();
        assert!(
            error.contains("plates.zip") && error.contains("did not finish"),
            "{error}"
        );
    }

    #[test]
    fn explicit_mass_flags_override_restored_state() {
        let mut app = App::builtin(image::RgbaImage::new(2, 3), None);
        app.view.mass_tones = Some(rthid_dither::mass::WARM);
        app.view.mass.invert = true;
        apply_mass_flags(&mut app, None, false);
        assert_eq!(app.view.mass_tones, Some(rthid_dither::mass::WARM));
        assert!(app.view.mass.invert);
        let args =
            Args::try_parse_from(["rthid", "--mass-tones", "palette", "--mass-invert"]).unwrap();
        app.view.mass.invert = false;
        apply_mass_flags(&mut app, args.mass_tones, args.mass_invert);
        assert_eq!(app.view.mass_tones, None);
        assert!(app.view.mass.invert);
        apply_mass_flags(&mut app, Some(CliMassTones::Mono), false);
        assert_eq!(app.view.mass_tones, Some(rthid_dither::mass::MONO));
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
                original: None,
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
    fn render_requires_inputs_and_accepts_dpi_without_preview_png() {
        assert!(Args::try_parse_from(["rthid", "render"]).is_err());
        for dpi in ["0", "4801"] {
            assert!(Args::try_parse_from(["rthid", "render", "photo.png", "--dpi", dpi]).is_err());
        }
        let args =
            Args::try_parse_from(["rthid", "render", "a.png", "b.rthid", "--dpi", "4800"]).unwrap();
        let Some(Command::Render(render)) = args.command else {
            panic!("expected render")
        };
        assert_eq!(
            render.inputs,
            [PathBuf::from("a.png"), PathBuf::from("b.rthid")]
        );
        assert_eq!(render.dpi, Some(4800));
    }

    #[test]
    fn cli_defaults_definition_and_values() {
        let args = Args::try_parse_from(["rthid"]).unwrap();
        assert_eq!(args.image, None);
        assert_eq!(args.preview_png, None);
        assert_eq!(args.mass_svg, None);
        assert_eq!(args.dpi, None);
        assert_eq!(args.config, None);
        assert!(args.glyphs.is_none());
        assert_eq!(args.minimap_size, None);
        assert_eq!(args.mass_tones, None);
        assert!(!args.mass_invert);
        assert!(matches!(args.graphics, CliGraphics::Auto));
        let args = Args::try_parse_from([
            "rthid",
            "photo.png",
            "--graphics",
            "off",
            "--glyphs",
            "quadrant",
            "--minimap-size",
            "24x12",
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
        assert!(args.command.is_none());
        assert_eq!(args.image, Some(PathBuf::from("photo.png")));
        assert_eq!(args.config, Some(PathBuf::from("presets.toml")));
        assert_eq!(args.preview_png, Some(PathBuf::from("dots.png")));
        assert_eq!(args.mass_svg, Some(PathBuf::from("mass.svg")));
        assert_eq!(args.minimap_size, Some(Size::new(24, 12)));
        for size in ["2x10", "10x2", "3", "3x65536", "3x3x3"] {
            assert!(Args::try_parse_from(["rthid", "--minimap-size", size]).is_err());
        }
        assert_eq!(args.graphics, CliGraphics::Off);
        assert_eq!(args.glyphs, Some(CliGlyphs::Quadrant));
        assert_eq!(args.mass_tones, Some(CliMassTones::Warm));
        assert!(args.mass_invert);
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
    fn directory_png_names_use_the_source_stem_card_and_optional_dpi() {
        let dir = tempfile::tempdir().unwrap();
        for (dpi, name) in [
            (None, "photo.scan-business-portrait.png"),
            (Some(600), "photo.scan-business-portrait-600dpi.png"),
        ] {
            assert_eq!(
                export::Export::new(dir.path().into(), Some(Path::new("photo.scan.tif")), dpi)
                    .paths()[1],
                dir.path().join(name)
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
        use crate::input::{PointerButton, PointerKind};
        let mut app = App::drag_fixture();
        let layout = ui::layout(Size::new(100, 24), 0);
        for (kind, column, dragging, redraw) in [
            (PointerKind::Down(PointerButton::Left), 10, false, false),
            (PointerKind::Drag(PointerButton::Left), 9, true, true),
            (PointerKind::Drag(PointerButton::Left), 9, true, false),
            (PointerKind::Moved, 9, false, true),
            (PointerKind::Moved, 10, false, false),
            (PointerKind::Up(PointerButton::Left), 10, false, false),
            (PointerKind::ScrollUp, 10, false, false),
            (PointerKind::ScrollDown, 10, false, true),
            (PointerKind::ScrollRight, 10, false, true),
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
