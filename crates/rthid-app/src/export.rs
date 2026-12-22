//! Companion PNG and mass-study SVG destinations and latest write errors.

use crate::{
    Format,
    document::{Document, ExposureMap},
    grid::{GridCache, MassGeometry, dither_grid, placed_grid, screen_dots},
    print::Placement,
    settings::{CARDS, Card, Settings},
};
use image::RgbaImage;
use rthid_dither::dither::Options;
use rthid_dither::mass::{MassOptions, MassStudy, RoundedRing};
use rthid_io::io::{Cause, IoError, Job, Op};
use rthid_render::{Grid, MassSheet, check_output_size, preview_size};
use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

/// IO tag reserved for automatically refreshed companion exports.
pub const COMPANION_TAG: u64 = 0;

pub(crate) type Encoder = Box<dyn FnOnce(&mut File) -> io::Result<()> + Send>;

impl Format {
    /// Captures the archive name only when the raster writer needs it.
    /// PNG output applies the RGB screen offset, separations keep the raw inks.
    pub(crate) fn raster_writer(
        self,
        path: &Path,
        size: (u32, u32),
        dpi: Option<u32>,
        placement: Placement,
        rgb_blur: u32,
    ) -> impl FnOnce(&mut File, &Grid) -> io::Result<()> + use<> {
        let base = match self {
            Self::Png => None,
            Self::Zip => Some(
                path.file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            ),
            Self::Svg => unreachable!("SVG uses the mass sheet writer"),
        };
        move |file, grid| match base {
            Some(base) => rthid_render::write_separations(file, grid, size, dpi, &base),
            None if rgb_blur > 0 => {
                let image = screen_dots(&grid.indices, placement, &grid.palette, rgb_blur);
                rthid_render::write_rgb_png(file, &image, size, dpi)
            }
            None => rthid_render::write_png(file, grid, size, dpi),
        }
    }

    /// Moves between formats in display order.
    pub(crate) fn cycle(self, backwards: bool) -> Self {
        match (self, backwards) {
            (Self::Png, false) | (Self::Svg, true) => Self::Zip,
            (Self::Zip, false) | (Self::Png, true) => Self::Svg,
            _ => Self::Png,
        }
    }

    /// Suggested file name for the current card and physical resolution.
    pub(crate) fn filename(self, source: Option<&Path>, card: Card, dpi: Option<u32>) -> PathBuf {
        let mut name = source
            .and_then(Path::file_stem)
            .unwrap_or("untitled".as_ref())
            .to_os_string();
        name.push(format!("-{}", card.id));
        if self != Self::Svg
            && let Some(dpi) = dpi
        {
            name.push(format!("-{dpi}dpi"));
        }
        name.push(match self {
            Self::Png => ".png",
            Self::Zip => ".zip",
            Self::Svg => ".svg",
        });
        name.into()
    }
}

/// Companion PNG destination and latest status.
pub struct Export {
    /// Directory destinations in the same order as CARDS, fixed at startup.
    card_paths: Option<[PathBuf; CARDS.len()]>,
    state: ExportState,
    dpi: Option<u32>,
    /// Screen version and raster size captured by the last submitted job.
    last_grid: Option<(u64, (u32, u32))>,
    /// Worker exposure snapshot, which can change even when preview pixels stay identical.
    original_exposure_ids: Option<Vec<u64>>,
}

