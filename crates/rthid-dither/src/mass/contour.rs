use super::MassStudy;

/// One closed ring of cell corner vertices.
///
/// Outer rings run clockwise on screen (where y increases downward), while hole rings run
/// counterclockwise. The closing vertex is implicit: the last point connects to the first.
#[derive(Debug, Clone, PartialEq)]
pub struct Ring {
    /// Corner vertices, starting at the topmost-leftmost corner.
    pub points: Vec<[f64; 2]>,
    /// Whether this ring bounds a hole rather than a foreground component.
    pub hole: bool,
    /// Index of the enclosing ring in the same tier, if any.
    pub parent: Option<usize>,
}

impl MassStudy {
    /// Traces the base, shadow and accent masks into closed rings.
    ///
    /// Entry `k - 1` traces cells whose tone index is at least `k`. Foreground components
    /// use eight-connectivity and holes use four-connectivity, so rings may touch at a
    /// saddle corner but never cross.
    pub fn rings(&self) -> [Vec<Ring>; 3] {
        std::array::from_fn(|tier| {
            let mask: Vec<_> = self
                .indices
                .iter()
                .map(|&index| usize::from(index) > tier)
                .collect();
            trace_tier(&mask, self.w, self.h)
        })
    }
}

fn trace_tier(mask: &[bool], w: usize, h: usize) -> Vec<Ring> {
    // Record the ring on each vertical boundary as it is traced. Crossing it
    // again on a later scanline either enters the ring or returns to its parent.
    let mut boundary = vec![0; mask.len()];
    let mut rings: Vec<Ring> = Vec::new();
    for (y, row) in mask.chunks_exact(w).enumerate() {
        let mut inside = None;
        let mut previous = false;
        for (x, &foreground) in row.iter().enumerate() {
            if previous == foreground {
                continue;
            }
            previous = foreground;
            let cell = y * w + x;
            if let Some(index) = usize::checked_sub(boundary[cell], 1) {
                inside = if inside == Some(index) {
                    rings[index].parent
                } else {
                    Some(index)
                };
                continue;
            }
            let points = trace_ring(mask, w, h, cell, !foreground);
            let index = rings.len();
            for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
                let x = a[0] as usize;
                if a[0] == b[0] && x < w {
                    let (ay, by) = (a[1] as usize, b[1] as usize);
                    for y in ay.min(by)..ay.max(by) {
                        boundary[y * w + x] = index + 1;
                    }
                }
            }
            rings.push(Ring {
                points,
                hole: !foreground,
                parent: inside,
            });
            inside = Some(index);
        }
    }
    rings
}

#[derive(Clone, Copy, PartialEq)]
enum Direction {
    East,
    South,
    West,
    North,
}

impl Direction {
    fn left(self) -> Self {
        match self {
            Self::East => Self::North,
            Self::South => Self::East,
            Self::West => Self::South,
            Self::North => Self::West,
        }
    }

    fn right(self) -> Self {
        match self {
            Self::East => Self::South,
            Self::South => Self::West,
            Self::West => Self::North,
            Self::North => Self::East,
        }
    }

    fn step(self, x: &mut isize, y: &mut isize) {
        match self {
            Self::East => *x += 1,
            Self::South => *y += 1,
            Self::West => *x -= 1,
            Self::North => *y -= 1,
        }
    }
}

fn trace_ring(mask: &[bool], w: usize, h: usize, first: usize, hole: bool) -> Vec<[f64; 2]> {
    let start = ((first % w) as isize, (first / w) as isize);
    let start_direction = if hole {
        Direction::South
    } else {
        Direction::East
    };
    let (mut x, mut y) = start;
    let mut direction = start_direction;
    let mut points = vec![[x as f64, y as f64]];
    direction.step(&mut x, &mut y);

    loop {
        let (left, right) = adjacent_cells(x, y, direction);
        // Connectivity labels are unnecessary here: the 8/4 component pairing makes the
        // crack rule's target-label predicate equivalent to the plain foreground mask.
        let next = if cell(mask, w, h, left) {
            direction.left()
        } else if cell(mask, w, h, right) {
            direction
        } else {
            direction.right()
        };
        if (x, y) == start && next == start_direction {
            break;
        }
        if next != direction {
            points.push([x as f64, y as f64]);
        }
        next.step(&mut x, &mut y);
        direction = next;
    }
    points
}

fn adjacent_cells(x: isize, y: isize, direction: Direction) -> ((isize, isize), (isize, isize)) {
    match direction {
        Direction::East => ((x, y - 1), (x, y)),
        Direction::South => ((x, y), (x - 1, y)),
        Direction::West => ((x - 1, y), (x - 1, y - 1)),
        Direction::North => ((x - 1, y - 1), (x, y - 1)),
    }
}

