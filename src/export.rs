//! Companion PNG and mass-study SVG destinations and latest write errors.

use crate::{
    document::Document,
    grid::{GridCache, dither_grid, placed_grid, screen_dots},
    print::Placement,
    settings::{CARDS, Card, Settings},
};
use image::RgbaImage;
use rthid_dither::mass::{MassOptions, MassStudy};
use rthid_io::io::{Cause, IoError, Job, Op};
use rthid_render::{Grid, MassSheet, check_output_size, preview_size};
use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

/// Companion PNG destination and latest status.
pub struct Export {
    /// Directory destinations in the same order as CARDS, fixed at startup.
    card_paths: Option<[PathBuf; CARDS.len()]>,
    state: ExportState,
    dpi: Option<u32>,
    /// PNG size of the last submitted job.
    png_size: Option<(u32, u32)>,
    /// Worker exposure snapshot, which can change even when preview pixels stay identical.
    original_exposure_ids: Option<Vec<u64>>,
    /// Full-resolution source when loading shrank the preview.
    pub(crate) original: Option<Arc<RgbaImage>>,
}

/// Destination, display label and latest error shared by both exporters.
pub struct ExportState {
    path: PathBuf,
    label: &'static str,
    error: Option<String>,
}

impl ExportState {
    fn new(path: PathBuf, label: &'static str) -> Self {
        Self {
            path,
            label,
            error: None,
        }
    }

    /// Destination path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Updates the retained error and reports whether the status changed.
    /// Export errors are always `Op::Encode` and use the same reason-before-path shape.
    pub fn complete(&mut self, result: Result<(), &IoError>) -> bool {
        let error = result
            .err()
            .map(|error| self.message(&error.cause.to_string()));
        self.set_error(error)
    }

    fn message(&self, cause: &str) -> String {
        format!("{}: {cause}: {}", self.label, self.path.display())
    }

    fn set_error(&mut self, error: Option<String>) -> bool {
        let changed = self.error != error;
        self.error = error;
        changed
    }

    /// Latest error formatted for display.
    pub fn status(&self) -> Option<&str> {
        self.error.as_deref()
    }

    fn result(&self) -> io::Result<()> {
        match &self.error {
            Some(error) => Err(io::Error::other(error.clone())),
            None => Ok(()),
        }
    }
}

impl Export {
    /// Retains the destination and optional physical resolution for future writes.
    pub fn new(path: PathBuf, source: Option<&Path>, dpi: Option<u32>) -> Self {
        let card_paths = path.is_dir().then(|| {
            let stem = source
                .and_then(Path::file_stem)
                .unwrap_or("untitled".as_ref());
            let suffix = dpi.map_or_else(|| ".png".into(), |dpi| format!("-{dpi}dpi.png"));
            CARDS.map(|card| {
                let mut name = stem.to_os_string();
                name.push(format!("-{}{suffix}", card.id));
                path.join(name)
            })
        });
        let path = card_paths
            .as_ref()
            .map(|paths| paths[0].clone())
            .unwrap_or(path);
        Self {
            card_paths,
            state: ExportState::new(path, "PNG"),
            dpi,
            png_size: None,
            original_exposure_ids: None,
            original: None,
        }
    }

    /// Physical PNG resolution, `None` for the integer preview scale.
    pub fn dpi(&self) -> Option<u32> {
        self.dpi
    }

    /// Destination protected from being opened as the source.
    pub fn path(&self) -> &Path {
        &self.state.path
    }

    /// All possible destinations protected during startup and document changes.
    pub fn paths(&self) -> &[PathBuf] {
        self.card_paths
            .as_ref()
            .map_or(std::slice::from_ref(&self.state.path), |paths| {
                paths.as_slice()
            })
    }

    /// Switches the active directory destination and forces its first write.
    pub fn select_card(&mut self, card: Card) -> bool {
        let Some(paths) = &self.card_paths else {
            return false;
        };
        let Some(index) = CARDS.iter().position(|&preset| preset == card) else {
            return false;
        };
        if paths[index] == self.state.path {
            return false;
        }
        self.state.path.clone_from(&paths[index]);
        self.state.error = None;
        self.png_size = None;
        true
    }

    /// Resolves and validates the companion PNG size before submission.
    fn size(
        &self,
        w: u32,
        h: u32,
        settings: &Settings,
        source: (u32, u32),
    ) -> Result<(u32, u32), IoError> {
        let size = match self.dpi {
            Some(dpi) => crate::print::png_size(settings, source, dpi),
            None => Ok(preview_size(w, h)),
        };
        size.and_then(|size| check_output_size(size).map(|()| size))
            .map_err(|error| self.invalid(error))
    }

    fn invalid(&self, error: io::Error) -> IoError {
        IoError {
            op: Op::Encode,
            path: self.state.path.clone(),
            cause: Cause::Io(error),
        }
    }