/// Destination, display label and latest error shared by both exporters.
pub(crate) struct ExportState {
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
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Updates the retained error and reports whether the status changed.
    /// Export errors are always `Op::Encode` and use the same reason-before-path shape.
    pub(crate) fn complete(&mut self, result: Result<(), &IoError>) -> bool {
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
    pub(crate) fn status(&self) -> Option<&str> {
        self.error.as_deref()
    }

    fn result(&self) -> io::Result<()> {
        match &self.error {
            Some(error) => Err(io::Error::other(error.clone())),
            None => Ok(()),
        }
    }
}

/// Renders the placed source and visible exposures with the export palette.
pub(crate) fn render_grid(
    source: &RgbaImage,
    placement: Placement,
    maps: &[ExposureMap],
    options: Options,
) -> io::Result<Grid> {
    let grid = placed_grid(source, placement, maps);
    let indices = dither_grid(&grid, placement, &options);
    Grid::new(indices, placement.width, placement.height, options.palette)
}

/// Resolves print or preview dimensions and checks the raster allocation limit.
pub(crate) fn output_size(
    settings: &Settings,
    source: (u32, u32),
    placement: Placement,
    dpi: Option<u32>,
) -> io::Result<(u32, u32)> {
    let size = match dpi {
        Some(dpi) => crate::print::png_size(settings, source, dpi)?,
        None => preview_size(placement.width, placement.height),
    };
    check_output_size(size)?;
    Ok(size)
}

/// Captures the current pixels or defers rendering the original to the IO worker.
pub(crate) fn grid_writer(
    cache: &GridCache,
    document: &Document,
    settings: &Settings,
    placement: Placement,
    original: Option<Arc<RgbaImage>>,
    write: impl FnOnce(&mut File, &Grid) -> io::Result<()> + Send + 'static,
) -> io::Result<Encoder> {
    if let Some(original) = original {
        let maps: Vec<_> = document.visible_exposures().cloned().collect();
        let options = settings.options();
        Ok(Box::new(move |file| {
            let grid = render_grid(&original, placement, &maps, options)?;
            write(file, &grid)
        }))
    } else {
        let indices = cache.dithered().expect("dithered grid").clone();
        let grid = Grid::new(
            indices,
            placement.width,
            placement.height,
            settings.palette.colors().to_vec(),
        )?;
        Ok(Box::new(move |file| write(file, &grid)))
    }
}

/// Uses the original when a physical card samples beyond the preview resolution.
pub(crate) fn uses_original(settings: &Settings, placement: Placement, source: (u32, u32)) -> bool {
    let rotated = if placement.rotation.swaps_axes() {
        (source.1, source.0)
    } else {
        source
    };
    settings.card.size_mm.is_some() && (placement.sw > rotated.0 || placement.sh > rotated.1)
}

impl Export {
    /// Retains the destination and optional physical resolution for future writes.
    pub fn new(path: PathBuf, source: Option<&Path>, dpi: Option<u32>) -> Self {
        let card_paths = path
            .is_dir()
            .then(|| CARDS.map(|card| path.join(Format::Png.filename(source, card, dpi))));
        let path = card_paths
            .as_ref()
            .map(|paths| paths[0].clone())
            .unwrap_or(path);
        Self {
            card_paths,
            state: ExportState::new(path, "PNG"),
            dpi,
            last_grid: None,
            original_exposure_ids: None,
        }
    }

    /// Physical PNG resolution, `None` for the integer preview scale.
    pub(crate) fn dpi(&self) -> Option<u32> {
        self.dpi
    }

    /// Destination protected from being opened as the source.
    pub(crate) fn path(&self) -> &Path {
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
    pub(crate) fn select_card(&mut self, card: Card) -> bool {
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
        self.last_grid = None;
        true
    }

    /// Resolves and validates the companion PNG size before submission.
    fn size(
        &self,
        placement: Placement,
        settings: &Settings,
        source: (u32, u32),
    ) -> Result<(u32, u32), IoError> {
        output_size(settings, source, placement, self.dpi).map_err(|error| self.invalid(error))
    }

    fn invalid(&self, error: io::Error) -> IoError {
        IoError {
            op: Op::Encode,
            path: self.state.path.clone(),
            cause: Cause::Io(error),
        }
    }

    /// Returns a new export job when its pixels or output size changed.
    pub(crate) fn sync(
        &mut self,
        cache: &GridCache,
        document: &Document,
        settings: &Settings,
        placement: Placement,
        original: Option<Arc<RgbaImage>>,
    ) -> Option<Job> {
        let source = cache.source.as_ref()?.dimensions();
        let original = original.filter(|_| uses_original(settings, placement, source));
        let result = self.size(placement, settings, source).and_then(|size| {
            let exposure_ids = original.as_ref().map(|_| cache.exposure_ids());
            let grid = (cache.screen.version(), size);
            if self.last_grid == Some(grid) && self.original_exposure_ids.as_deref() == exposure_ids
            {
                return Ok(None);
            }
            let dpi = self.dpi;
            let write: Encoder = match cache.blurred_png().filter(|_| original.is_none()) {
                Some(image) => {
                    Box::new(move |file| rthid_render::write_rgb_png(file, &image, size, dpi))
                }
                None => grid_writer(
                    cache,
                    document,
                    settings,
                    placement,
                    original,
                    Format::Png.raster_writer(
                        &self.state.path,
                        size,
                        dpi,
                        placement,
                        settings.rgb_blur as u32,
                    ),
                )
                .map_err(|error| self.invalid(error))?,
            };
            self.last_grid = Some(grid);
            self.original_exposure_ids = exposure_ids.map(<[_]>::to_vec);
            Ok(Some(Job::Export {
                path: self.state.path.clone(),
                overwrite: true,
                write,
            }))
        });
        result.unwrap_or_else(|error| {
            self.complete(Err(&error));
            None
        })
    }

    /// Updates the retained error and reports whether the status changed.
    pub(crate) fn complete(&mut self, result: Result<(), &IoError>) -> bool {
        self.state.complete(result)
    }

    /// Destination and status updated by write results.
    pub(crate) fn state_mut(&mut self) -> &mut ExportState {
        &mut self.state
    }

    /// Returns the latest PNG error formatted for display.
    pub(crate) fn status(&self) -> Option<&str> {
        self.state.status()
    }

    /// Returns the retained write error, if any.
    pub(crate) fn result(&self) -> io::Result<()> {
        self.state.result()
    }
}

/// Mass-study SVG destination and latest status.
pub(crate) struct MassExport {
    state: ExportState,
    version: Option<u64>,
}

impl MassExport {
    /// Retains the destination for future mass-study writes.
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            state: ExportState::new(path, "SVG"),
            version: None,
        }
    }

