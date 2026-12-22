//! Synchronous batch exports from images and saved sessions.

use crate::{Format, export, grid, print::Placement, session, settings::Template, store};
use rthid_dither::mass;
use rthid_io::{
    atomic,
    image::{load_image, load_with_original},
};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

/// Inputs and destinations for a batch export.
pub struct RenderArgs {
    /// Images or session directories to read.
    pub inputs: Vec<PathBuf>,
    /// Saved settings to apply.
    pub template: Option<String>,
    /// Optional raster resolution.
    pub dpi: Option<u32>,
    /// Directory for completed exports.
    pub out_dir: PathBuf,
    /// File format for every output.
    pub format: Format,
    /// Optional settings file.
    pub config: Option<PathBuf>,
}

/// Writes each successful output and reports failures after processing every input.
pub fn run(args: RenderArgs) -> io::Result<()> {
    let config = store::config_path(args.config.clone());
    let template = args
        .template
        .as_deref()
        .map(|name| load_template(config.as_deref(), name))
        .transpose()?;
    fs::create_dir_all(&args.out_dir)?;
    let mut protected: HashSet<_> = args
        .inputs
        .iter()
        .filter(|input| !input.is_dir())
        .chain(config.iter())
        .filter_map(|path| atomic::destination(path).ok())
        .collect();
    let sessions: Vec<_> = args
        .inputs
        .iter()
        .map(|input| {
            let Some(dir) = session::route(input) else {
                return Ok(None);
            };
            protected.insert(atomic::destination(&dir)?);
            protect_original(&mut protected, session::external_original(&dir)?.as_deref());
            Ok(Some(dir))
        })
        .collect();
    let mut outputs = HashSet::new();
    let mut failures = 0;
    for (input, dir) in args.inputs.iter().zip(sessions) {
        let result = dir.and_then(|dir| {
            render_one(
                &args,
                input,
                dir.as_deref(),
                template.as_ref(),
                &mut protected,
                &mut outputs,
            )
        });
        match result {
            Ok(path) => println!("{}", path.display()),
            Err(error) => {
                eprintln!("{}: {error}", input.display());
                failures += 1;
            }
        }
    }
    if failures > 0 {
        return Err(io::Error::other(format!("{failures} input(s) failed")));
    }
    Ok(())
}

fn load_template(config: Option<&Path>, name: &str) -> io::Result<Template> {
    let loaded = store::load_or_builtin(config);
    if let Some(template) = loaded
        .templates
        .iter()
        .find(|template| template.name == name)
    {
        return Ok(template.clone());
    }
    if let Some(reason) = loaded.save_blocked {
        let path = config.map_or_else(|| "config".into(), |path| path.display().to_string());
        return Err(io::Error::other(format!("{path}: {reason}")));
    }
    let names: Vec<_> = loaded.templates.iter().map(|t| t.name.as_str()).collect();
    let available = if names.is_empty() {
        "none".into()
    } else {
        names.join(", ")
    };
    let mut message = format!("unknown template '{name}' (available templates: {available})");
    for warning in loaded.warnings {
        message.push_str(&format!("\nconfig: {warning}"));
    }
    Err(io::Error::other(message))
}

fn protect_original(protected: &mut HashSet<PathBuf>, original: Option<&Path>) {
    if let Some(original) = original
        && let Ok(path) = atomic::destination(original)
    {
        protected.insert(path);
    }
}

fn render_one(
    args: &RenderArgs,
    input: &Path,
    dir: Option<&Path>,
    template: Option<&Template>,
    protected: &mut HashSet<PathBuf>,
    outputs: &mut HashSet<PathBuf>,
) -> io::Result<PathBuf> {
    let session = dir.map(session::read).transpose()?;
    protect_original(
        protected,
        session.as_ref().and_then(|s| s.original_path.as_deref()),
    );
    let base = session
        .as_ref()
        .map(|s| s.settings.clone())
        .unwrap_or_default();
    let settings = match template {
        Some(template) => template.apply(&base).map_err(io::Error::other)?,
        None => base,
    };
    let path = args.out_dir.join(args.format.filename(
        Some(dir.unwrap_or(input)),
        settings.card,
        args.dpi,
    ));
    let destination = atomic::destination(&path)?;
    if destination.ancestors().any(|p| protected.contains(p)) {
        return Err(io::Error::other(format!(
            "export would overwrite an input: {}",
            path.display()
        )));
    }
    if outputs.contains(&destination) {
        return Err(io::Error::other(format!(
            "multiple inputs have the same output: {}",
            path.display()
        )));
    }
    let (preview, original) = match &session {
        Some(session) => (session.source.clone(), None),
        None if args.format == Format::Svg || settings.card.size_mm.is_none() => {
            (load_image(input).map_err(io::Error::other)?.into(), None)
        }
        None => {
            let (preview, original) = load_with_original(input).map_err(io::Error::other)?;
            (preview.into(), original)
        }
    };
    let dimensions = preview.dimensions();
    let placement = Placement::new(dimensions, &settings).map_err(io::Error::other)?;
    let maps: Vec<_> = session
        .iter()
        .flat_map(|s| s.document.visible_exposures().cloned())
        .collect();
    atomic::replace(&destination, |file| {
        if args.format == Format::Svg {
            write_svg(
                file,
                &preview,
                placement,
                &maps,
                &settings,
                session.as_ref(),
            )
        } else {
            write_raster(
                file,
                args,
                &path,
                &preview,
                original,
                placement,
                &maps,
                &settings,
                session.as_ref(),
            )
        }
    })?;
    outputs.insert(destination);
    Ok(path)
}

