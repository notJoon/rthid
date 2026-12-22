//! Source image, print grid and processed preview caches.

mod blur;
pub(crate) use blur::{BlurPreview, screen_dots};
use blur::{DitheredDots, LazyScreen};

use crate::{
    document::{Document, ExposureMap, original_exposure},
    memo::Memo,
    print::Placement,
    settings::{Rotation, Settings},
};
use image::{Rgba, RgbaImage, imageops};
use rthid_dither::{
    dither::{self, Options, PaletteColor},
    mass::{self, MassError, MassOptions},
};
use std::{
    cell::OnceCell,
    sync::{Arc, OnceLock},
};

/// Placement and source composition used to build the card grid.
#[derive(PartialEq)]
pub(crate) struct GridKey {
    placement: Placement,
    /// Composed generation, `None` when the document leaves the source unchanged.
    composed: Option<u64>,
}

/// Grid build version and the settings the indices were dithered with.
///
/// The options come from [`Settings::options`], which holds only the values the
/// current algorithm uses. Remembered inactive values, such as a diffusion
/// strength while Bayer is selected, therefore never trigger a new dither.
/// Comparing whole Settings here, or keeping a second copy of the algorithm,
/// would lose that property.
#[derive(PartialEq)]
pub(crate) struct DitherKey {
    grid: u64,
    options: Options,
}

/// An immutable analysis shared with export jobs. Contours are first traced on the SVG worker.
pub(crate) struct MassGeometry {
    pub(crate) study: mass::MassStudy,
    rings: OnceLock<[Vec<mass::RoundedRing>; 3]>,
}

impl MassGeometry {
    pub(crate) fn rings(&self) -> &[Vec<mass::RoundedRing>; 3] {
        self.rings.get_or_init(|| self.study.rounded_rings())
    }
}

type MassAnalysis = Result<Arc<MassGeometry>, (MassError, String)>;

#[derive(PartialEq)]
struct MassViewKey {
    analysis: u64,
    size: (u32, u32),
    tones: [PaletteColor; 4],
}

/// Source image, card grid, dithered indices and mass image. Each stage
/// rebuilds only when its key changes.
#[derive(Default)]
pub struct GridCache {
    /// Loaded image before scaling and rotation.
    pub(crate) source: Option<Arc<RgbaImage>>,
    /// Visible exposure maps in composition order; edits with identical pixels preserve the version.
    composed: Memo<Vec<u64>, Option<RgbaImage>>,
    /// Composed card image cache.
    pub(crate) grid: Memo<GridKey, RgbaImage>,
    /// Palette indices from the last requested dither.
    pub(crate) dithered: Memo<DitherKey, DitheredDots>,
    /// Screen-composited dither dots keyed by dither revision and offset.
    pub(crate) screen: Memo<(u64, i32), Option<LazyScreen>>,
    /// Four tone colors from the last requested mass study.
    mass: Memo<MassViewKey, OnceCell<RgbaImage>>,
    analysis: Memo<(u64, MassOptions), MassAnalysis>,
}

impl GridCache {
    /// Whether an image is loaded.
    pub fn has_source(&self) -> bool {
        self.source.is_some()
    }

    /// Replaces the image and invalidates all caches without resetting versions.
    pub fn set_source(&mut self, image: impl Into<Arc<RgbaImage>>) {
        self.source = Some(image.into());
        self.composed.clear();
        self.grid.clear();
        self.dithered.clear();
        self.mass.clear();
        self.analysis.clear();
        self.screen.clear();
    }

    /// Exposure snapshot shared with the original-resolution export path.
    pub(crate) fn exposure_ids(&self) -> &[u64] {
        &self.composed.entry().expect("refreshed source").0
    }

    /// Current card placement when a source is loaded.
    pub(crate) fn placement(&self, settings: &Settings) -> Option<Placement> {
        Placement::new(self.source.as_ref()?.dimensions(), settings).ok()
    }

