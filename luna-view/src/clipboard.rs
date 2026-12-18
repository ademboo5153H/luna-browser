use std::mem::size_of;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
use windows::Win32::Graphics::Gdi::{BITMAPINFOHEADER, BI_RGB};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

use crate::loader::ImageData;

const CF_DIB: u32 = 8;

pub fn copy_image(hwnd: HWND, image: &ImageData) -> Result<(), String> {
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: image.width as i32,
        biHeight: -(image.height as i32),
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: image.pixels.len() as u32,
        ..Default::default()
    };
    let total = size_of::<BITMAPINFOHEADER>() + image.pixels.len();
    unsafe {
        let block = GlobalAlloc(GMEM_MOVEABLE, total).map_err(|e| e.to_string())?;
        let pointer = GlobalLock(block);
        if pointer.is_null() {
            let _ = GlobalFree(Some(block));
            return Err("Could not allocate clipboard memory".into());
        }
        std::ptr::copy_nonoverlapping(
            (&header as *const BITMAPINFOHEADER).cast::<u8>(),
            pointer.cast(),
            size_of::<BITMAPINFOHEADER>(),
        );
        std::ptr::copy_nonoverlapping(
            image.pixels.as_ptr(),
            pointer.cast::<u8>().add(size_of::<BITMAPINFOHEADER>()),
            image.pixels.len(),
        );
        let _ = GlobalUnlock(block);

        if let Err(error) = OpenClipboard(Some(hwnd)) {
            let _ = GlobalFree(Some(block));
            return Err(format!("Could not open clipboard: {error}"));
        }
        let result = EmptyClipboard()
            .and_then(|_| SetClipboardData(CF_DIB, Some(HANDLE(block.0))))
            .map_err(|error| format!("Could not copy image: {error}"));
        let _ = CloseClipboard();
        if result.is_err() {
            let _ = GlobalFree(Some(block));
        }
        result.map(|_| ())
    }
}
