//! Companion and interactive export state, destination protection, and submission.

use super::{App, Outbox};
use crate::selection::Confirm;
use crate::{
    Format,
    document::Document,
    export::{self, Export, MassExport},
    grid::GridCache,
    modal::Effect,
    session,
    settings::{Card, Settings},
};
use image::RgbaImage;
use rthid_dither::{dither::PaletteColor, mass::MassOptions};
use rthid_io::io::{IoError, Job};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// Companion PNG/SVG exporters and in-flight interactive export paths.
pub(super) struct Exports {
    png: Option<Export>,
    mass: Option<MassExport>,
    pending: Vec<(u64, PathBuf)>,
}

/// Outcome of applying a companion export completion against tracked exporters.
pub(super) struct CompanionUpdate {
    /// Export path whose transient error notice should be cleared on success.
    pub(super) clear_notice: Option<PathBuf>,
    /// Export error to report as a transient notice, if the job failed.
    pub(super) error: Option<(PathBuf, Option<String>)>,
    /// Whether any tracked exporter's retained status changed.
    pub(super) changed: bool,
}

impl Exports {
    pub(super) fn new(png: Option<Export>, mass_svg: Option<PathBuf>) -> Self {
        Self {
            png,
            mass: mass_svg.map(MassExport::new),
            pending: Vec::new(),
        }
    }

    pub(super) fn has_png(&self) -> bool {
        self.png.is_some()
    }

    pub(super) fn has_mass(&self) -> bool {
        self.mass.is_some()
    }

    pub(super) fn dpi(&self) -> Option<u32> {
        self.png.as_ref().and_then(Export::dpi)
    }

    /// Latest companion export error for the status line, with PNG first.
    pub(super) fn status(&self) -> Option<&str> {
        self.png
            .as_ref()
            .and_then(Export::status)
            .or_else(|| self.mass.as_ref().and_then(MassExport::status))
    }

    /// Returns the last companion export result, with PNG first.
    pub(super) fn result(&self) -> std::io::Result<()> {
        self.png.as_ref().map_or(Ok(()), Export::result)?;
        self.mass.as_ref().map_or(Ok(()), MassExport::result)
    }

    /// All companion and pending interactive export paths protected from overwrite or open.
    pub(super) fn protected_paths(&self) -> Vec<PathBuf> {
        self.png
            .as_ref()
            .into_iter()
            .flat_map(|export| export.paths().iter().cloned())
            .chain(self.mass.as_ref().map(|export| export.path().to_path_buf()))
            .chain(self.pending.iter().map(|(_, path)| path.clone()))
            .collect()
    }

    /// Records an in-flight interactive export, coalescing by destination path.
    pub(super) fn track_pending(&mut self, tag: u64, path: &Path) {
        if let Some((slot, _)) = self
            .pending
            .iter_mut()
            .find(|(_, existing)| existing == path)
        {
            *slot = tag;
        } else {
            self.pending.push((tag, path.to_path_buf()));
        }
    }

    /// Releases a completed interactive export from the protected set.
    pub(super) fn finish_interactive(&mut self, tag: u64) {
        self.pending.retain(|(pending, _)| *pending != tag);
    }

    /// Selects the active card path for directory PNG exports and returns its paths when changed.
    pub(super) fn select_card(&mut self, card: Card) -> Option<&[PathBuf]> {
        let png = self.png.as_mut()?;
        png.select_card(card).then(|| png.paths())
    }

    /// Queues updated companion PNG and mass-study SVG jobs when their inputs changed.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn sync_companion(
        &mut self,
        grid_cache: &GridCache,
        document: &Document,
        settings: &Settings,
        original: Option<Arc<RgbaImage>>,
        tones: Option<[PaletteColor; 4]>,
        mass: &MassOptions,
        outbox: &mut Outbox,
    ) {
        if let Some(placement) = grid_cache.placement(settings)
            && let Some(export) = &mut self.png
            && let Some(job) = export.sync(grid_cache, document, settings, placement, original)
        {
            outbox.push(job, export::COMPANION_TAG);
        }
        if let (Some(export), Some(tones)) = (&mut self.mass, tones) {
            let version = grid_cache.mass_version();
            if let (Some(preview), Some(geometry)) = (grid_cache.grid(), grid_cache.mass_geometry())
            {
                if let Some(job) =
                    export.sync(version, preview, geometry, tones.map(|tone| tone.rgb), mass)
                {
                    outbox.push(job, export::COMPANION_TAG);
                }
            } else if let Some((_, error)) = grid_cache.mass_error() {
                export.fail(version, error);
            }
        }
    }

    /// Applies a companion export completion, ignoring results for superseded card destinations.
    pub(super) fn complete_companion(
        &mut self,
        result: Result<PathBuf, IoError>,
    ) -> Option<CompanionUpdate> {
        let path = result
            .as_ref()
            .map_or_else(|error| &error.path, |path| path);
        if self
            .png
            .as_ref()
            .is_some_and(|png| png.path() != path && png.paths().contains(path))
        {
            return None;
        }
        let mut changed = false;
        let mut clear_notice = None;
        let mut export_error = None;
        let png = self.png.as_mut().map(Export::state_mut);
        let mass = self.mass.as_mut().map(MassExport::state_mut);
        for state in png
            .into_iter()
            .chain(mass)
            .filter(|state| state.path() == path)
        {
            if result.is_ok() {
                clear_notice = Some(path.to_path_buf());
            }
            changed |= state.complete(result.as_ref().map(|_| ()));
            export_error = state.status().map(ToOwned::to_owned);
        }
        let error = result.err().map(|error| (error.path, export_error));
        Some(CompanionUpdate {
            clear_notice,
            error,
            changed,
        })
    }
}

