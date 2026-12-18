#![windows_subsystem = "windows"]

mod clipboard;
mod loader;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use clipboard::copy_image;
use loader::{folder_images, load, ImageData};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, IntersectClipRect,
    InvalidateRect, RestoreDC, RoundRect, SaveDC, ScreenToClient, SelectObject, SetBkMode,
    SetStretchBltMode, SetTextColor, StretchDIBits, UpdateWindow, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS,
    DRAW_TEXT_FORMAT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER, FF_SWISS,
    HALFTONE, HDC, HFONT, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_LEFT, VK_RIGHT,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetMessageW, LoadCursorW,
    LoadIconW, PostMessageW, PostQuitMessage, RegisterClassW, SetWindowPos, SetWindowTextW,
    ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, IDC_ARROW, IDI_APPLICATION, MSG,
    SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOW, WM_APP, WM_CAPTURECHANGED, WM_CREATE, WM_DESTROY,
    WM_DPICHANGED, WM_DROPFILES, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SIZE, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

const WM_IMAGE_READY: u32 = WM_APP + 7;

struct Loaded {
    request: u64,
    result: Result<(ImageData, Vec<PathBuf>), String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    Open,
    Prev,
    Next,
    Fit,
    Actual,
    Copy,
}

struct Fonts {
    title: HFONT,
    body: HFONT,
    bold: HFONT,
    small: HFONT,
}

struct Viewer {
    dpi: u32,
    fonts: Fonts,
    image: Option<ImageData>,
    folder: Vec<PathBuf>,
    index: usize,
    requested: u64,
    loading: bool,
    status: Option<String>,
    scale: Option<f32>,
    pan_x: f32,
    pan_y: f32,
    dragging: Option<(i32, i32)>,
    did_pan: bool,
    sender: Sender<Loaded>,
    receiver: Receiver<Loaded>,
}

thread_local! {
    static VIEWER: RefCell<Option<Viewer>> = const { RefCell::new(None) };
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16))
}

fn px(value: i32, dpi: u32) -> i32 {
    ((i64::from(value) * i64::from(dpi) + 48) / 96) as i32
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

fn fill(hdc: HDC, bounds: RECT, color: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(color);
        let _ = FillRect(hdc, &bounds, brush);
        let _ = DeleteObject(brush.into());
    }
}

fn panel(hdc: HDC, bounds: RECT, color: COLORREF, border: COLORREF, radius: i32) {
    unsafe {
        let brush = CreateSolidBrush(color);
        let pen = CreatePen(PS_SOLID, 1, border);
        let old_brush = SelectObject(hdc, brush.into());
        let old_pen = SelectObject(hdc, pen.into());
        let _ = RoundRect(
            hdc,
            bounds.left,
            bounds.top,
            bounds.right,
            bounds.bottom,
            radius,
            radius,
        );
        let _ = SelectObject(hdc, old_brush);
        let _ = SelectObject(hdc, old_pen);
        let _ = DeleteObject(brush.into());
        let _ = DeleteObject(pen.into());
    }
}

fn text_line(
    hdc: HDC,
    value: &str,
    mut bounds: RECT,
    font: HFONT,
    color: COLORREF,
    align: DRAW_TEXT_FORMAT,
) {
    if value.is_empty() {
        return;
    }
    let mut wide: Vec<u16> = value.encode_utf16().collect();
    unsafe {
        let old = SelectObject(hdc, font.into());
        let _ = SetTextColor(hdc, color);
        let _ = DrawTextW(
            hdc,
            &mut wide,
            &mut bounds,
            align | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
        );
        let _ = SelectObject(hdc, old);
    }
}

fn font(height: i32, weight: i32, dpi: u32) -> HFONT {
    unsafe {
        CreateFontW(
            -px(height, dpi),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH.0 as u32 | FF_SWISS.0 as u32,
            w!("Segoe UI"),
        )
    }
}

fn fonts(dpi: u32) -> Fonts {
    Fonts {
        title: font(23, 650, dpi),
        body: font(13, 400, dpi),
        bold: font(13, 600, dpi),
        small: font(11, 400, dpi),
    }
}