fn cell(mask: &[bool], w: usize, h: usize, (x, y): (isize, isize)) -> bool {
    x >= 0 && y >= 0 && x < w as isize && y < h as isize && mask[y as usize * w + x as usize]
}

/// Rasterizes three contour tiers into row-major tone indices at an integer scale.
///
/// Each tier uses an even-odd fill and is intersected with the tier below it. A zero
/// dimension or scale returns an empty buffer.
///
/// # Panics
///
/// Panics if the scaled output dimensions or their product overflow `usize`.
#[track_caller]
pub fn rasterize(tiers: &[Vec<Ring>; 3], w: usize, h: usize, scale: usize) -> Vec<u8> {
    if w == 0 || h == 0 || scale == 0 {
        return Vec::new();
    }
    let Some(out_w) = w.checked_mul(scale) else {
        panic!("output width {w} * scale {scale} exceeds usize");
    };
    let Some(out_h) = h.checked_mul(scale) else {
        panic!("output height {h} * scale {scale} exceeds usize");
    };
    let Some(len) = out_w.checked_mul(out_h) else {
        panic!("output {out_w}x{out_h} exceeds {} bytes", usize::MAX);
    };
    let mut out = vec![0; len];
    let scale = scale as f64;

    // Coincident crossings cancel under even-odd fill. Set bits enumerate the
    // remaining boundaries in x order without sorting or revisiting other rows.
    let stride = out_w.div_ceil(64);
    let mut boundaries = vec![0u64; stride * out_h];
    'tiers: for (tier, rings) in tiers.iter().enumerate() {
        if rings.is_empty() {
            continue;
        }
        for ring in rings {
            for (&[x0, y0], &[x1, y1]) in ring.points.iter().zip(ring.points.iter().cycle().skip(1))
            {
                if y0 == y1 {
                    continue;
                }
                let (x0, y0, x1, y1) = (x0 * scale, y0 * scale, x1 * scale, y1 * scale);
                // Preserve total ordering of NaN crossings for extreme user-supplied geometry.
                if ![x0, y0, x1, y1].iter().all(|v| v.is_finite())
                    || !((x1 - x0) * (y1 - y0)).is_finite()
                {
                    boundaries.fill(0);
                    rasterize_extreme(rings, &mut out, out_w, scale, tier as u8);
                    continue 'tiers;
                }
                let row = |y: f64| ((y - 0.5).ceil() as usize).min(out_h);
                let (a, b) = (row(y0), row(y1));
                for y in a.min(b)..a.max(b) {
                    let yc = y as f64 + 0.5;
                    let crossing = x0 + (yc - y0) * (x1 - x0) / (y1 - y0);
                    let x = (crossing - 0.5).ceil() as usize;
                    if x < out_w {
                        boundaries[y * stride + x / 64] ^= 1 << (x % 64);
                    }
                }
            }
        }
        for (row, bits) in out
            .chunks_exact_mut(out_w)
            .zip(boundaries.chunks_exact_mut(stride))
        {
            let mut start = None;
            for (i, word) in bits.iter_mut().enumerate() {
                let mut toggles = std::mem::take(word);
                while toggles != 0 {
                    let x = i * 64 + toggles.trailing_zeros() as usize;
                    if let Some(left) = start.take() {
                        paint(&mut row[left..x], tier as u8);
                    } else {
                        start = Some(x);
                    }
                    toggles &= toggles - 1;
                }
            }
            if let Some(left) = start {
                paint(&mut row[left..], tier as u8);
            }
        }
    }
    out
}

fn paint(span: &mut [u8], tier: u8) {
    if tier == 0 {
        span.fill(1);
    } else {
        for pixel in span {
            *pixel += u8::from(*pixel == tier);
        }
    }
}