    /// Rebuilds the grid and requested preview pixels when their inputs change.
    /// Returns true when the dithered output or RGB offset changed.
    pub fn refresh(
        &mut self,
        edits: &Document,
        settings: &Settings,
        need_dither: bool,
        mass_options: &MassOptions,
        tones: Option<&[PaletteColor; 4]>,
    ) -> bool {
        let Some(source) = &self.source else {
            return false;
        };
        let Some(placement) = self.placement(settings) else {
            return false;
        };
        self.composed.update_distinct_by(
            |ids| edits.visible_exposure_ids().eq(ids.iter().copied()),
            || edits.visible_exposure_ids().collect(),
            || edits.compose(source),
        );
        let composed = self.composed.get().and_then(Option::as_ref);
        let source = composed.unwrap_or(source);
        self.grid.update(
            GridKey {
                placement,
                composed: composed.map(|_| self.composed.version()),
            },
            || placed_grid(source, placement, &[]),
        );
        let grid = self.grid.get().expect("processed grid");
        let (w, h) = grid.dimensions();
        let version = self.grid_version();
        if let Some(tones) = tones {
            self.analysis.update((version, mass_options.clone()), || {
                mass::mass_study(grid.as_raw(), w as usize, h as usize, mass_options)
                    .map(|study| {
                        Arc::new(MassGeometry {
                            study,
                            rings: OnceLock::new(),
                        })
                    })
                    .map_err(|error| (error, format!("mass study: {error}")))
            });
            self.mass.update(
                MassViewKey {
                    analysis: self.analysis.version(),
                    size: (w, h),
                    tones: *tones,
                },
                OnceCell::new,
            );
        }
        if !need_dither {
            return false;
        }
        let options = settings.options();
        self.dithered.update_by(
            |key| key.grid == version && key.options == options,
            || DitherKey {
                grid: version,
                options: options.clone(),
            },
            || {
                DitheredDots::new(
                    dither_grid(grid, placement, &options),
                    options.palette.clone(),
                )
            },
        );
        self.screen
            .update((self.dithered.version(), settings.rgb_blur), || {
                (settings.rgb_blur > 0)
                    .then(|| LazyScreen::new(placement, settings.rgb_blur as u32))
            })
    }

    pub(crate) fn blurred(&self) -> Option<BlurPreview<'_>> {
        Some(self.screen.get()?.as_ref()?.preview(self.dithered.get()?))
    }

    pub(crate) fn blurred_png(&self) -> Option<Arc<RgbaImage>> {
        Some(self.screen.get()?.as_ref()?.png(self.dithered.get()?))
    }

    /// Last mass image, current after a refresh that requested it.
    pub fn mass(&self) -> Option<&RgbaImage> {
        let (key, image) = self.mass.entry()?;
        let (w, h) = key.size;
        Some(image.get_or_init(|| {
            match self.mass_geometry() {
                Some(geometry) => RgbaImage::from_raw(
                    w,
                    h,
                    geometry.study.rgba(w as usize, h as usize, &key.tones),
                )
                .expect("mass grid dimensions"),
                None => {
                    let [r, g, b] = key.tones[0].rgb;
                    RgbaImage::from_pixel(w, h, Rgba([r, g, b, 255]))
                }
            }
        }))
    }

    pub(crate) fn mass_geometry(&self) -> Option<&Arc<MassGeometry>> {
        self.analysis.get()?.as_ref().ok()
    }

    /// Error and status text from the last mass build, cleared on success.
    pub fn mass_error(&self) -> Option<(&MassError, &str)> {
        self.analysis
            .get()?
            .as_ref()
            .err()
            .map(|(error, text)| (error, text.as_str()))
    }

    /// Number of mass builds for preview cache invalidation.
    pub fn mass_version(&self) -> u64 {
        self.mass.version()
    }

    /// The composed card image that is shown as Original and dithered.
    pub fn grid(&self) -> Option<&RgbaImage> {
        self.grid.get()
    }

    /// Number of grid builds, so preview caches can tell when the grid changed.
    pub fn grid_version(&self) -> u64 {
        self.grid.version()
    }

    /// Indices from the last dither, `None` before the first. They match the
    /// current grid only after a refresh that requested dithering.
    pub fn dithered(&self) -> Option<&Vec<u8>> {
        self.dithered.get().map(|dots| &dots.indices)
    }
}

/// Places the oriented source on the dot grid using preview geometry.
pub(crate) fn placed_grid(
    source: &RgbaImage,
    placement: Placement,
    maps: &[ExposureMap],
) -> RgbaImage {
    let paper = || RgbaImage::from_pixel(placement.width, placement.height, Rgba([255; 4]));
    if placement.aw == 0 {
        return paper();
    }
    let (x0, y0, x1, y1) = placement.covered();
    let left = (i64::from(x0) - placement.x) as u32;
    let top = (i64::from(y0) - placement.y) as u32;
    let resized = resize_region(source, placement, maps, (left, top, x1 - x0, y1 - y0));
    if resized.dimensions() == (placement.width, placement.height) {
        return resized;
    }
    let mut grid = paper();
    imageops::replace(
        &mut grid,
        &resized,
        i64::from(placement.inset + x0),
        i64::from(placement.inset + y0),
    );
    grid
}