fn destroy_fonts(fonts: Fonts) {
    for font in [fonts.title, fonts.body, fonts.bold, fonts.small] {
        unsafe {
            let _ = DeleteObject(font.into());
        }
    }
}

fn button_rects(width: i32, dpi: u32) -> [(Button, RECT); 6] {
    let top = px(17, dpi);
    let bottom = px(51, dpi);
    let gap = px(8, dpi);
    let open = rect(px(20, dpi), top, px(112, dpi), bottom);
    let prev = rect(
        open.right + gap,
        top,
        open.right + gap + px(36, dpi),
        bottom,
    );
    let next = rect(
        prev.right + px(4, dpi),
        top,
        prev.right + px(40, dpi),
        bottom,
    );
    let copy = rect(width - px(108, dpi), top, width - px(20, dpi), bottom);
    let actual = rect(copy.left - gap - px(65, dpi), top, copy.left - gap, bottom);
    let fit = rect(
        actual.left - gap - px(56, dpi),
        top,
        actual.left - gap,
        bottom,
    );
    [
        (Button::Open, open),
        (Button::Prev, prev),
        (Button::Next, next),
        (Button::Fit, fit),
        (Button::Actual, actual),
        (Button::Copy, copy),
    ]
}

fn in_rect(x: i32, y: i32, bounds: RECT) -> bool {
    x >= bounds.left && x < bounds.right && y >= bounds.top && y < bounds.bottom
}

fn view_area(width: i32, height: i32, dpi: u32) -> RECT {
    rect(
        0,
        px(68, dpi),
        width,
        (height - px(40, dpi)).max(px(69, dpi)),
    )
}

fn fit_scale(image: &ImageData, view: RECT, dpi: u32) -> f32 {
    let margin = px(48, dpi);
    let available_w = (view.right - view.left - margin).max(1) as f32;
    let available_h = (view.bottom - view.top - margin).max(1) as f32;
    (available_w / image.width as f32)
        .min(available_h / image.height as f32)
        .min(1.0)
        .max(0.01)
}

fn effective_scale(st: &Viewer, view: RECT) -> f32 {
    st.image
        .as_ref()
        .map(|image| st.scale.unwrap_or_else(|| fit_scale(image, view, st.dpi)))
        .unwrap_or(1.0)
}

fn request_image(hwnd: HWND, path: PathBuf) {
    let request = VIEWER.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        st.requested = st.requested.wrapping_add(1);
        st.loading = true;
        st.status = None;
        Some((st.requested, st.sender.clone()))
    });
    let Some((request, sender)) = request else {
        return;
    };
    let handle = hwnd.0 as usize;
    thread::spawn(move || {
        let result = load(&path).map(|image| {
            let files = folder_images(&image.path);
            (image, files)
        });
        let _ = sender.send(Loaded { request, result });
        unsafe {
            let _ = PostMessageW(
                Some(HWND(handle as *mut core::ffi::c_void)),
                WM_IMAGE_READY,
                WPARAM(0),
                LPARAM(0),
            );
        }
    });
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn step_image(hwnd: HWND, offset: isize) {
    let next = VIEWER.with(|cell| {
        let borrow = cell.borrow();
        let st = borrow.as_ref()?;
        if st.folder.len() < 2 {
            return None;
        }
        let index = (st.index as isize + offset).rem_euclid(st.folder.len() as isize) as usize;
        st.folder.get(index).cloned()
    });
    if let Some(path) = next {
        request_image(hwnd, path);
    }
}

fn open_dialog(hwnd: HWND) {
    let mut buffer = vec![0u16; 4096];
    let filter: Vec<u16> = "Images (*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.ico)\0*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.ico\0All files (*.*)\0*.*\0\0".encode_utf16().collect();
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(buffer.as_mut_ptr()),
        nMaxFile: buffer.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut ofn).as_bool() } {
        let end = buffer.iter().position(|&unit| unit == 0).unwrap_or(0);
        if end != 0 {
            request_image(
                hwnd,
                PathBuf::from(String::from_utf16_lossy(&buffer[..end])),
            );
        }
    }
}