fn rasterize_extreme(rings: &[Ring], out: &mut [u8], w: usize, scale: f64, tier: u8) {
    let edges: Vec<_> = rings
        .iter()
        .flat_map(|ring| ring.points.iter().zip(ring.points.iter().cycle().skip(1)))
        .filter(|(a, b)| a[1] != b[1])
        .map(|(&[x0, y0], &[x1, y1])| [x0 * scale, y0 * scale, x1 * scale, y1 * scale])
        .collect();
    let mut crossings = Vec::new();
    for (y, row) in out.chunks_exact_mut(w).enumerate() {
        let yc = y as f64 + 0.5;
        crossings.clear();
        for &[x0, y0, x1, y1] in &edges {
            if (y0 <= yc) != (y1 <= yc) {
                crossings.push(x0 + (yc - y0) * (x1 - x0) / (y1 - y0));
            }
        }
        crossings.sort_by(f64::total_cmp);
        for &[a, b] in crossings.as_chunks::<2>().0 {
            let column = |x: f64| ((x - 0.5).ceil() as usize).min(w);
            if let Some(span) = row.get_mut(column(a)..column(b)) {
                paint(span, tier);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn study(rows: &[&str]) -> MassStudy {
        let w = rows.first().map_or(0, |row| row.len());
        assert!(rows.iter().all(|row| row.len() == w));
        MassStudy {
            indices: rows
                .iter()
                .flat_map(|row| row.bytes().map(|byte| byte - b'0'))
                .collect(),
            w,
            h: rows.len(),
            ellipses: Vec::new(),
        }
    }

    #[test]
    fn square_has_four_corners() {
        let rings = study(&["11", "11"]).rings();
        assert_eq!(
            rings[0],
            [Ring {
                points: vec![[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]],
                hole: false,
                parent: None,
            }]
        );
    }

    #[test]
    fn hole_and_island_have_enclosing_parents() {
        let rings = study(&["11111", "10001", "10101", "10001", "11111"]).rings();
        assert_eq!(rings[0].len(), 3);
        assert_eq!((rings[0][1].hole, rings[0][1].parent), (true, Some(0)));
        assert_eq!((rings[0][2].hole, rings[0][2].parent), (false, Some(1)));
    }

    #[test]
    fn saddle_connectivity_matches_components() {
        let rings = study(&["10", "01"]).rings();
        assert_eq!(rings[0].len(), 1);
        assert_eq!(
            rings[0][0].points,
            [
                [0.0, 0.0],
                [1.0, 0.0],
                [1.0, 1.0],
                [2.0, 1.0],
                [2.0, 2.0],
                [1.0, 2.0],
                [1.0, 1.0],
                [0.0, 1.0],
            ]
        );

        let rings = study(&["1111", "1011", "1101", "1111"]).rings();
        assert_eq!(rings[0].iter().filter(|ring| ring.hole).count(), 2);
    }

    #[test]
    fn border_edges_are_traced_without_exterior_holes() {
        let study = study(&["110", "110", "001"]);
        let rings = study.rings();
        assert_eq!(rings[0].len(), 1);
        let points = &rings[0][0].points;
        assert!(points.iter().any(|point| point[0] == 0.0));
        assert!(points.iter().any(|point| point[1] == 0.0));
        assert!(points.iter().any(|point| point[0] == study.w as f64));
        assert!(points.iter().any(|point| point[1] == study.h as f64));
        assert!(!rings[0][0].hole);
    }

    fn assert_round_trip(rows: &[&str]) {
        let study = study(rows);
        let rings = study.rings();
        assert_eq!(rasterize(&rings, study.w, study.h, 1), study.indices);
        let scaled = rasterize(&rings, study.w, study.h, 3);
        for y in 0..study.h * 3 {
            for x in 0..study.w * 3 {
                assert_eq!(
                    scaled[y * study.w * 3 + x],
                    study.indices[y / 3 * study.w + x / 3]
                );
            }
        }
    }

    #[test]
    fn round_trips_tiers_holes_and_saddles() {
        assert_round_trip(&["0123"]);
        assert_round_trip(&["11111", "10001", "10101", "10001", "11111"]);
        assert_round_trip(&["1200", "2130", "0310", "0031"]);
    }

    #[test]
    fn every_binary_three_by_three_mask_round_trips() {
        for bits in 0..1 << 9 {
            let indices = (0..9).map(|bit| ((bits >> bit) & 1) as u8).collect();
            let study = MassStudy {
                indices,
                w: 3,
                h: 3,
                ellipses: Vec::new(),
            };
            assert_eq!(
                rasterize(&study.rings(), 3, 3, 1),
                study.indices,
                "mask {bits:#011b}"
            );
        }
    }

    #[test]
    fn clipped_slopes_and_duplicate_rings_cross_word_boundaries() {
        let triangle = Ring {
            points: vec![[-2.5, 0.5], [70.5, 0.5], [70.5, 73.5]],
            hole: false,
            parent: None,
        };
        let tiers = [
            vec![triangle.clone()],
            vec![triangle.clone(), triangle],
            vec![],
        ];
        let pixels = rasterize(&tiers, 70, 76, 1);
        for (y, row) in pixels.as_chunks::<70>().0.iter().enumerate() {
            for (x, &pixel) in row.iter().enumerate() {
                assert_eq!(pixel, u8::from(y < 73 && x + 3 >= y));
            }
        }
    }

    #[test]
    fn non_finite_crossing_does_not_panic() {
        let tiers = [
            vec![Ring {
                points: vec![[f64::NAN, 0.0], [2.0, 0.0], [0.0, 2.0]],
                hole: false,
                parent: None,
            }],
            vec![],
            vec![],
        ];
        assert_eq!(rasterize(&tiers, 2, 2, 2).len(), 16);
    }
}