/// Dithers covered dots and fills uncovered dots with paper.
pub(crate) fn dither_grid(grid: &RgbaImage, placement: Placement, options: &Options) -> Vec<u8> {
    let (x0, y0, x1, y1) = placement.covered();
    if (x1 - x0, y1 - y0) == grid.dimensions() {
        return dither::dither(
            grid.as_raw(),
            grid.width() as usize,
            grid.height() as usize,
            options,
        );
    }
    let paper = (options.palette.len() - 1) as u8;
    let mut indices = vec![paper; (placement.width * placement.height) as usize];
    if placement.aw > 0 {
        let area = imageops::crop_imm(
            grid,
            placement.inset,
            placement.inset,
            placement.aw,
            placement.ah,
        )
        .to_image();
        let pixels = dither::dither(
            area.as_raw(),
            placement.aw as usize,
            placement.ah as usize,
            options,
        );
        let (x0, x1) = (x0 as usize, x1 as usize);
        for y in y0..y1 {
            let src = (y * placement.aw) as usize;
            let dst = ((y + placement.inset) * placement.width + placement.inset) as usize;
            indices[dst + x0..dst + x1].copy_from_slice(&pixels[src + x0..src + x1]);
        }
    }
    indices
}

// Only sample visible output pixels to keep extreme source aspect ratios affordable.
fn resize_region(
    source: &RgbaImage,
    placement: Placement,
    maps: &[ExposureMap],
    region: (u32, u32, u32, u32),
) -> RgbaImage {
    let (left, top, width, height) = region;
    let size = (placement.sw, placement.sh);
    let (w, h) = source.dimensions();
    let oriented = if placement.rotation.swaps_axes() {
        (h, w)
    } else {
        (w, h)
    };
    let resized_area = u64::from(size.0) * u64::from(size.1);
    let visible_area = u64::from(width) * u64::from(height);
    if maps.is_empty()
        && resized_area <= crate::settings::MAX_DOTS
        && resized_area <= 2 * visible_area
    {
        let mut rotated = placement.rotation.apply(source);
        if placement.flip {
            imageops::flip_horizontal_in_place(rotated.to_mut());
        }
        if size == oriented {
            return imageops::crop_imm(&*rotated, left, top, width, height).to_image();
        }
        let resized = imageops::resize(&*rotated, size.0, size.1, imageops::FilterType::Triangle);
        return imageops::crop_imm(&resized, left, top, width, height).to_image();
    }
    let mut expose = original_exposure(maps, (w, h));
    let mut sample = |x, y| {
        let x = if placement.flip {
            oriented.0 - 1 - x
        } else {
            x
        };
        let (x, y) = match placement.rotation {
            Rotation::R0 => (x, y),
            Rotation::R90 => (y, h - 1 - x),
            Rotation::R180 => (w - 1 - x, h - 1 - y),
            Rotation::R270 => (w - 1 - y, x),
        };
        let mut pixel = *source.get_pixel(x, y);
        expose(&mut pixel, x, y);
        pixel
    };
    if size == oriented {
        return RgbaImage::from_fn(width, height, |x, y| sample(left + x, top + y));
    }
    triangle_region(oriented, size, region, sample)
}

// Keep the same separable Triangle weights and float precision as the image filter.
fn triangle_region(
    source: (u32, u32),
    size: (u32, u32),
    region: (u32, u32, u32, u32),
    mut sample: impl FnMut(u32, u32) -> Rgba<u8>,
) -> RgbaImage {
    let (left, top, width, height) = region;
    if width == 0 || height == 0 {
        return RgbaImage::new(width, height);
    }
    // The vertical pass only needs columns touched by the horizontal filter.
    let (first, _) = triangle_weights(source.0, size.0, left);
    let (last, weights) = triangle_weights(source.0, size.0, left + width - 1);
    let span = last - first + weights.len() as u32;
    let mut intermediate = image::Rgba32FImage::new(span, height);
    for (y, row) in intermediate
        .as_flat_samples_mut()
        .samples
        .chunks_exact_mut(span as usize * 4)
        .enumerate()
    {
        let (start, weights) = triangle_weights(source.1, size.1, y as u32 + top);

        for (i, weight) in weights.into_iter().enumerate() {
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let input = sample(first + x as u32, start + i as u32);
                for c in 0..4 {
                    pixel[c] += f32::from(input[c]) * weight;
                }
            }
        }
    }
    let mut output = RgbaImage::new(width, height);
    for x in 0..width {
        let (start, weights) = triangle_weights(source.0, size.0, left + x);
        for y in 0..height {
            let mut pixel = [0.0; 4];
            for (i, weight) in weights.iter().enumerate() {
                let input = intermediate.get_pixel(start - first + i as u32, y);
                for c in 0..4 {
                    pixel[c] += input[c] * weight;
                }
            }
            output.put_pixel(
                x,
                y,
                image::Rgba(pixel.map(|v| v.clamp(0.0, 255.0).round() as u8)),
            );
        }
    }
    output
}

