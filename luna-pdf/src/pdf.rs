use std::collections::HashMap;
use std::path::Path;
use windows::core::HSTRING;
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Graphics::Imaging::BitmapEncoder;
use windows::Storage::StorageFile;
use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};

const MAX_CACHED_PAGES: usize = 3;
const MAX_CACHED_THUMBNAILS: usize = 24;

#[derive(Clone)]
pub struct RenderedBmp {
    pub width: i32,
    pub height: i32,
    pub pixel_offset: usize,
    pub raw_bmp: Vec<u8>,
}

impl RenderedBmp {
    pub fn from_bmp_bytes(bytes: Vec<u8>) -> Result<Self, String> {
        if bytes.len() < 54 || &bytes[0..2] != b"BM" {
            return Err("Invalid BMP stream header".to_string());
        }
        let pixel_offset = u32::from_le_bytes(bytes[10..14].try_into().unwrap()) as usize;
        let width = i32::from_le_bytes(bytes[18..22].try_into().unwrap());
        let height_raw = i32::from_le_bytes(bytes[22..26].try_into().unwrap());
        let height = height_raw.abs();
        if width <= 0 || height <= 0 || pixel_offset >= bytes.len() || pixel_offset < 54 {
            return Err("Malformed BMP dimensions".to_string());
        }
        Ok(Self {
            width,
            height,
            pixel_offset,
            raw_bmp: bytes,
        })
    }
}

pub struct PdfViewerDoc {
    doc: PdfDocument,
    pub title: String,
    pub page_count: u32,
    page_sizes: Vec<(f32, f32)>,
    cache: HashMap<(u32, u32), RenderedBmp>,
    lru_order: Vec<(u32, u32)>,
    thumbnails: HashMap<u32, RenderedBmp>,
    thumbnail_order: Vec<u32>,
}

impl PdfViewerDoc {
    pub fn open(path: &str) -> Result<Self, String> {
        let abs = std::fs::canonicalize(path)
            .unwrap_or_else(|_| Path::new(path).to_path_buf());
        // Strip Windows extended-length prefix (\\?\) for WinRT StorageFile compatibility.
        let mut clean = abs.to_string_lossy().into_owned();
        if let Some(stripped) = clean.strip_prefix(r"\\?\") {
            clean = stripped.to_string();
        }

        let hpath = HSTRING::from(&clean);
        let file = StorageFile::GetFileFromPathAsync(&hpath)
            .map_err(|e| format!("StorageFile failed: {e}"))?
            .join()
            .map_err(|e| format!("Could not open file: {e}"))?;
        let doc = PdfDocument::LoadFromFileAsync(&file)
            .map_err(|e| format!("PdfDocument failed: {e}"))?
            .join()
            .map_err(|e| format!("Could not load PDF: {e}"))?;
        let page_count = doc.PageCount().map_err(|e| e.to_string())?;
        let page_sizes = (0..page_count)
            .map(|index| {
                doc.GetPage(index)
                    .ok()
                    .and_then(|page| page.Size().ok())
                    .map(|size| (size.Width.max(1.0), size.Height.max(1.0)))
                    .unwrap_or((595.0, 842.0))
            })
            .collect();
        let title = Path::new(&clean)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Document.pdf")
            .to_string();

        Ok(Self {
            doc,
            title,
            page_count,
            page_sizes,
            cache: HashMap::with_capacity(MAX_CACHED_PAGES),
            lru_order: Vec::with_capacity(MAX_CACHED_PAGES),
            thumbnails: HashMap::with_capacity(MAX_CACHED_THUMBNAILS),
            thumbnail_order: Vec::with_capacity(MAX_CACHED_THUMBNAILS),
        })
    }

    pub fn page_aspect_size(&self, page_index: u32) -> (f32, f32) {
        self.page_sizes
            .get(page_index as usize)
            .copied()
            .unwrap_or((595.0, 842.0))
    }

    pub fn render_page(&mut self, page_index: u32, target_width: u32) -> Result<&RenderedBmp, String> {
        let clamped_w = target_width.clamp(160, 3840);
        let key = (page_index, clamped_w);

        if !self.cache.contains_key(&key) {
            let rendered = self.render_bitmap(page_index, clamped_w)?;

            if self.lru_order.len() >= MAX_CACHED_PAGES {
                if let Some(old_key) = self.lru_order.first().copied() {
                    self.lru_order.remove(0);
                    self.cache.remove(&old_key);
                }
            }
            self.lru_order.push(key);
            self.cache.insert(key, rendered);
        }

        self.cache
            .get(&key)
            .ok_or_else(|| "Rendered page vanished from cache".to_string())
    }

