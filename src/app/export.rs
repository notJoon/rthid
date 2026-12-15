//! Companion and interactive export validation, destination protection, and submission.

use super::App;
use crate::{
    Format,
    export::{self, Export, MassExport},
    modal::Effect,
    session,
};
use rthid_io::io::Job;
use rthid_widgets::Confirm;
use std::path::{Path, PathBuf};

impl App {
    /// All active companion and pending interactive export paths protected from overwrite or open.
    pub(super) fn protected_exports(&self) -> Vec<PathBuf> {
        self.export
            .as_ref()
            .into_iter()
            .flat_map(|export| export.paths().iter().cloned())
            .chain(
                self.mass_export
                    .as_ref()
                    .map(|export| export.path().to_path_buf()),
            )
            .chain(self.pending_exports.iter().map(|(_, path)| path.clone()))
            .collect()
    }

    fn track_pending_export(&mut self, tag: u64, path: &Path) {
        if let Some((slot, _)) = self
            .pending_exports
            .iter_mut()
            .find(|(_, existing)| existing == path)
        {
            *slot = tag;
        } else {
            self.pending_exports.push((tag, path.to_path_buf()));
        }
    }

    /// Whether companion PNG output needs every new dither while Original is shown.
    pub fn has_export(&self) -> bool {
        self.export.is_some()
    }

    /// Physical companion PNG resolution, when `--dpi` was given.
    pub fn export_dpi(&self) -> Option<u32> {
        self.export.as_ref().and_then(Export::dpi)
    }

    /// Latest companion export error for the status line, with PNG first.
    pub fn export_status(&self) -> Option<&str> {
        self.export
            .as_ref()
            .and_then(Export::status)
            .or_else(|| self.mass_export.as_ref().and_then(MassExport::status))
    }

    /// Returns the last companion export result, with PNG first.
    pub fn export_result(&self) -> std::io::Result<()> {
        self.export.as_ref().map_or(Ok(()), Export::result)?;
        self.mass_export.as_ref().map_or(Ok(()), MassExport::result)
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
                .session
                .as_ref()
                .is_some_and(|dir| crate::same_path(dir, &path))
            {
                return Err(format!(
                    "cannot export to the open session directory: {}",
                    path.display()
                ));
            }
            path.push(format.filename(
                self.session.as_deref().or(Some(source)),
                self.settings.card,
                dpi,
            ));
        }
        crate::check_export_source(source, &[&path]).map_err(|e| e.to_string())?;
        if let Some(original) = self.original_path.as_deref().filter(|&p| p != source) {
            crate::check_export_source(original, &[&path]).map_err(|e| e.to_string())?;
        }
        if let Some(dir) = &self.session {
            let resolved = rthid_io::atomic::destination(&path).map_err(|e| e.to_string())?;
            session::check_exports(dir, &[resolved]).map_err(|e| e.to_string())?;
        }
        if self
            .protected_exports()
            .iter()
            .any(|p| crate::same_path(p, &path))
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
                    &self.mass,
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
                    &self.mass,
                ))
            }
            Format::Png | Format::Zip => {
                let source = self.source_size();
                let size = export::output_size(&self.settings, source, placement, dpi)
                    .map_err(|e| e.to_string())?;
                let original = self
                    .original
                    .as_ref()
                    .filter(|_| export::uses_original(&self.settings, placement, source))
                    .cloned();
                if original.is_none() {
                    self.grid_cache
                        .refresh(&self.document, &self.settings, true, &self.mass, None);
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
                    .yes_label("overwrite"),
                Effect::OverwriteExport(path, format, dpi),
            );
            return Ok(());
        }
        let write = self.build_export_writer(&path, format, dpi)?;
        let tag = self.next_token();
        self.track_pending_export(tag, &path);
        self.outbox.push((
            Job::Export {
                path,
                overwrite,
                write,
            },
            tag,
        ));
        self.modal = None;
        Ok(())
    }
}