    /// Returns a new export job when its pixels or output size changed.
    pub fn sync(
        &mut self,
        cache: &GridCache,
        document: &Document,
        settings: &Settings,
        placement: Placement,
        changed: bool,
    ) -> Option<Job> {
        let source = cache.source.as_ref()?.dimensions();
        let (w, h) = (placement.width, placement.height);
        let result = self.size(w, h, settings, source).and_then(|size| {
            let rotated = if placement.rotation.swaps_axes() {
                (source.1, source.0)
            } else {
                source
            };
            let original = self.original.clone().filter(|_| {
                settings.card.size_mm.is_some()
                    && (placement.sw > rotated.0 || placement.sh > rotated.1)
            });
            let exposure_ids = original.as_ref().map(|_| document.visible_exposure_ids());
            if !changed && self.png_size == Some(size) && self.original_exposure_ids == exposure_ids
            {
                return Ok(None);
            }
            let path = self.state.path.clone();
            let dpi = self.dpi;
            let job = if let Some(original) = original {
                let maps: Vec<_> = document.visible_exposures().cloned().collect();
                let options = settings.options();
                let offset = settings.rgb_blur as u32;
                Job::Export {
                    path,
                    write: Box::new(move |file| {
                        let grid = placed_grid(&original, placement, &maps);
                        let indices = dither_grid(&grid, placement, &options);
                        if offset > 0 {
                            let image = screen_dots(&indices, placement, &options.palette, offset);
                            return rthid_render::write_rgb_png(file, &image, size, dpi);
                        }
                        let grid = Grid::new(indices, w, h, options.palette)?;
                        rthid_render::write_png(file, &grid, size, dpi)
                    }),
                }
            } else if let Some(Some(image)) = cache.screen.get() {
                let image = image.clone();
                Job::Export {
                    path,
                    write: Box::new(move |file| {
                        rthid_render::write_rgb_png(file, &image, size, dpi)
                    }),
                }
            } else {
                let indices = cache.dithered().expect("dithered grid").clone();
                let grid = Grid::new(indices, w, h, settings.palette.colors().to_vec())
                    .map_err(|error| self.invalid(error))?;
                Job::Export {
                    path,
                    write: Box::new(move |file| rthid_render::write_png(file, &grid, size, dpi)),
                }
            };
            self.png_size = Some(size);
            self.original_exposure_ids = exposure_ids;
            Ok(Some(job))
        });
        result.unwrap_or_else(|error| {
            self.complete(Err(&error));
            None
        })
    }

    /// Updates the retained error and reports whether the status changed.
    pub fn complete(&mut self, result: Result<(), &IoError>) -> bool {
        self.state.complete(result)
    }

    /// Destination and status updated by write results.
    pub fn state_mut(&mut self) -> &mut ExportState {
        &mut self.state
    }

    /// Returns the latest PNG error formatted for display.
    pub fn status(&self) -> Option<&str> {
        self.state.status()
    }

    /// Returns the retained write error, if any.
    pub fn result(&self) -> io::Result<()> {
        self.state.result()
    }
}

/// Mass-study SVG destination and latest status.
pub struct MassExport {
    state: ExportState,
    version: Option<u64>,
}

impl MassExport {
    /// Retains the destination for future mass-study writes.
    pub fn new(path: PathBuf) -> Self {
        Self {
            state: ExportState::new(path, "SVG"),
            version: None,
        }
    }

    /// Destination protected from being opened as the source.
    pub fn path(&self) -> &Path {
        &self.state.path
    }

    /// Builds an owned SVG export job when the mass build changed.
    pub fn sync(
        &mut self,
        version: u64,
        preview: &image::RgbaImage,
        study: &MassStudy,
        tones: [[u8; 3]; 4],
        options: &MassOptions,
    ) -> Option<Job> {
        if self.version == Some(version) {
            return None;
        }
        self.version = Some(version);
        let path = self.state.path.clone();
        let preview = preview.clone();
        let study = study.clone();
        let options = options.clone();
        Some(Job::Export {
            path,
            write: Box::new(move |file| {
                let rings = study.rounded_rings();
                rthid_render::write_mass_svg(
                    file,
                    &MassSheet {
                        preview: preview.as_raw(),
                        preview_w: preview.width(),
                        preview_h: preview.height(),
                        study: &study,
                        rings: &rings,
                        tones,
                        options: &options,
                    },
                )
            }),
        })
    }

    /// Records a failed mass build once for its cache version.
    pub fn fail(&mut self, version: u64, error: &str) {
        if self.version != Some(version) {
            self.version = Some(version);
            self.state.set_error(Some(self.state.message(error)));
        }
    }

    /// Destination and status updated by write results.
    pub fn state_mut(&mut self) -> &mut ExportState {
        &mut self.state
    }

    /// Returns the latest SVG error formatted for display.
    pub fn status(&self) -> Option<&str> {
        self.state.status()
    }

    /// Returns the retained write error, if any.
    pub fn result(&self) -> io::Result<()> {
        self.state.result()
    }
}
