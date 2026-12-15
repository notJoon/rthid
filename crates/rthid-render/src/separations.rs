//! Individual ink plates and their composite for risograph printing.

use super::{Grid, check_output_size, encode_grid_png};
use std::io::{self, Write};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("{r:02x}{g:02x}{b:02x}")
}

/// Writes black ink masks, a color composite and a plate guide in a stored ZIP archive.
/// The highest-luma palette entry is paper (the last on a tie).
/// Only other colors present in the grid receive plates.
pub fn write_separations(
    writer: impl Write + io::Seek,
    grid: &Grid,
    size: (u32, u32),
    dpi: Option<u32>,
    base: &str,
) -> io::Result<()> {
    grid.validate()?;
    check_output_size(size)?;
    if base.contains(['/', '\\']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid archive base name",
        ));
    }

    let (paper, color) = grid
        .palette
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.luma().total_cmp(&b.luma()))
        .expect("validated grid has a palette");
    let mut guide = format!(
        "Black marks where ink goes. The lightest palette color is paper.\npaper: #{}\n",
        hex(color.rgb)
    );
    let mut used = [false; 256];
    for &index in &grid.indices {
        used[usize::from(index)] = true;
    }

    let mut archive = ZipWriter::new(writer);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let inks =
        (0..grid.palette.len().min(used.len())).filter(|&index| index != paper && used[index]);
    for (n, index) in inks.enumerate() {
        let ink = format!("ink{}", n + 1);
        let color = hex(grid.palette[index].rgb);
        guide.push_str(&format!("{ink}: #{color}\n"));
        archive.start_file(format!("{base}-{ink}-{color}.png"), options)?;
        encode_grid_png(&mut archive, grid, size, dpi, |i| {
            if usize::from(i) == index {
                [0; 3]
            } else {
                [255; 3]
            }
        })?;
    }
    archive.start_file(format!("{base}-composite.png"), options)?;
    encode_grid_png(&mut archive, grid, size, dpi, |i| {
        grid.palette[usize::from(i)].rgb
    })?;
    archive.start_file("README.txt", options)?;
    archive.write_all(guide.as_bytes())?;
    archive
        .write_all(b"Dither dots never overlap, so the plates interlock without overprinting.\n")?;
    archive.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rthid_dither::dither::make_palette;
    use std::io::{Cursor, Read};
    use zip::ZipArchive;

    #[test]
    fn archive_contains_only_used_inks_and_the_matching_composite() {
        let mut palette = make_palette(&["#123", "#b64", "#fed"]).unwrap();
        palette.swap(1, 2);
        let grid = Grid::new(vec![2, 1, 1, 2], 2, 2, palette).unwrap();
        let size = (3, 2);
        let dpi = Some(300);
        let mut bytes = Cursor::new(Vec::new());
        write_separations(&mut bytes, &grid, size, dpi, "v1..final").unwrap();
        let mut archive = ZipArchive::new(bytes).unwrap();
        let names = [
            "v1..final-ink1-bb6644.png",
            "v1..final-composite.png",
            "README.txt",
        ];
        assert_eq!(archive.len(), names.len());
        let mut contents = Vec::new();
        for (index, name) in names.into_iter().enumerate() {
            let mut file = archive.by_index(index).unwrap();
            assert_eq!(file.name().unwrap(), name);
            assert_eq!(file.compression(), CompressionMethod::Stored);
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).unwrap();
            contents.push(bytes);
        }
        let plate = image::load_from_memory(&contents[0]).unwrap().to_luma8();
        assert_eq!(plate.dimensions(), size);
        assert_eq!(plate.into_raw(), [0, 0, 255, 255, 255, 0]);
        let mut expected = Vec::new();
        crate::write_png(&mut expected, &grid, size, dpi).unwrap();
        assert_eq!(contents[1], expected);
        assert_eq!(
            std::str::from_utf8(&contents[2])
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            [
                "Black marks where ink goes. The lightest palette color is paper.",
                "paper: #ffeedd",
                "ink1: #bb6644",
                "Dither dots never overlap, so the plates interlock without overprinting."
            ]
        );
    }

    #[test]
    fn unsafe_names_are_rejected_before_writing() {
        let grid = Grid::new(vec![0], 1, 1, make_palette(&["#fff"]).unwrap()).unwrap();
        for base in ["a/b", "a\\b"] {
            let mut bytes = Cursor::new(Vec::new());
            let error = write_separations(&mut bytes, &grid, (1, 1), None, base).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            assert!(bytes.into_inner().is_empty());
        }
    }
}