fn write_svg(
    file: &mut fs::File,
    preview: &image::RgbaImage,
    placement: Placement,
    maps: &[crate::document::ExposureMap],
    settings: &crate::settings::Settings,
    session: Option<&session::Session>,
) -> io::Result<()> {
    let mass = session.map(|s| s.view.mass.clone()).unwrap_or_default();
    let grid = grid::placed_grid(preview, placement, maps);
    let study = mass::mass_study(
        grid.as_raw(),
        grid.width() as usize,
        grid.height() as usize,
        &mass,
    )
    .map_err(io::Error::other)?;
    let tones = session
        .and_then(|s| s.view.mass_tones)
        .unwrap_or_else(|| mass::tones_from_palette(settings.palette.colors(), &mass));
    let rings = study.rounded_rings();
    export::write_mass(file, &grid, &study, &rings, tones.map(|t| t.rgb), &mass)
}

#[allow(clippy::too_many_arguments)]
fn write_raster(
    file: &mut fs::File,
    args: &RenderArgs,
    path: &Path,
    preview: &image::RgbaImage,
    original: Option<std::sync::Arc<image::RgbaImage>>,
    placement: Placement,
    maps: &[crate::document::ExposureMap],
    settings: &crate::settings::Settings,
    session: Option<&session::Session>,
) -> io::Result<()> {
    let dimensions = preview.dimensions();
    let size = export::output_size(settings, dimensions, placement, args.dpi)?;
    let original = if export::uses_original(settings, placement, dimensions) {
        original.or_else(|| session?.recover_original())
    } else {
        None
    };
    let source = original.as_deref().unwrap_or(preview);
    let grid = export::render_grid(source, placement, maps, settings.options())?;
    let rgb_blur = settings.rgb_blur as u32;
    args.format
        .raster_writer(path, size, args.dpi, placement, rgb_blur)(file, &grid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::App, session::Session};
    use image::{Rgba, RgbaImage};

    fn write_session(dir: &Path, original_path: Option<PathBuf>) {
        let app = App::builtin(RgbaImage::from_pixel(8, 12, Rgba([40, 70, 100, 255])), None);
        session::write(
            dir,
            Session {
                source_path: PathBuf::new(),
                original_path,
                source: app.grid_cache.source.clone().unwrap(),
                document: app.document.clone(),
                settings: app.settings.clone(),
                view: app.view.clone(),
            },
        )
        .unwrap();
    }

    fn render_args(out_dir: PathBuf) -> RenderArgs {
        RenderArgs {
            inputs: Vec::new(),
            format: Format::Png,
            template: None,
            dpi: None,
            out_dir,
            config: None,
        }
    }

    #[test]
    fn freshly_read_session_original_is_protected() {
        let temp = tempfile::tempdir().unwrap();
        let original = temp.path().join("photo-image.png");
        fs::write(&original, b"keep original").unwrap();
        let dir = temp.path().join("photo.rthid");
        write_session(&dir, Some(original.clone()));

        let args = render_args(temp.path().to_path_buf());
        let mut protected = HashSet::new();
        let mut outputs = HashSet::new();
        let error =
            render_one(&args, &dir, Some(&dir), None, &mut protected, &mut outputs).unwrap_err();
        assert!(error.to_string().contains("overwrite an input"), "{error}");
        assert_eq!(fs::read(&original).unwrap(), b"keep original");
        assert!(protected.contains(&atomic::destination(&original).unwrap()));
    }

    #[test]
    fn missing_external_original_parent_still_renders() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("photo.rthid");
        write_session(&dir, Some(temp.path().join("missing/original.png")));

        let args = render_args(temp.path().to_path_buf());
        let mut protected = HashSet::new();
        let mut outputs = HashSet::new();
        let output =
            render_one(&args, &dir, Some(&dir), None, &mut protected, &mut outputs).unwrap();
        assert!(output.is_file());
    }
}
