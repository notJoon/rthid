//! Source decoding and protection from overwriting the source.

use image::{RgbaImage, imageops};
use std::{
    fs::{File, OpenOptions},
    io::{self, BufReader},
    path::Path,
    sync::Arc,
};

/// Longest preview side after shrinking a decoded source.
pub const MAX_SOURCE_SIDE: u32 = 1024;

// Reject oversized sources before decoding can exhaust memory.
const MAX_DECODE_ALLOC: u64 = 256 * 1024 * 1024;
const MAX_DECODE_SIDE: u32 = 16384;

/// Rejects export destinations that resolve to the source image.
///
/// # Errors
/// Returns [`crate::io::Cause::IsSource`] with the source path when both paths resolve
/// to the same file. Paths that cannot be resolved are left to the file operation.
pub fn check_not_source(
    source: &Path,
    protected: &[impl AsRef<Path>],
) -> Result<(), crate::io::Cause> {
    let Ok(source_path) = crate::atomic::destination(source) else {
        return Ok(());
    };
    if protected.iter().any(|destination| {
        crate::atomic::destination(destination.as_ref()).is_ok_and(|d| d == source_path)
    }) {
        return Err(crate::io::Cause::IsSource(source.to_path_buf()));
    }
    Ok(())
}

/// Loads preview RGBA pixels, shrinking images whose longest side exceeds 1024 pixels.
///
/// Resizing preserves the aspect ratio and uses the Triangle filter. The result does not retain
/// the original dimensions or full-resolution pixels.
/// Decoding rejects dimensions above 16384 pixels per side and requests a 256 MiB allocation
/// limit from the decoder. Only regular files are accepted; Unix FIFOs are opened without blocking.
///
/// # Errors
/// Returns filesystem errors, unsupported format or decode errors, and image limit errors.
pub fn load_image(path: &Path) -> Result<RgbaImage, image::ImageError> {
    let source = decode(path)?;
    Ok(preview(&source).unwrap_or_else(|| source.into_rgba8()))
}

/// Loads preview pixels and retains the original only when the preview was shrunk.
///
/// # Errors
/// Returns the same errors as [`load_image`].
pub fn load_with_original(
    path: &Path,
) -> Result<(RgbaImage, Option<Arc<RgbaImage>>), image::ImageError> {
    let source = decode(path)?;
    Ok(match preview(&source) {
        Some(preview) => (preview, Some(Arc::new(source.into_rgba8()))),
        None => (source.into_rgba8(), None),
    })
}

fn decode(path: &Path) -> Result<image::DynamicImage, image::ImageError> {
    let file = open_regular(path)?;
    let mut reader = image::ImageReader::new(BufReader::new(file));
    if let Ok(format) = image::ImageFormat::from_path(path) {
        reader.set_format(format);
    }
    let mut reader = reader.with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    limits.max_image_width = Some(MAX_DECODE_SIDE);
    limits.max_image_height = Some(MAX_DECODE_SIDE);
    reader.limits(limits);
    reader.decode()
}

fn preview(source: &image::DynamicImage) -> Option<RgbaImage> {
    (source.width().max(source.height()) > MAX_SOURCE_SIDE).then(|| {
        source
            .resize(
                MAX_SOURCE_SIDE,
                MAX_SOURCE_SIDE,
                imageops::FilterType::Triangle,
            )
            .into_rgba8()
    })
}

/// Opens a regular source file without blocking on Unix FIFOs.
/// Checks the opened handle so replacing the path cannot bypass the file type check.
///
/// # Errors
/// Returns open errors or `InvalidInput` for special files and directories.
pub fn open_regular(path: &Path) -> io::Result<File> {
    let not_regular =
        || io::Error::new(io::ErrorKind::InvalidInput, "source is not a regular file");
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK);
    let file = match options.open(path) {
        Ok(file) => file,
        // Sockets and similar entries cannot be opened at all.
        Err(error) => {
            return Err(if path.metadata().is_ok_and(|meta| !meta.is_file()) {
                not_regular()
            } else {
                error
            });
        }
    };
    if !file.metadata()?.is_file() {
        return Err(not_regular());
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_keeps_the_original_only_above_the_preview_limit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gray16.png");
        for width in [1024, 2048] {
            let pixels = image::ImageBuffer::from_fn(width, 4, |x, y| {
                image::Luma([((x * 127 + y * 61) % 65536) as u16])
            });
            let source = image::DynamicImage::ImageLuma16(pixels);
            source.save(&path).unwrap();
            let expected = if width > 1024 {
                source
                    .resize(1024, 1024, imageops::FilterType::Triangle)
                    .to_rgba8()
            } else {
                source.to_rgba8()
            };
            let (preview, original) = load_with_original(&path).unwrap();
            assert_eq!(preview, expected);
            assert_eq!(load_image(&path).unwrap(), expected);
            assert_eq!(
                original.as_deref(),
                (width > 1024).then(|| source.to_rgba8()).as_ref()
            );
        }
    }

    #[test]
    #[cfg(unix)]
    fn decoding_rejects_dimensions_above_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let huge = dir.path().join("huge.bmp");
        let mut header = [0u8; 54];
        header[..2].copy_from_slice(b"BM");
        header[2..6].copy_from_slice(&54u32.to_le_bytes());
        header[10..14].copy_from_slice(&54u32.to_le_bytes());
        header[14..18].copy_from_slice(&40u32.to_le_bytes());
        header[18..22].copy_from_slice(&16385u32.to_le_bytes());
        header[22..26].copy_from_slice(&1u32.to_le_bytes());
        header[26..28].copy_from_slice(&1u16.to_le_bytes());
        header[28..30].copy_from_slice(&24u16.to_le_bytes());
        std::fs::write(&huge, header).unwrap();
        assert!(matches!(
            load_image(&huge),
            Err(image::ImageError::Limits(_))
        ));
    }

    #[test]
    #[cfg(unix)]
    fn decoding_rejects_non_regular_sources() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("socket");
        let _socket = std::os::unix::net::UnixListener::bind(&path).unwrap();
        for path in [path.as_path(), dir.path()] {
            let image::ImageError::IoError(error) = load_image(path).unwrap_err() else {
                panic!("expected a file type error");
            };
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        }
    }

    #[test]
    #[cfg(unix)]
    fn decoding_rejects_a_fifo_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fifo.png");
        let status = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        let (sent, result) = std::sync::mpsc::channel();
        let fifo = path.clone();
        std::thread::spawn(move || sent.send(load_image(&fifo).map(drop)));
        let result = result
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("opening a FIFO blocked");
        let image::ImageError::IoError(error) = result.unwrap_err() else {
            panic!("expected a file type error");
        };
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn preview_png_may_not_overwrite_the_source() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("photo.png");
        std::fs::write(&source, b"image").unwrap();
        let aliased = dir.path().join(".").join("photo.png");
        assert!(matches!(
            check_not_source(&source, &[&aliased]),
            Err(crate::io::Cause::IsSource(path)) if path == source
        ));
        let missing = dir.path().join("pending.png");
        let missing_alias = dir.path().join(".").join("pending.png");
        assert!(matches!(
            check_not_source(&missing, &[&missing_alias]),
            Err(crate::io::Cause::IsSource(path)) if path == missing
        ));
        assert!(check_not_source(&source, &[&dir.path().join("dots.png")]).is_ok());
        assert!(check_not_source(&source, &[] as &[&Path]).is_ok());
    }
}