fn copy_current(hwnd: HWND) {
    VIEWER.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            if let Some(image) = st.image.as_ref() {
                st.status = Some(match copy_image(hwnd, image) {
                    Ok(()) => "Copied image to clipboard".to_string(),
                    Err(error) => error,
                });
            }
        }
    });
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn set_scale(hwnd: HWND, value: Option<f32>) {
    VIEWER.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            if st.image.is_some() {
                st.scale = value;
                st.pan_x = 0.0;
                st.pan_y = 0.0;
            }
        }
    });
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn zoom_at(hwnd: HWND, point: POINT, direction: i32) {
    let mut client = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut client);
    }
    VIEWER.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return;
        };
        if st.image.is_none() {
            return;
        }
        let view = view_area(client.right, client.bottom, st.dpi);
        let old = effective_scale(st, view);
        let factor = if direction > 0 { 1.2 } else { 1.0 / 1.2 };
        let new = (old * factor).clamp(0.05, 16.0);
        let center_x = (view.left + view.right) as f32 / 2.0;
        let center_y = (view.top + view.bottom) as f32 / 2.0;
        let ratio = new / old;
        st.pan_x = point.x as f32 - center_x - (point.x as f32 - center_x - st.pan_x) * ratio;
        st.pan_y = point.y as f32 - center_y - (point.y as f32 - center_y - st.pan_y) * ratio;
        st.scale = Some(new);
    });
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let screen = unsafe { BeginPaint(hwnd, &mut ps) };
    let mut client = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut client);
    }
    let width = client.right.max(1);
    let height = client.bottom.max(1);
    let memory = unsafe { CreateCompatibleDC(Some(screen)) };
    let bitmap = unsafe { CreateCompatibleBitmap(screen, width, height) };
    let old_bitmap = unsafe { SelectObject(memory, bitmap.into()) };

    VIEWER.with(|cell| {
        let borrow = cell.borrow();
        let Some(st) = borrow.as_ref() else {
            return;
        };
        let dpi = st.dpi;
        let view = view_area(width, height, dpi);
        unsafe {
            let _ = SetBkMode(memory, TRANSPARENT);
        }
        fill(memory, client, rgb(23, 31, 42));
        fill(memory, rect(0, 0, width, view.top), rgb(17, 25, 36));
        fill(
            memory,
            rect(0, view.top - 1, width, view.top),
            rgb(46, 59, 75),
        );
        fill(memory, rect(0, view.bottom, width, height), rgb(17, 25, 36));
        fill(
            memory,
            rect(0, view.bottom, width, view.bottom + 1),
            rgb(46, 59, 75),
        );

        let buttons = button_rects(width, dpi);
        for (button, bounds) in buttons {
            let enabled = st.image.is_some() || button == Button::Open;
            let label = match button {
                Button::Open => "Open image",
                Button::Prev => "‹",
                Button::Next => "›",
                Button::Fit => "Fit",
                Button::Actual => "100%",
                Button::Copy => "Copy",
            };
            let selected = match button {
                Button::Fit => st.scale.is_none() && st.image.is_some(),
                Button::Actual => st.scale.is_some_and(|scale| (scale - 1.0).abs() < 0.01),
                _ => false,
            };
            let (background, border, foreground) = if button == Button::Open {
                (rgb(234, 109, 55), rgb(247, 137, 74), rgb(255, 255, 255))
            } else if selected {
                (rgb(45, 71, 92), rgb(75, 125, 149), rgb(231, 244, 252))
            } else {
                (
                    rgb(30, 41, 55),
                    rgb(48, 63, 80),
                    if enabled {
                        rgb(225, 234, 243)
                    } else {
                        rgb(111, 128, 145)
                    },
                )
            };
            panel(memory, bounds, background, border, px(9, dpi));
            text_line(memory, label, bounds, st.fonts.bold, foreground, DT_CENTER);
        }
        let middle_left = px(204, dpi);
        let middle_right = width - px(332, dpi);
        if middle_right > middle_left {
            let filename = st
                .image
                .as_ref()
                .and_then(|image| image.path.file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Luna View".to_string());
            text_line(
                memory,
                &filename,
                rect(middle_left, px(12, dpi), middle_right, px(39, dpi)),
                st.fonts.bold,
                rgb(238, 244, 249),
                DT_LEFT,
            );
            text_line(
                memory,
                if st.image.is_some() {
                    "Drag to pan · Scroll to zoom"
                } else {
                    "A clear space for your images"
                },
                rect(middle_left, px(36, dpi), middle_right, px(61, dpi)),
                st.fonts.small,
                rgb(143, 162, 181),
                DT_LEFT,
            );
        }

        if let Some(image) = st.image.as_ref() {
            let scale = effective_scale(st, view);
            let draw_w = (image.width as f32 * scale).round().clamp(1.0, 100_000.0) as i32;
            let draw_h = (image.height as f32 * scale).round().clamp(1.0, 100_000.0) as i32;
            let center_x = (view.left + view.right) / 2;
            let center_y = (view.top + view.bottom) / 2;
            let x = center_x - draw_w / 2 + st.pan_x.round() as i32;
            let y = center_y - draw_h / 2 + st.pan_y.round() as i32;
            let saved = unsafe { SaveDC(memory) };
            unsafe {
                let _ = IntersectClipRect(memory, view.left, view.top, view.right, view.bottom);
            }
            let shadow = px(5, dpi);
            fill(
                memory,
                rect(
                    x + shadow,
                    y + shadow,
                    x + draw_w + shadow,
                    y + draw_h + shadow,
                ),
                rgb(11, 16, 23),
            );
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: image.width as i32,
                    biHeight: -(image.height as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    biSizeImage: image.pixels.len() as u32,
                    ..Default::default()
                },
                ..Default::default()
            };
            unsafe {
                let _ = SetStretchBltMode(memory, HALFTONE);
                let _ = StretchDIBits(
                    memory,
                    x,
                    y,
                    draw_w,
                    draw_h,
                    0,
                    0,
                    image.width as i32,
                    image.height as i32,
                    Some(image.pixels.as_ptr().cast()),
                    &info,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
                let _ = RestoreDC(memory, saved);
            }
        } else {
            let center_x = width / 2;
            let center_y = (view.top + view.bottom) / 2;
            let image_frame = rect(
                center_x - px(34, dpi),
                center_y - px(102, dpi),
                center_x + px(34, dpi),
                center_y - px(34, dpi),
            );
            panel(
                memory,
                image_frame,
                rgb(31, 45, 59),
                rgb(76, 96, 113),
                px(12, dpi),
            );
            fill(
                memory,
                rect(
                    image_frame.left + px(13, dpi),
                    image_frame.top + px(16, dpi),
                    image_frame.right - px(13, dpi),
                    image_frame.top + px(19, dpi),
                ),
                rgb(235, 115, 58),
            );
            text_line(
                memory,
                "Your images, in focus",
                rect(
                    px(32, dpi),
                    center_y - px(13, dpi),
                    width - px(32, dpi),
                    center_y + px(27, dpi),
                ),
                st.fonts.title,
                rgb(238, 244, 249),
                DT_CENTER,
            );
            text_line(
                memory,
                "Open an image or drop one here",
                rect(
                    px(32, dpi),
                    center_y + px(27, dpi),
                    width - px(32, dpi),
                    center_y + px(62, dpi),
                ),
                st.fonts.body,
                rgb(150, 170, 190),
                DT_CENTER,
            );
            text_line(
                memory,
                "PNG   JPG   WebP   BMP   ICO",
                rect(
                    px(32, dpi),
                    center_y + px(70, dpi),
                    width - px(32, dpi),
                    center_y + px(100, dpi),
                ),
                st.fonts.small,
                rgb(111, 138, 160),
                DT_CENTER,
            );
        }

        let left_status = if st.loading {
            "Opening image…".to_string()
        } else if let Some(status) = st.status.as_ref() {
            status.clone()
        } else if let Some(image) = st.image.as_ref() {
            format!(
                "{} × {} px  ·  {} / {} in folder",
                image.width,
                image.height,
                st.index + 1,
                st.folder.len().max(1)
            )
        } else {
            "Ready · Ctrl+O to open".to_string()
        };
        text_line(
            memory,
            &left_status,
            rect(
                px(20, dpi),
                view.bottom + px(3, dpi),
                width - px(152, dpi),
                height - px(2, dpi),
            ),
            st.fonts.small,
            if st.status.is_some() {
                rgb(240, 154, 102)
            } else {
                rgb(150, 170, 190)
            },
            DT_LEFT,
        );
        if st.image.is_some() {
            text_line(
                memory,
                &format!("{}%", (effective_scale(st, view) * 100.0).round() as i32),
                rect(
                    width - px(116, dpi),
                    view.bottom + px(3, dpi),
                    width - px(20, dpi),
                    height - px(2, dpi),
                ),
                st.fonts.bold,
                rgb(211, 225, 237),
                DT_CENTER,
            );
        }
    });
    unsafe {
        let _ = BitBlt(screen, 0, 0, width, height, Some(memory), 0, 0, SRCCOPY);
        let _ = SelectObject(memory, old_bitmap);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        let _ = EndPaint(hwnd, &ps);
    }
}

