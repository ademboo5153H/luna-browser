use std::path::{Path, PathBuf};

pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "ico"];
const MAX_PIXELS: u64 = 50_000_000;

pub struct ImageData {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    /// Top-down, 32-bit BGRA; transparency is composited over a neutral canvas.
    pub pixels: Vec<u8>,
}

pub fn supported(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            EXTENSIONS
                .iter()
                .any(|item| item.eq_ignore_ascii_case(extension))
        })
}

pub fn folder_images(path: &Path) -> Vec<PathBuf> {
    let Some(parent) = path.parent() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && supported(path))
        .collect();
    files.sort_by_cached_key(|path| {
        path.file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    });
    files
}

pub fn load(path: &Path) -> Result<ImageData, String> {
    if !supported(path) {
        return Err("Supported formats: PNG, JPG, WebP, BMP, ICO".to_string());
    }
    let path =
        std::fs::canonicalize(path).map_err(|error| format!("Cannot open image: {error}"))?;
    let (width, height) =
        image::image_dimensions(&path).map_err(|error| format!("Cannot read image: {error}"))?;
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err("Image is too large to open safely (50 megapixel limit)".to_string());
    }
    let mut pixels = image::open(&path)
        .map_err(|error| format!("Cannot decode image: {error}"))?
        .to_rgba8()
        .into_raw();
    for (index, pixel) in pixels.chunks_exact_mut(4).enumerate() {
        let alpha = u16::from(pixel[3]);
        let x = index as u32 % width;
        let y = index as u32 / width;
        let checker = if ((x / 12) + (y / 12)) % 2 == 0 {
            46u16
        } else {
            58u16
        };
        let r = (u16::from(pixel[0]) * alpha + checker * (255 - alpha)) / 255;
        let g = (u16::from(pixel[1]) * alpha + checker * (255 - alpha)) / 255;
        let b = (u16::from(pixel[2]) * alpha + checker * (255 - alpha)) / 255;
        pixel.copy_from_slice(&[b as u8, g as u8, r as u8, 255]);
    }
    Ok(ImageData {
        path,
        width,
        height,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_check_is_case_insensitive() {
        assert!(supported(Path::new("example.WEBP")));
        assert!(!supported(Path::new("example.pdf")));
    }

    #[test]
    fn decodes_png_and_composites_transparency() {
        let path = std::env::temp_dir().join(format!("luna_view_{}.png", std::process::id()));
        let pixels = image::RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 0, 0, 0]).unwrap();
        pixels.save(&path).unwrap();
        let decoded = load(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!((decoded.width, decoded.height), (2, 1));
        assert_eq!(&decoded.pixels[0..4], &[0, 0, 255, 255]);
        assert_eq!(&decoded.pixels[4..8], &[46, 46, 46, 255]);
    }

    #[test]
    fn decodes_every_supported_format() {
        let rgba = image::RgbaImage::from_pixel(32, 32, image::Rgba([220, 90, 35, 255]));
        let rgb = image::RgbImage::from_pixel(32, 32, image::Rgb([220, 90, 35]));
        for (extension, format) in [
            ("jpg", image::ImageFormat::Jpeg),
            ("webp", image::ImageFormat::WebP),
            ("bmp", image::ImageFormat::Bmp),
            ("ico", image::ImageFormat::Ico),
        ] {
            let path = std::env::temp_dir().join(format!(
                "luna_view_format_{}_{}.{}",
                std::process::id(),
                extension,
                extension
            ));
            if format == image::ImageFormat::Jpeg {
                rgb.save_with_format(&path, format).unwrap();
            } else {
                rgba.save_with_format(&path, format).unwrap();
            }
            let decoded = load(&path).unwrap();
            std::fs::remove_file(path).unwrap();
            assert_eq!((decoded.width, decoded.height), (32, 32));
        }
    }
}
