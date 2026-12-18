use std::path::PathBuf;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SendMessageW, WM_COPYDATA};
use windows::core::{w, PCWSTR};

pub const EVERYTHING_REPLY_COPYDATA_ID: u32 = 0x4C55_4E41; // "LUNA"
const EVERYTHING_IPC_COPYDATAQUERYW: usize = 2;
const EVERYTHING_IPC_FOLDER: u32 = 0x0000_0001;

#[derive(Debug, Clone)]
pub struct EverythingEntry {
    pub name: String,
    pub full_path: String,
    pub folder_path: String,
    pub is_folder: bool,
}

#[repr(C, packed(1))]
struct EverythingIpcQueryWHeader {
    reply_hwnd: u32,
    reply_copydata_message: u32,
    search_flags: u32,
    offset: u32,
    max_results: u32,
}

#[repr(C, packed(1))]
#[derive(Clone, Copy)]
struct EverythingIpcListWHeader {
    _totfolders: u32,
    _totfiles: u32,
    _totitems: u32,
    _numfolders: u32,
    _numfiles: u32,
    numitems: u32,
    _offset: u32,
}

#[repr(C, packed(1))]
#[derive(Clone, Copy)]
struct EverythingIpcItemW {
    flags: u32,
    filename_offset: u32,
    path_offset: u32,
}

pub fn find_everything_ipc_window() -> Option<HWND> {
    let hwnd_14 = unsafe { FindWindowW(w!("EVERYTHING_TASKBAR_NOTIFICATION"), PCWSTR::null()) };
    if let Ok(hwnd) = hwnd_14 {
        if !hwnd.0.is_null() {
            return Some(hwnd);
        }
    }
    let hwnd_15 =
        unsafe { FindWindowW(w!("EVERYTHING_TASKBAR_NOTIFICATION_(1.5a)"), PCWSTR::null()) };
    if let Ok(hwnd) = hwnd_15 {
        if !hwnd.0.is_null() {
            return Some(hwnd);
        }
    }
    None
}

pub fn is_everything_running() -> bool {
    find_everything_ipc_window().is_some()
}

/// Send an IPC query to Everything; results arrive at `reply_hwnd` via `WM_COPYDATA`.
pub fn query_everything_async(reply_hwnd: HWND, query: &str, max_results: u32) -> bool {
    let Some(target) = find_everything_ipc_window() else {
        return false;
    };
    let wide_query: Vec<u16> = query.encode_utf16().chain(std::iter::once(0)).collect();
    let header_len = std::mem::size_of::<EverythingIpcQueryWHeader>();
    let total_bytes = header_len + wide_query.len() * 2;
    let mut payload = vec![0u8; total_bytes];

    let header = EverythingIpcQueryWHeader {
        reply_hwnd: (reply_hwnd.0 as usize) as u32,
        reply_copydata_message: EVERYTHING_REPLY_COPYDATA_ID,
        search_flags: 0,
        offset: 0,
        max_results,
    };

    unsafe {
        std::ptr::copy_nonoverlapping(
            &header as *const EverythingIpcQueryWHeader as *const u8,
            payload.as_mut_ptr(),
            header_len,
        );
        std::ptr::copy_nonoverlapping(
            wide_query.as_ptr() as *const u8,
            payload.as_mut_ptr().add(header_len),
            wide_query.len() * 2,
        );
    }

    let cds = COPYDATASTRUCT {
        dwData: EVERYTHING_IPC_COPYDATAQUERYW,
        cbData: total_bytes as u32,
        lpData: payload.as_mut_ptr() as *mut core::ffi::c_void,
    };

    let res = unsafe {
        SendMessageW(
            target,
            WM_COPYDATA,
            Some(WPARAM(reply_hwnd.0 as usize)),
            Some(LPARAM(&cds as *const COPYDATASTRUCT as isize)),
        )
    };
    res.0 != 0
}

fn read_utf16_at(bytes: &[u8], offset: usize) -> String {
    if offset >= bytes.len() {
        return String::new();
    }
    let slice = &bytes[offset..];
    let units: Vec<u16> = slice
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_le_bytes(pair))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// Parse Everything's `EVERYTHING_IPC_LISTW` payload cleanly from raw `WM_COPYDATA` bytes.
pub fn parse_everything_reply(bytes: &[u8]) -> Vec<EverythingEntry> {
    let hdr_size = std::mem::size_of::<EverythingIpcListWHeader>();
    let item_size = std::mem::size_of::<EverythingIpcItemW>();
    if bytes.len() < hdr_size {
        return Vec::new();
    }

    let hdr = unsafe { std::ptr::read_unaligned(bytes.as_ptr() as *const EverythingIpcListWHeader) };
    let count = hdr.numitems as usize;
    let items_end = match count.checked_mul(item_size).and_then(|n| hdr_size.checked_add(n)) {
        Some(end) if end <= bytes.len() => end,
        _ => return Vec::new(),
    };
    let _ = items_end;

    let mut out = Vec::with_capacity(count.min(64));
    for idx in 0..count {
        let item_off = hdr_size + idx * item_size;
        let item = unsafe {
            std::ptr::read_unaligned(bytes.as_ptr().add(item_off) as *const EverythingIpcItemW)
        };
        let name = read_utf16_at(bytes, item.filename_offset as usize);
        if name.is_empty() {
            continue;
        }
        let folder = read_utf16_at(bytes, item.path_offset as usize);
        let full_path = if folder.is_empty() {
            name.clone()
        } else {
            PathBuf::from(&folder).join(&name).to_string_lossy().into_owned()
        };

        out.push(EverythingEntry {
            name,
            full_path,
            folder_path: folder,
            is_folder: (item.flags & EVERYTHING_IPC_FOLDER) != 0,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synthetic_everything_ipc_list_w() {
        let hdr_size = std::mem::size_of::<EverythingIpcListWHeader>();
        let item_size = std::mem::size_of::<EverythingIpcItemW>();
        let name_u16: Vec<u16> = "notes.pdf\0".encode_utf16().collect();
        let path_u16: Vec<u16> = "C:\\Users\\ademi\\Documents\0"
            .encode_utf16()
            .collect();

        let name_off = hdr_size + item_size;
        let path_off = name_off + name_u16.len() * 2;
        let mut buf = vec![0u8; path_off + path_u16.len() * 2];

        let hdr = EverythingIpcListWHeader {
            _totfolders: 0,
            _totfiles: 1,
            _totitems: 1,
            _numfolders: 0,
            _numfiles: 1,
            numitems: 1,
            _offset: 0,
        };
        let item = EverythingIpcItemW {
            flags: 0,
            filename_offset: name_off as u32,
            path_offset: path_off as u32,
        };
        unsafe {
            std::ptr::copy_nonoverlapping(&hdr as *const _ as *const u8, buf.as_mut_ptr(), hdr_size);
            std::ptr::copy_nonoverlapping(
                &item as *const _ as *const u8,
                buf.as_mut_ptr().add(hdr_size),
                item_size,
            );
            std::ptr::copy_nonoverlapping(
                name_u16.as_ptr() as *const u8,
                buf.as_mut_ptr().add(name_off),
                name_u16.len() * 2,
            );
            std::ptr::copy_nonoverlapping(
                path_u16.as_ptr() as *const u8,
                buf.as_mut_ptr().add(path_off),
                path_u16.len() * 2,
            );
        }

        let parsed = parse_everything_reply(&buf);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "notes.pdf");
        assert_eq!(parsed[0].full_path, r"C:\Users\ademi\Documents\notes.pdf");
        assert!(!parsed[0].is_folder);
    }
}
