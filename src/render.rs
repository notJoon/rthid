//! Synchronous batch exports from images and saved sessions.

use crate::{
    Format, RenderArgs, export, grid, print::Placement, session, settings::Template, store,
};
use rthid_dither::mass;
use rthid_io::{atomic, image::load_with_original};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

/// Writes each successful output and reports failures after processing every input.
pub(crate) fn run(args: RenderArgs) -> io::Result<()> {
    let config = store::config_path(args.config.clone());
    let template = args
        .template
        .as_deref()
        .map(|name| {
            let templates = store::load_or_builtin(config.as_deref()).templates;
            templates
                .find(name)
                .and_then(|i| templates.get(i))
                .cloned()
                .ok_or_else(|| {
                    let names: Vec<_> = templates.iter().map(|t| t.name.as_str()).collect();
                    let available = if names.is_empty() {
                        "none".into()
                    } else {
                        names.join(", ")
                    };
                    io::Error::other(format!(
                        "unknown template '{name}' (available templates: {available})"
                    ))
                })
        })
        .transpose()?;
    fs::create_dir_all(&args.out_dir)?;
    let sessions: Vec<_> = args
        .inputs
        .iter()
        .map(|input| session::route(input))
        .collect();
    let protected: HashSet<_> = args
        .inputs
        .iter()
        .filter(|input| !input.is_dir())
        .chain(sessions.iter().flatten())
        .chain(config.iter().filter(|_| template.is_some()))
        .filter_map(|path| atomic::destination(path).ok())
        .collect();
    let mut failures = 0;
    for (input, dir) in args.inputs.iter().zip(&sessions) {
        let result = render_one(&args, input, dir.as_deref(), template.as_ref(), &protected);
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

fn render_one(
    args: &RenderArgs,
    input: &Path,
    dir: Option<&Path>,
    template: Option<&Template>,
    protected: &HashSet<PathBuf>,
) -> io::Result<PathBuf> {
    let session = dir.map(session::read).transpose()?;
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
    if atomic::destination(&path)?
        .ancestors()
        .any(|p| protected.contains(p))
    {
        return Err(io::Error::other(format!(
            "export would overwrite an input: {}",
            path.display()
        )));
    }
    let (preview, original, maps, mass, tones) = if let Some((dir, session)) = dir.zip(session) {
        session::check_destinations(dir, &session, &[&path])?;
        let original = session.original_candidate().and_then(|p| {
            session::matching_original(p, &session.source)
                .ok()
                .flatten()
        });
        let maps: Vec<_> = session.document.visible_exposures().cloned().collect();
        (
            session.source,
            original,
            maps,
            session.view.mass,
            session.view.mass_tones,
        )
    } else {
        let (preview, original) = load_with_original(input).map_err(io::Error::other)?;
        (
            preview.into(),
            original,
            Vec::new(),
            mass::MassOptions::default(),
            None,
        )
    };
    let dimensions = preview.dimensions();
    let placement = Placement::new(dimensions, &settings).map_err(io::Error::other)?;
    let source =
        export::sampled_original(original, &settings, placement, dimensions).unwrap_or(preview);
    atomic::replace(&path, |file| {
        if args.format == Format::Svg {
            let grid = grid::placed_grid(&source, placement, &maps);
            let study = mass::mass_study(
                grid.as_raw(),
                grid.width() as usize,
                grid.height() as usize,
                &mass,
            )
            .map_err(io::Error::other)?;
            let tones =
                tones.unwrap_or_else(|| mass::tones_from_palette(settings.palette.colors(), &mass));
            return export::write_mass(file, &grid, &study, tones.map(|t| t.rgb), &mass);
        }
        let size = export::output_size(&settings, dimensions, placement, args.dpi)?;
        let grid = export::render_grid(&source, placement, &maps, settings.options())?;
        if args.format == Format::Zip {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            rthid_render::write_separations(file, &grid, size, args.dpi, &stem)
        } else {
            rthid_render::write_png(file, &grid, size, args.dpi)
        }
    })?;
    Ok(path)
}