    /// Destination protected from being opened as the source.
    pub(crate) fn path(&self) -> &Path {
        &self.state.path
    }

    /// Builds an owned SVG export job when the mass build changed.
    pub(crate) fn sync(
        &mut self,
        version: u64,
        preview: &RgbaImage,
        geometry: &Arc<MassGeometry>,
        tones: [[u8; 3]; 4],
        options: &MassOptions,
    ) -> Option<Job> {
        if self.version == Some(version) {
            return None;
        }
        self.version = Some(version);
        Some(Job::Export {
            path: self.state.path.clone(),
            overwrite: true,
            write: mass_writer(preview, geometry, tones, options),
        })
    }

    /// Records a failed mass build once for its cache version.
    pub(crate) fn fail(&mut self, version: u64, error: &str) {
        if self.version != Some(version) {
            self.version = Some(version);
            self.state.set_error(Some(self.state.message(error)));
        }
    }

    /// Destination and status updated by write results.
    pub(crate) fn state_mut(&mut self) -> &mut ExportState {
        &mut self.state
    }

    /// Returns the latest SVG error formatted for display.
    pub(crate) fn status(&self) -> Option<&str> {
        self.state.status()
    }

    /// Returns the retained write error, if any.
    pub(crate) fn result(&self) -> io::Result<()> {
        self.state.result()
    }
}

/// Captures the shared mass geometry and preview for the SVG writer.
pub(crate) fn mass_writer(
    preview: &RgbaImage,
    geometry: &Arc<MassGeometry>,
    tones: [[u8; 3]; 4],
    options: &MassOptions,
) -> Encoder {
    let preview = preview.clone();
    let geometry = Arc::clone(geometry);
    let options = options.clone();
    Box::new(move |file| {
        write_mass(
            file,
            &preview,
            &geometry.study,
            geometry.rings(),
            tones,
            &options,
        )
    })
}

/// Writes the placed image and its rounded mass contours on one sheet.
pub(crate) fn write_mass(
    file: &mut File,
    preview: &RgbaImage,
    study: &MassStudy,
    rings: &[Vec<RoundedRing>; 3],
    tones: [[u8; 3]; 4],
    options: &MassOptions,
) -> io::Result<()> {
    rthid_render::write_mass_svg(
        file,
        &MassSheet {
            preview: preview.as_raw(),
            preview_w: preview.width(),
            preview_h: preview.height(),
            study,
            rings,
            tones,
            options,
        },
    )
}

/// Whether two destinations resolve to the same path.
pub fn same_path(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (std::path::absolute(a), std::path::absolute(b)),
            (Ok(a), Ok(b)) if a == b
        )
        || matches!((rthid_io::atomic::destination(a), rthid_io::atomic::destination(b)), (Ok(a), Ok(b)) if a == b)
}

/// Rejects an output that would overwrite the source.
pub fn check_export_source(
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