impl App {
    /// Physical companion PNG resolution, when `--dpi` was given.
    pub fn export_dpi(&self) -> Option<u32> {
        self.exports.dpi()
    }

    /// Latest companion export error for the status line, with PNG first.
    pub(crate) fn export_status(&self) -> Option<&str> {
        self.exports.status()
    }

    /// Returns the last companion export result, with PNG first.
    pub fn export_result(&self) -> std::io::Result<()> {
        self.exports.result()
    }

    fn resolve_export_path(
        &self,
        mut path: PathBuf,
        format: Format,
        dpi: Option<u32>,
        overwrite: bool,
    ) -> Result<PathBuf, String> {
        let source = self.source_path().ok_or("open an image to export")?;
        if path.is_dir() && !overwrite {
            if self
                .sessions
                .dir()
                .is_some_and(|dir| crate::export::same_path(dir, &path))
            {
                return Err(format!(
                    "cannot export to the open session directory: {}",
                    path.display()
                ));
            }
            path.push(format.filename(
                self.sessions.dir().or(Some(source)),
                self.settings.card,
                dpi,
            ));
        }
        crate::export::check_export_source(source, &[&path]).map_err(|e| e.to_string())?;
        if let Some(original) = self
            .source
            .as_ref()
            .and_then(|s| s.original_path())
            .filter(|&p| p != source)
        {
            crate::export::check_export_source(original, &[&path]).map_err(|e| e.to_string())?;
        }
        if let Some(dir) = self.sessions.dir() {
            let resolved = rthid_io::atomic::destination(&path).map_err(|e| e.to_string())?;
            session::check_exports(dir, &[resolved]).map_err(|e| e.to_string())?;
        }
        if self
            .exports
            .protected_paths()
            .iter()
            .any(|p| crate::export::same_path(p, &path))
        {
            return Err(format!("companion export destination: {}", path.display()));
        }
        Ok(path)
    }

    fn build_export_writer(
        &mut self,
        path: &Path,
        format: Format,
        dpi: Option<u32>,
    ) -> Result<export::Encoder, String> {
        let placement = self
            .grid_cache
            .placement(&self.settings)
            .ok_or("export dimensions unavailable")?;
        match format {
            Format::Svg => {
                let tones = self.mass_colors();
                self.grid_cache.refresh(
                    &self.document,
                    &self.settings,
                    false,
                    &self.view.mass,
                    Some(&tones),
                );
                let geometry = self.grid_cache.mass_geometry().ok_or_else(|| {
                    self.grid_cache
                        .mass_error()
                        .map_or("mass study unavailable", |(_, msg)| msg)
                })?;
                Ok(export::mass_writer(
                    self.grid_cache.grid().unwrap(),
                    geometry,
                    tones.map(|tone| tone.rgb),
                    &self.view.mass,
                ))
            }
            Format::Png | Format::Zip => {
                let source = self.source_size();
                let size = export::output_size(&self.settings, source, placement, dpi)
                    .map_err(|e| e.to_string())?;
                let original = self
                    .source
                    .as_ref()
                    .and_then(|s| s.original())
                    .filter(|_| export::uses_original(&self.settings, placement, source))
                    .cloned();
                if original.is_none() {
                    self.grid_cache.refresh(
                        &self.document,
                        &self.settings,
                        true,
                        &self.view.mass,
                        None,
                    );
                }
                export::grid_writer(
                    &self.grid_cache,
                    &self.document,
                    &self.settings,
                    placement,
                    original,
                    format.raster_writer(path, size, dpi, placement, self.settings.rgb_blur as u32),
                )
                .map_err(|e| e.to_string())
            }
        }
    }

    /// Validates, confirms overwrites if needed, and queues an interactive export job.
    pub(super) fn write_export(
        &mut self,
        path: PathBuf,
        format: Format,
        dpi: Option<u32>,
        overwrite: bool,
    ) -> Result<(), String> {
        let path = self.resolve_export_path(path, format, dpi, overwrite)?;
        if !overwrite && path.try_exists().map_err(|e| e.to_string())? {
            self.confirm(
                Confirm::new("Overwrite export?")
                    .detail(path.display().to_string())
                    .action_label("overwrite"),
                Effect::OverwriteExport(path, format, dpi),
            );
            return Ok(());
        }
        let write = self.build_export_writer(&path, format, dpi)?;
        let tag = self.outbox.next_token();
        self.exports.track_pending(tag, &path);
        self.outbox.push(
            Job::Export {
                path,
                overwrite,
                write,
            },
            tag,
        );
        self.modal = None;
        Ok(())
    }
}