extern "system" fn wnd_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_CREATE => {
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
            let (sender, receiver) = mpsc::channel();
            VIEWER.with(|cell| {
                *cell.borrow_mut() = Some(Viewer {
                    dpi,
                    fonts: fonts(dpi),
                    image: None,
                    folder: Vec::new(),
                    index: 0,
                    requested: 0,
                    loading: false,
                    status: None,
                    scale: None,
                    pan_x: 0.0,
                    pan_y: 0.0,
                    dragging: None,
                    did_pan: false,
                    sender,
                    receiver,
                });
            });
            unsafe {
                DragAcceptFiles(hwnd, true);
            }
            LRESULT(0)
        }
        WM_IMAGE_READY => {
            let mut title = None;
            VIEWER.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let Some(st) = borrow.as_mut() else {
                    return;
                };
                while let Ok(loaded) = st.receiver.try_recv() {
                    if loaded.request != st.requested {
                        continue;
                    }
                    st.loading = false;
                    match loaded.result {
                        Ok((image, folder)) => {
                            st.index = folder
                                .iter()
                                .position(|path| path == &image.path)
                                .unwrap_or(0);
                            st.folder = folder;
                            title = Some(format!(
                                "{} — Luna View",
                                image.path.file_name().unwrap_or_default().to_string_lossy()
                            ));
                            st.image = Some(image);
                            st.scale = None;
                            st.pan_x = 0.0;
                            st.pan_y = 0.0;
                            st.status = None;
                        }
                        Err(error) => st.status = Some(error),
                    }
                }
            });
            if let Some(title) = title {
                let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
                unsafe {
                    let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
                }
            }
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        WM_SIZE => {
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let dpi = (wparam.0 & 0xffff) as u32;
            let suggested = unsafe { &*(lparam.0 as *const RECT) };
            VIEWER.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    let old = std::mem::replace(&mut st.fonts, fonts(dpi));
                    destroy_fonts(old);
                    st.dpi = dpi;
                }
            });
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_DROPFILES => {
            let drop = HDROP(wparam.0 as *mut core::ffi::c_void);
            let length = unsafe { DragQueryFileW(drop, 0, None) };
            let path = if length > 0 {
                let mut buffer = vec![0u16; length as usize + 1];
                let copied = unsafe { DragQueryFileW(drop, 0, Some(&mut buffer)) };
                Some(PathBuf::from(String::from_utf16_lossy(
                    &buffer[..copied as usize],
                )))
            } else {
                None
            };
            unsafe {
                DragFinish(drop);
            }
            if let Some(path) = path {
                request_image(hwnd, path);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let ctrl = unsafe { GetKeyState(i32::from(VK_CONTROL.0)) < 0 };
            match wparam.0 {
                0x4f if ctrl => open_dialog(hwnd),  // Ctrl+O
                0x43 if ctrl => copy_current(hwnd), // Ctrl+C
                key if key == VK_LEFT.0 as usize => step_image(hwnd, -1),
                key if key == VK_RIGHT.0 as usize => step_image(hwnd, 1),
                0x46 => set_scale(hwnd, None),      // F: fit
                0x31 => set_scale(hwnd, Some(1.0)), // 1: actual size
                _ => {}
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xffff) as i16 as i32;
            let mut point = POINT {
                x: (lparam.0 as u32 & 0xffff) as i16 as i32,
                y: ((lparam.0 as u32 >> 16) & 0xffff) as i16 as i32,
            };
            unsafe {
                let _ = ScreenToClient(hwnd, &mut point);
            }
            zoom_at(hwnd, point, delta);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 as u32 & 0xffff) as i16 as i32;
            let y = ((lparam.0 as u32 >> 16) & 0xffff) as i16 as i32;
            VIEWER.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    let mut client = RECT::default();
                    unsafe {
                        let _ = GetClientRect(hwnd, &mut client);
                    }
                    if st.image.is_some()
                        && in_rect(x, y, view_area(client.right, client.bottom, st.dpi))
                    {
                        st.dragging = Some((x, y));
                        st.did_pan = false;
                        unsafe {
                            let _ = SetCapture(hwnd);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 as u32 & 0xffff) as i16 as i32;
            let y = ((lparam.0 as u32 >> 16) & 0xffff) as i16 as i32;
            let changed = VIEWER.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let Some(st) = borrow.as_mut() else {
                    return false;
                };
                if let Some((old_x, old_y)) = st.dragging {
                    st.pan_x += (x - old_x) as f32;
                    st.pan_y += (y - old_y) as f32;
                    st.did_pan |= x != old_x || y != old_y;
                    st.dragging = Some((x, y));
                    true
                } else {
                    false
                }
            });
            if changed {
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 as u32 & 0xffff) as i16 as i32;
            let y = ((lparam.0 as u32 >> 16) & 0xffff) as i16 as i32;
            let (was_dragging, did_pan, button) = VIEWER.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let Some(st) = borrow.as_mut() else {
                    return (false, false, None);
                };
                let was_dragging = st.dragging.take().is_some();
                let did_pan = st.did_pan;
                st.did_pan = false;
                let mut client = RECT::default();
                unsafe {
                    let _ = GetClientRect(hwnd, &mut client);
                }
                let button = button_rects(client.right, st.dpi)
                    .into_iter()
                    .find(|(_, bounds)| in_rect(x, y, *bounds))
                    .map(|(button, _)| button);
                (was_dragging, did_pan, button)
            });
            if was_dragging {
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            if !did_pan {
                match button {
                    Some(Button::Open) => open_dialog(hwnd),
                    Some(Button::Prev) => step_image(hwnd, -1),
                    Some(Button::Next) => step_image(hwnd, 1),
                    Some(Button::Fit) => set_scale(hwnd, None),
                    Some(Button::Actual) => set_scale(hwnd, Some(1.0)),
                    Some(Button::Copy) => copy_current(hwnd),
                    None => {}
                }
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            VIEWER.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.dragging = None;
                }
            });
            LRESULT(0)
        }
        WM_DESTROY => {
            if let Some(st) = VIEWER.with(|cell| cell.borrow_mut().take()) {
                destroy_fonts(st.fonts);
            }
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let instance: HINSTANCE = unsafe { GetModuleHandleW(None) }
        .map(Into::into)
        .unwrap_or_default();
    let class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        hInstance: instance,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        hIcon: unsafe { LoadIconW(Some(instance), IDI_APPLICATION) }.unwrap_or_default(),
        lpszClassName: w!("LunaViewWindow"),
        ..Default::default()
    };
    unsafe {
        RegisterClassW(&class);
    }
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let window = unsafe {
        CreateWindowExW(
            Default::default(),
            w!("LunaViewWindow"),
            w!("Luna View"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            px(100, dpi),
            px(70, dpi),
            px(1040, dpi),
            px(700, dpi),
            None,
            None,
            Some(instance),
            None,
        )
    }
    .expect("Could not create Luna View window");
    unsafe {
        let enabled: i32 = 1;
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &enabled as *const i32 as *const core::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        );
        let _ = ShowWindow(window, SW_SHOW);
        let _ = UpdateWindow(window);
    }
    if let Some(path) = std::env::args_os().nth(1) {
        request_image(window, Path::new(&path).to_path_buf());
    }
    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&message);
            let _ = DispatchMessageW(&message);
        }
    }
}