fn triangle_weights(input: u32, output: u32, position: u32) -> (u32, Vec<f32>) {
    let ratio = input as f32 / output as f32;
    let support = ratio.max(1.0);
    let center = (position as f32 + 0.5) * ratio;
    let start = ((center - support).floor() as i64).clamp(0, i64::from(input) - 1) as u32;
    let end =
        ((center + support).ceil() as i64).clamp(i64::from(start) + 1, i64::from(input)) as u32;
    let center = center - 0.5;
    let mut weights: Vec<_> = (start..end)
        .map(|i| (1.0 - ((i as f32 - center) / support).abs()).max(0.0))
        .collect();
    let sum: f32 = weights.iter().sum();
    for w in &mut weights {
        *w /= sum;
    }
    (start, weights)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{document::Document, settings::Rotation};

    #[test]
    #[ignore = "release timing benchmark"]
    fn bench_rgb_blur() {
        use std::{hint::black_box, time::Instant};
        for (w, h) in [(250, 450), (1024, 1024), (2000, 2000)] {
            let settings = Settings::for_pixels(w, h);
            let placement = Placement::new((w, h), &settings).unwrap();
            for hex in [&["#000", "#fff"][..], &["#613", "#f82", "#293", "#fff"][..]] {
                let palette = crate::settings::build_palette(hex).unwrap();
                let indices: Vec<_> = (0..w * h)
                    .map(|i| ((i.wrapping_mul(2654435761) >> 16) as usize % palette.len()) as u8)
                    .collect();
                let mut times = Vec::new();
                for _ in 0..31 {
                    let start = Instant::now();
                    black_box(screen_dots(
                        black_box(&indices),
                        placement,
                        black_box(&palette),
                        black_box(1),
                    ));
                    times.push(start.elapsed());
                }
                times.sort_unstable();
                eprintln!("{w}x{h} {} colors {:?}", palette.len(), times[15]);
            }
        }
    }

    fn cache(source: RgbaImage) -> GridCache {
        GridCache {
            source: Some(source.into()),
            ..GridCache::default()
        }
    }

    fn empty_edits(cache: &GridCache) -> Document {
        let source = cache.source.as_ref().unwrap();
        Document::new(source.width(), source.height())
    }

    fn refresh_empty(
        cache: &mut GridCache,
        settings: &Settings,
        dithered: bool,
        mass: bool,
    ) -> bool {
        let edits = empty_edits(cache);
        cache.refresh(
            &edits,
            settings,
            dithered,
            &MassOptions::default(),
            mass.then_some(&mass::MONO),
        )
    }

    #[test]
    fn edits_rebuild_grid_and_indices_only_when_revision_changes() {
        use crate::document::STOP;

        let source = RgbaImage::from_pixel(8, 8, Rgba([100, 100, 100, 255]));
        let mut cache = cache(source.clone());
        let mut edits = empty_edits(&cache);
        let settings = Settings::for_pixels(8, 8);
        let options = MassOptions::default();
        assert!(cache.refresh(&edits, &settings, true, &options, None));
        assert_eq!(cache.grid(), Some(&source));
        let before = cache.grid_version();
        let indices = cache.dithered().unwrap().clone();
        edits.add_layer("Exposure".into());
        assert!(!cache.refresh(&edits, &settings, true, &options, None));
        assert_eq!(cache.grid_version(), before);
        let before_stroke = edits.layers()[0].exposure.clone();
        edits.paint(0, |map| map.add(0, 0, STOP));
        edits.commit_stroke(0, before_stroke);
        assert!(cache.refresh(&edits, &settings, true, &options, None));
        assert!(cache.grid_version() > before);
        assert_ne!(cache.dithered().unwrap(), &indices);
        assert_eq!(
            cache.grid().unwrap().get_pixel(0, 0).0,
            [200, 200, 200, 255]
        );
        let versions = (
            cache.composed.version(),
            cache.grid_version(),
            cache.dithered.version(),
        );
        assert!(!cache.refresh(&edits, &settings, true, &options, None));
        assert_eq!(
            versions,
            (
                cache.composed.version(),
                cache.grid_version(),
                cache.dithered.version()
            )
        );
        assert!(edits.undo(0));
        assert!(cache.refresh(&edits, &settings, true, &options, None));
        assert_eq!(cache.grid(), Some(&source));
        assert_eq!(cache.dithered(), Some(&indices));
        cache.set_source(RgbaImage::from_pixel(8, 8, Rgba([50, 50, 50, 255])));
        assert!(cache.composed.get().is_none());
        assert!(cache.refresh(&edits, &settings, true, &options, None));
        assert_eq!(cache.grid().unwrap().get_pixel(0, 0).0, [50, 50, 50, 255]);
    }

    #[test]
    fn replacing_document_rebuilds_composition_without_setting_source() {
        use crate::document::STOP;

        let source = RgbaImage::from_pixel(8, 8, Rgba([100, 100, 100, 255]));
        let mut cache = cache(source);
        let settings = Settings::for_pixels(8, 8);
        let options = MassOptions::default();
        let mut edits = empty_edits(&cache);
        edits.add_layer("Exposure".into());
        edits.paint(0, |map| map.add(0, 0, STOP));
        assert!(cache.refresh(&edits, &settings, true, &options, None));
        assert_eq!(
            cache.grid().unwrap().get_pixel(0, 0).0,
            [200, 200, 200, 255]
        );

        let mut replacement = empty_edits(&cache);
        replacement.add_layer("Exposure".into());
        replacement.paint(0, |map| map.add(0, 0, -STOP));

        assert!(cache.refresh(&replacement, &settings, true, &options, None));
        assert_eq!(cache.grid().unwrap().get_pixel(0, 0).0, [50, 50, 50, 255]);
    }

    #[test]
    fn empty_layers_above_edits_keep_grid_and_dither_versions() {
        use crate::document::STOP;

        let mut cache = cache(RgbaImage::from_pixel(8, 8, Rgba([100, 100, 100, 255])));
        let mut edits = empty_edits(&cache);
        let settings = Settings::for_pixels(8, 8);
        let options = MassOptions::default();
        edits.add_layer("Exposure".into());
        let before_stroke = edits.layers()[0].exposure.clone();
        edits.paint(0, |map| map.add(0, 0, STOP));
        edits.commit_stroke(0, before_stroke);
        assert!(cache.refresh(&edits, &settings, true, &options, None));
        let grid_version = cache.grid_version();
        let dither_version = cache.dithered.version();
        let composed_generation = cache.composed.version();

        edits.add_layer("Empty".into());
        assert!(!cache.refresh(&edits, &settings, true, &options, None));
        assert_eq!(cache.grid_version(), grid_version);
        assert_eq!(cache.dithered.version(), dither_version);
        assert_eq!(cache.composed.version(), composed_generation);

        edits.set_visible(1, false);
        assert!(!cache.refresh(&edits, &settings, true, &options, None));
        assert_eq!(cache.grid_version(), grid_version);
        assert_eq!(cache.dithered.version(), dither_version);
        assert_eq!(cache.composed.version(), composed_generation);

        edits.select(Some(0));
        edits.paint(0, |map| map.add(1, 0, STOP));
        assert!(cache.refresh(&edits, &settings, true, &options, None));
        assert!(cache.grid_version() > grid_version);
        assert!(cache.dithered.version() > dither_version);
        assert!(cache.composed.version() > composed_generation);
        assert_eq!(
            cache.grid().unwrap().get_pixel(1, 0).0,
            [200, 200, 200, 255]
        );
    }

    #[test]
    fn inverse_placement_matches_coordinate_pixels_for_every_orientation_and_crop() {
        let source = RgbaImage::from_fn(30, 20, |x, y| Rgba([x as u8, y as u8, 0, 255]));
        for rotation in [Rotation::R0, Rotation::R90, Rotation::R180, Rotation::R270] {
            for flip in [false, true] {
                for (zoom, pan_x, pan_y) in [(100, 0, 0), (175, 65, -40), (60, -30, 55)] {
                    let settings = Settings {
                        rotation,
                        flip,
                        zoom,
                        pan_x,
                        pan_y,
                        margin: 4,
                        ..Settings::default()
                    };
                    let mut cache = cache(source.clone());
                    refresh_empty(&mut cache, &settings, false, false);
                    let p = cache.placement(&settings).unwrap();
                    let (x0, y0, x1, y1) = p.covered();
                    for (x, y, pixel) in cache.grid().unwrap().enumerate_pixels() {
                        let mapped =
                            p.source_point((f64::from(x), f64::from(y)), source.dimensions());
                        let covered = x >= p.inset + x0
                            && x < p.inset + x1
                            && y >= p.inset + y0
                            && y < p.inset + y1;
                        assert_eq!(mapped.is_some(), covered);
                        if let Some((sx, sy)) = mapped {
                            assert!(
                                (sx - f64::from(pixel[0])).abs() <= 1.0,
                                "{rotation:?} {flip} {x},{y}: {sx} {pixel:?}"
                            );
                            assert!((sy - f64::from(pixel[1])).abs() <= 1.0);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn image_card_preserves_every_source_pixel_at_each_rotation() {
        for (w, h) in [(30, 20), (1, 2)] {
            let source = RgbaImage::from_fn(w, h, |x, y| Rgba([x as u8, y as u8, 0, 255]));
            for rotation in [Rotation::R0, Rotation::R90, Rotation::R180, Rotation::R270] {
                let settings = Settings {
                    rotation,
                    ..Settings::default()
                };
                let mut cache = cache(source.clone());
                refresh_empty(&mut cache, &settings, false, false);
                assert_eq!(cache.grid().unwrap(), rotation.apply(&source).as_ref());
            }
        }
    }

    #[test]
    fn flip_mirrors_rotated_pixels_before_cover_and_pan() {
        let source = RgbaImage::from_fn(16, 12, |x, y| Rgba([x as u8, y as u8, 0, 255]));
        for rotation in [Rotation::R0, Rotation::R90] {
            for cropped in [false, true] {
                let (width, height) = match (rotation, cropped) {
                    (_, true) => (8, 8),
                    (Rotation::R0, false) => (16, 12),
                    _ => (12, 16),
                };
                let settings = Settings {
                    rotation,
                    flip: true,
                    zoom: if cropped { 150 } else { 100 },
                    pan_x: if cropped { 100 } else { 0 },
                    pan_y: if cropped { -100 } else { 0 },
                    ..Settings::for_pixels(width, height)
                };
                let mut cache = cache(source.clone());
                refresh_empty(&mut cache, &settings, false, false);
                let grid = cache.grid().unwrap();
                for y in 0..height {
                    for x in 0..width {
                        let (sx, sy) = match rotation {
                            Rotation::R0 => (width - 1 - x, y),
                            _ => (y, x + if cropped { 4 } else { 0 }),
                        };
                        assert_eq!(grid.get_pixel(x, y), source.get_pixel(sx, sy));
                    }
                }
            }
        }
    }

    #[test]
    fn margins_and_uncovered_pixels_stay_paper_despite_tone_and_palette() {
        let mut settings = Settings {
            margin: 10,
            zoom: 50,
            ..Settings::for_pixels(12, 12)
        };
        settings.palette = crate::settings::Palette::custom(&["#123", "#fed"]);
        settings.tone.brightness = -0.5;
        settings.tone.contrast = 1.0;
        let mut cache = cache(RgbaImage::from_pixel(10, 10, Rgba([0, 0, 0, 255])));
        assert!(refresh_empty(&mut cache, &settings, true, false));
        let p = cache.placement(&settings).unwrap();
        assert_eq!(
            (p.inset, p.aw, p.ah, p.sw, p.sh, p.x, p.y),
            (1, 10, 10, 5, 5, 3, 3)
        );
        let grid = cache.grid().unwrap();
        let area = imageops::crop_imm(grid, p.inset, p.inset, p.aw, p.ah).to_image();
        let dithered_area = dither::dither(area.as_raw(), 10, 10, &settings.options());
        for y in 0..12 {
            for x in 0..12 {
                let covered = (4..9).contains(&x) && (4..9).contains(&y);
                assert_eq!(
                    grid.get_pixel(x, y).0,
                    if covered { [0, 0, 0, 255] } else { [255; 4] }
                );
                let expected = if covered {
                    dithered_area[((y - 1) * 10 + x - 1) as usize]
                } else {
                    1
                };
                assert_eq!(cache.dithered().unwrap()[(y * 12 + x) as usize], expected);
            }
        }
        settings.margin = 100;
        assert!(refresh_empty(&mut cache, &settings, true, false));
        assert!(cache.grid().unwrap().pixels().all(|p| p.0 == [255; 4]));
        assert!(cache.dithered().unwrap().iter().all(|&i| i == 1));
        settings.palette = crate::settings::Palette::custom(&["#000", "#777", "#fff"]);
        let version = cache.grid_version();
        assert!(refresh_empty(&mut cache, &settings, true, false));
        assert_eq!(cache.grid_version(), version);
        assert!(cache.dithered().unwrap().iter().all(|&i| i == 2));
    }

    #[test]
    fn clipped_exposure_matches_composing_the_original_before_placement() {
        let source = RgbaImage::from_fn(83, 57, |x, y| {
            Rgba([x as u8, y as u8, (x * 11 + y * 37) as u8, (x + y) as u8])
        });
        let mut map = ExposureMap::new(41, 28);
        let mut second = ExposureMap::new(41, 28);
        for y in 0..28 {
            for x in 0..41 {
                map.add(x, y, (x as i16 - y as i16) * 16);
                second.add(x, y, y as i16 * 4);
            }
        }
        let exposed = RgbaImage::from_fn(83, 57, |x, y| {
            let px = (2 * x + 1) * 41 / 166;
            let py = (2 * y + 1) * 28 / 114;
            let factor = ((map.get(px, py) + second.get(px, py)) as f32 / 256.0).exp2();
            let mut pixel = *source.get_pixel(x, y);
            for channel in &mut pixel.0[..3] {
                *channel = (f32::from(*channel) * factor).round().clamp(0.0, 255.0) as u8;
            }
            pixel
        });
        let maps = [map, second];
        for rotation in [Rotation::R0, Rotation::R90, Rotation::R180, Rotation::R270] {
            for flip in [false, true] {
                let mut oriented = rotation.apply(&exposed);
                if flip {
                    imageops::flip_horizontal_in_place(oriented.to_mut());
                }
                for size in [oriented.dimensions(), (53, 47), (177, 125)] {
                    let settings = Settings {
                        rotation,
                        flip,
                        ..Settings::default()
                    };
                    let mut placement = Placement::new((41, 28), &settings).unwrap();
                    (placement.sw, placement.sh) = size;
                    let full = imageops::resize(
                        &*oriented,
                        size.0,
                        size.1,
                        imageops::FilterType::Triangle,
                    );
                    for (x, y) in [(0, 0), (17, 13), (size.0 - 8, size.1 - 7)] {
                        assert_eq!(
                            resize_region(&source, placement, &maps, (x, y, 8, 7)),
                            imageops::crop_imm(&full, x, y, 8, 7).to_image()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn clipped_triangle_matches_full_resize_exactly() {
        for (iw, ih) in [(1, 9), (9, 1), (17, 13), (8, 8)] {
            let source = RgbaImage::from_fn(iw, ih, |x, y| {
                Rgba([
                    (x * 19 + y * 7) as u8,
                    (x * 31 + y * 23) as u8,
                    (x * 11 + y * 37) as u8,
                    (x * 43 + y * 17) as u8,
                ])
            });
            for size in [(3, 5), (25, 27), (8, 8), (101, 2)] {
                let expected =
                    imageops::resize(&source, size.0, size.1, imageops::FilterType::Triangle);
                for (x, y, w, h) in [(0, 0, size.0, size.1), (1, 1, size.0 - 2, size.1 - 1)] {
                    assert_eq!(
                        triangle_region(source.dimensions(), size, (x, y, w, h), |x, y| *source
                            .get_pixel(x, y)),
                        imageops::crop_imm(&expected, x, y, w, h).to_image(),
                        "{iw}x{ih} -> {size:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn extreme_source_aspect_uses_bounded_resize() {
        let mut settings = Settings {
            zoom: 400,
            card: crate::settings::Card::from_id("business-portrait"),
            ..Settings::default()
        };
        for source in [
            RgbaImage::from_pixel(1024, 1, Rgba([0, 0, 0, 255])),
            RgbaImage::from_pixel(1, 1024, Rgba([0, 0, 0, 255])),
        ] {
            let mut cache = cache(source);
            settings.pan_x = 100;
            settings.pan_y = -100;
            assert!(refresh_empty(&mut cache, &settings, true, false));
            assert_eq!(cache.grid().unwrap().dimensions(), (250, 450));
            assert!(cache.dithered().unwrap().iter().all(|&i| i == 0));
        }
    }

    #[test]
    fn mass_raster_and_svg_contours_are_built_by_their_consumers() {
        use crate::{app::App, ui, view::View};
        use ratatui::{Terminal, backend::TestBackend, layout::Rect};
        use rthid_io::io::Job;

        let mut app = App::new(
            Some(("source.png".into(), RgbaImage::new(16, 12))),
            None,
            Some("mass.svg".into()),
            None,
            Default::default(),
        );
        app.view.mass_minimap = false;
        let layout = ui::layout(Rect::new(0, 0, 80, 24), 0);
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let mut renderer = ui::Renderer::default();
        app.sync(layout.preview);
        let frame = terminal
            .draw(|f| ui::draw(f, &app, &layout, &mut renderer))
            .unwrap();
        ui::log_minimap(
            renderer.glyphs,
            &app,
            &mut std::io::sink(),
            &frame,
            &app.geometry(layout.preview),
        )
        .unwrap();
        let geometry = Arc::clone(app.grid_cache.mass_geometry().unwrap());
        assert!(geometry.rings.get().is_none());
        assert!(app.grid_cache.mass.get().unwrap().get().is_none());

        let (Job::Export { write, .. }, _) = app.take_jobs().pop().unwrap() else {
            panic!("missing SVG")
        };
        write(&mut tempfile::tempfile().unwrap()).unwrap();
        assert!(geometry.rings.get().is_some());
        assert!(app.grid_cache.mass.get().unwrap().get().is_none());

        app.view.mode = View::Mass;
        app.view.mass_tones = Some(mass::WARM);
        app.sync(layout.preview);
        assert!(Arc::ptr_eq(
            &geometry,
            app.grid_cache.mass_geometry().unwrap()
        ));
        assert!(app.grid_cache.mass.get().unwrap().get().is_none());
        terminal
            .draw(|f| ui::draw(f, &app, &layout, &mut renderer))
            .unwrap();
        assert!(app.grid_cache.mass.get().unwrap().get().is_some());
    }

    #[test]
    fn mass_cache_tracks_grid_options_and_tones() {
        let mut cache = GridCache::default();
        let mut settings = Settings::for_pixels(8, 12);
        let mut options = MassOptions::default();
        cache.set_source(RgbaImage::new(8, 4));
        cache.refresh(&empty_edits(&cache), &settings, false, &options, None);
        assert!(cache.mass().is_none());
        for (tones, expected) in [(mass::MONO, 1), (mass::MONO, 1), (mass::WARM, 2)] {
            assert!(!cache.refresh(
                &empty_edits(&cache),
                &settings,
                false,
                &options,
                Some(&tones)
            ));
            assert_eq!(cache.mass_version(), expected);
            assert_eq!(cache.mass().unwrap().dimensions(), (8, 12));
            assert_eq!(cache.mass().unwrap().get_pixel(0, 0).0[..3], tones[0].rgb);
        }
        options.invert = true;
        cache.refresh(
            &empty_edits(&cache),
            &settings,
            false,
            &options,
            Some(&mass::WARM),
        );
        assert_eq!(cache.mass_version(), 3);
        settings.rotation = Rotation::R90;
        cache.refresh(
            &empty_edits(&cache),
            &settings,
            false,
            &options,
            Some(&mass::WARM),
        );
        assert_eq!(cache.mass_version(), 4);
        assert_eq!(cache.mass().unwrap().dimensions(), (8, 12));
        assert!(cache.dithered().is_none());
        cache.set_source(RgbaImage::new(2, 3));
        assert!(cache.mass().is_none());
        cache.refresh(
            &empty_edits(&cache),
            &settings,
            false,
            &options,
            Some(&mass::WARM),
        );
        assert_eq!(cache.mass_version(), 5);
    }

    #[test]
    fn mass_study_uses_the_composed_card_including_paper() {
        let settings = Settings {
            margin: 10,
            zoom: 50,
            ..Settings::for_pixels(16, 12)
        };
        let mut cache = cache(RgbaImage::from_pixel(16, 12, Rgba([0, 0, 0, 255])));
        let options = MassOptions::default();
        cache.refresh(
            &empty_edits(&cache),
            &settings,
            false,
            &options,
            Some(&mass::WARM),
        );
        let grid = cache.grid().unwrap();
        assert_eq!(grid.dimensions(), (16, 12));
        assert_eq!(grid.get_pixel(0, 0).0, [255; 4]);
        assert_eq!(grid.get_pixel(8, 6).0, [0, 0, 0, 255]);
        let study = mass::mass_study(grid.as_raw(), 16, 12, &options).unwrap();
        assert_eq!(
            cache.mass().unwrap().as_raw(),
            &study.rgba(16, 12, &mass::WARM)
        );
    }

    #[test]
    fn invalid_mass_options_use_the_background_tone_and_clear_error_on_success() {
        let mut cache = GridCache {
            source: Some(RgbaImage::new(3, 2).into()),
            ..GridCache::default()
        };
        let options = MassOptions {
            sigma: -1.0,
            ..MassOptions::default()
        };
        cache.refresh(
            &empty_edits(&cache),
            &Settings::for_pixels(8, 8),
            false,
            &options,
            Some(&mass::MONO),
        );
        let image = cache.mass().unwrap();
        assert_eq!(image.dimensions(), (8, 8));
        assert!(image.pixels().all(|p| p.0 == [245, 245, 242, 255]));
        assert_eq!(
            cache.mass_error().map(|(error, _)| error),
            Some(&MassError::InvalidSigma { sigma: -1.0 })
        );
        assert_eq!(cache.mass_version(), 1);
        cache.refresh(
            &empty_edits(&cache),
            &Settings::for_pixels(8, 8),
            false,
            &options,
            Some(&mass::MONO),
        );
        assert_eq!(
            cache.mass_error().map(|(error, _)| error),
            Some(&MassError::InvalidSigma { sigma: -1.0 })
        );
        assert_eq!(cache.mass_version(), 1);
        refresh_empty(&mut cache, &Settings::for_pixels(8, 8), false, true);
        assert!(cache.mass_error().is_none());
        assert_eq!(cache.mass_version(), 2);
    }
}