    pub fn render_thumbnail(&mut self, page_index: u32) -> Result<&RenderedBmp, String> {
        if !self.thumbnails.contains_key(&page_index) {
            let rendered = self.render_bitmap(page_index, 120)?;
            if self.thumbnail_order.len() >= MAX_CACHED_THUMBNAILS {
                let oldest = self.thumbnail_order.remove(0);
                self.thumbnails.remove(&oldest);
            }
            self.thumbnail_order.push(page_index);
            self.thumbnails.insert(page_index, rendered);
        }
        self.thumbnails
            .get(&page_index)
            .ok_or_else(|| "Rendered thumbnail vanished from cache".to_string())
    }

    fn render_bitmap(&self, page_index: u32, target_width: u32) -> Result<RenderedBmp, String> {
        let page = self
            .doc
            .GetPage(page_index)
            .map_err(|e| format!("GetPage({page_index}) failed: {e}"))?;
        let opts = PdfPageRenderOptions::new().map_err(|e| e.to_string())?;
        opts.SetDestinationWidth(target_width)
            .map_err(|e| e.to_string())?;
        let bmp_guid = BitmapEncoder::BmpEncoderId().map_err(|e| e.to_string())?;
        opts.SetBitmapEncoderId(bmp_guid)
            .map_err(|e| e.to_string())?;

        let stream = InMemoryRandomAccessStream::new().map_err(|e| e.to_string())?;
        page.RenderWithOptionsToStreamAsync(&stream, &opts)
            .map_err(|e| e.to_string())?
            .join()
            .map_err(|e| format!("Render failed: {e}"))?;

        let size = stream.Size().map_err(|e| e.to_string())? as usize;
        let input = stream.GetInputStreamAt(0).map_err(|e| e.to_string())?;
        let reader = DataReader::CreateDataReader(&input).map_err(|e| e.to_string())?;
        reader
            .LoadAsync(size as u32)
            .map_err(|e| e.to_string())?
            .join()
            .map_err(|e| e.to_string())?;

        let mut bytes = vec![0u8; size];
        reader.ReadBytes(&mut bytes).map_err(|e| e.to_string())?;
        RenderedBmp::from_bmp_bytes(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_and_renders_real_pdf_with_winrt() {
        use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_SINGLETHREADED};
        unsafe {
            let _ = RoInitialize(RO_INIT_SINGLETHREADED);
        }

        let tmp = std::env::temp_dir().join("luna_pdf_unit_test.pdf");
        let objs: [&[u8]; 4] = [
            b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
            b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
            b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << >> >>\nendobj\n",
            b"4 0 obj\n<< /Length 44 >>\nstream\n0.2 0.4 0.8 rg 100 600 400 100 re f\nendstream\nendobj\n",
        ];
        let mut data = b"%PDF-1.4\n".to_vec();
        let mut offs = vec![0usize];
        for o in objs {
            offs.push(data.len());
            data.extend_from_slice(o);
        }
        let xref_pos = data.len();
        data.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offs.len()).as_bytes());
        for off in &offs[1..] {
            data.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        data.extend_from_slice(
            format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n", offs.len())
                .as_bytes(),
        );
        std::fs::write(&tmp, &data).unwrap();

        let mut doc = PdfViewerDoc::open(&tmp.to_string_lossy()).unwrap();
        assert_eq!(doc.page_count, 1);
        let bmp = doc.render_page(0, 612).unwrap();
        assert_eq!(bmp.width, 612);
        assert!(bmp.height > 700);

        let _ = std::fs::remove_file(&tmp);
        unsafe {
            RoUninitialize();
        }
    }

    #[test]
    fn parses_valid_bmp_header_and_rejects_bad_headers() {
        assert!(RenderedBmp::from_bmp_bytes(vec![0; 10]).is_err());

        let mut bmp = vec![0u8; 58];
        bmp[0] = b'B';
        bmp[1] = b'M';
        bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
        bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
        bmp[18..22].copy_from_slice(&800i32.to_le_bytes());
        bmp[22..26].copy_from_slice(&(-600i32).to_le_bytes());
        let parsed = RenderedBmp::from_bmp_bytes(bmp).unwrap();
        assert_eq!(parsed.width, 800);
        assert_eq!(parsed.height, 600);
        assert_eq!(parsed.pixel_offset, 54);
    }
}
