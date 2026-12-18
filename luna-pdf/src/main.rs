#![windows_subsystem = "windows"]

mod pdf;
mod register;

use std::cell::RefCell;
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect,
    RoundRect, SelectObject, SetBkMode, SetStretchBltMode, SetTextColor, StretchDIBits,
    UpdateWindow, BITMAPINFO, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, DIB_RGB_COLORS, DRAW_TEXT_FORMAT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT,
    DT_SINGLELINE, DT_VCENTER, FF_SWISS, HALFTONE, HDC, HFONT, OUT_DEFAULT_PRECIS, PAINTSTRUCT,
    PS_SOLID, SRCCOPY, TRANSPARENT, IntersectClipRect, RestoreDC, SaveDC, ScreenToClient,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_SINGLETHREADED};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_NEXT, VK_NUMPAD0, VK_OEM_MINUS,
    VK_OEM_PLUS, VK_PRIOR, VK_RIGHT, VK_SHIFT, VK_UP,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetMessageW, LoadCursorW,
    LoadIconW, PostQuitMessage, RegisterClassW, SetCursor, SetWindowTextW, ShowWindow,
    TranslateMessage, CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, IDC_ARROW, IDC_HAND, MSG, SW_SHOW,
    WHEEL_DELTA, WM_CAPTURECHANGED, WM_CREATE, WM_DESTROY, WM_DPICHANGED, WM_DROPFILES, WM_ERASEBKGND, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SIZE, WNDCLASSW, WS_OVERLAPPEDWINDOW,
    WS_VISIBLE,
};

use pdf::PdfViewerDoc;
use register::{ensure_pdf_viewer_registered, open_default_pdf_apps_settings};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolbarBtn {
    ToggleSidebar,
    Open,
    PrevPage,
    NextPage,
    ZoomOut,
    FitWidth,
    ZoomIn,
    DefaultPdf,
}

struct HitRect {
    id: ToolbarBtn,
    rect: RECT,
}

#[derive(Clone, Copy)]
struct PageLayout {
    top: i32,
    width: i32,
    height: i32,
}

struct ViewerState {
    hwnd: HWND,
    dpi: u32,
    ui_font: HFONT,
    ui_bold: HFONT,
    empty_title_font: HFONT,
    doc: Option<PdfViewerDoc>,
    page_index: u32,
    zoom: f32,
    fit_width: bool,
    scroll_x: i32,
    max_scroll_x: i32,
    hscroll_track: Option<RECT>,
    hscroll_thumb: Option<RECT>,
    dragging_hscroll: bool,
    hscroll_drag_offset: i32,
    scroll_y: i32,
    page_layouts: Vec<PageLayout>,
    max_scroll_y: i32,
    scroll_anchor: Option<(u32, f32)>,
    sidebar_open: bool,
    sidebar_scroll: i32,
    thumbnail_hits: Vec<(u32, RECT)>,
    last_error: Option<String>,
    hover_btn: Option<ToolbarBtn>,
    buttons: Vec<HitRect>,
}

thread_local! {
    static VIEWER: RefCell<Option<ViewerState>> = const { RefCell::new(None) };
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

fn px(base_96: i32, dpi: u32) -> i32 {
    (((base_96 as i64 * dpi as i64) + 48) / 96) as i32
}

fn sidebar_width(width: i32, dpi: u32, open: bool, has_doc: bool) -> i32 {
    if open && has_doc && width >= px(700, dpi) {
        px(176, dpi)
    } else {
        0
    }
}

fn layout_pages(doc: &PdfViewerDoc, dpi: u32, fit_width: bool, zoom: f32, avail_w: i32) -> Vec<PageLayout> {
    let gap = px(20, dpi);
    let mut top = px(24, dpi);
    let mut pages = Vec::with_capacity(doc.page_count as usize);
    for index in 0..doc.page_count {
        let (aspect_w, aspect_h) = doc.page_aspect_size(index);
        let width = if fit_width {
            avail_w.min(1050).max(160)
        } else {
            ((aspect_w * dpi as f32 / 96.0) * zoom)
                .round().clamp(200.0, 3600.0) as i32
        };
        let height = ((aspect_h / aspect_w) * width as f32).round().max(1.0) as i32;
        pages.push(PageLayout { top, width, height });
        top = top.saturating_add(height).saturating_add(gap);
    }
    pages
}

fn page_at_scroll(pages: &[PageLayout], scroll_y: i32, view_h: i32) -> u32 {
    let view_bottom = scroll_y.saturating_add(view_h);
    pages.iter().enumerate()
        .max_by_key(|(_, page)| {
            (page.top.saturating_add(page.height).min(view_bottom)
                - page.top.max(scroll_y)).max(0)
        })
        .map(|(index, _)| index as u32)
        .unwrap_or(0)
}

fn horizontal_scrollbar(content_w: i32, height: i32, dpi: u32,
    max_scroll_x: i32, scroll_x: i32) -> Option<(RECT, RECT)> {
    if max_scroll_x <= 0 || content_w < px(140, dpi) {
        return None;
    }
    let inset = px(18, dpi);
    let track = RECT {
        left: inset, top: height - px(19, dpi),
        right: content_w - inset, bottom: height - px(6, dpi),
    };
    let track_w = track.right - track.left;
    let thumb_w = ((track_w as i64 * content_w as i64)
        / (content_w + max_scroll_x) as i64)
        .clamp(px(44, dpi) as i64, track_w as i64) as i32;
    let travel = track_w - thumb_w;
    let thumb_left = track.left + ((scroll_x as i64 * travel as i64)
        / max_scroll_x as i64) as i32;
    let thumb = RECT { left: thumb_left, top: track.top,
        right: thumb_left + thumb_w, bottom: track.bottom };
    Some((track, thumb))
}

fn scroll_for_thumb_x(x: i32, track: RECT, thumb: RECT,
    drag_offset: i32, max_scroll_x: i32) -> i32 {
    let travel = (track.right - track.left) - (thumb.right - thumb.left);
    if travel <= 0 || max_scroll_x <= 0 {
        return 0;
    }
    let thumb_position = (x - drag_offset - track.left).clamp(0, travel);
    ((thumb_position as i64 * max_scroll_x as i64) / travel as i64) as i32
}

fn draw_text_line(hdc: HDC, text: &str, rect: &mut RECT, format: DRAW_TEXT_FORMAT) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return;
    }
    unsafe {
        DrawTextW(hdc, &mut wide, rect as *mut RECT, format);
    }
}

fn pt_in_rect(x: i32, y: i32, rc: RECT) -> bool {
    x >= rc.left && x <= rc.right && y >= rc.top && y <= rc.bottom
}

fn build_toolbar_buttons(width: i32, dpi: u32, has_doc: bool) -> Vec<HitRect> {
    let bar_h = px(52, dpi);
    let btn_h = px(34, dpi);
    let top = (bar_h - btn_h) / 2;
    let mut list = Vec::with_capacity(8);

    let mut x = px(12, dpi);
    if has_doc {
        list.push(HitRect {
            id: ToolbarBtn::ToggleSidebar,
            rect: RECT { left: x, top, right: x + px(34, dpi), bottom: top + btn_h },
        });
        x += px(42, dpi);
    }
    let open_w = px(80, dpi);
    list.push(HitRect {
        id: ToolbarBtn::Open,
        rect: RECT {
            left: x,
            top,
            right: x + open_w,
            bottom: top + btn_h,
        },
    });
    x += open_w + px(10, dpi);

    if has_doc {
        let nav_w = px(32, dpi);
        list.push(HitRect {
            id: ToolbarBtn::PrevPage,
            rect: RECT {
                left: x,
                top,
                right: x + nav_w,
                bottom: top + btn_h,
            },
        });
        x += nav_w + px(96, dpi);
        list.push(HitRect {
            id: ToolbarBtn::NextPage,
            rect: RECT {
                left: x,
                top,
                right: x + nav_w,
                bottom: top + btn_h,
            },
        });
    }

    let def_w = px(96, dpi);
    let def_x = (width - def_w - px(14, dpi)).max(x + px(16, dpi));
    list.push(HitRect {
        id: ToolbarBtn::DefaultPdf,
        rect: RECT {
            left: def_x,
            top,
            right: def_x + def_w,
            bottom: top + btn_h,
        },
    });

    if has_doc {
        let plus_w = px(30, dpi);
        let fit_w = px(44, dpi);
        let zoom_right = def_x - px(14, dpi);
        let plus_x = zoom_right - plus_w;
        let fit_x = plus_x - px(52, dpi) - fit_w - px(6, dpi);
        let minus_x = fit_x - plus_w - px(6, dpi);

        if minus_x > x + px(16, dpi) {
            list.push(HitRect {
                id: ToolbarBtn::ZoomOut,
                rect: RECT {
                    left: minus_x,
                    top,
                    right: minus_x + plus_w,
                    bottom: top + btn_h,
                },
            });
            list.push(HitRect {
                id: ToolbarBtn::FitWidth,
                rect: RECT {
                    left: fit_x,
                    top,
                    right: fit_x + fit_w,
                    bottom: top + btn_h,
                },
            });
            list.push(HitRect {
                id: ToolbarBtn::ZoomIn,
                rect: RECT {
                    left: plus_x,
                    top,
                    right: plus_x + plus_w,
                    bottom: top + btn_h,
                },
            });
        }
    }

    list
}

fn open_pdf_path(path: &str) {
    let hwnd = VIEWER.with(|cell| cell.borrow().as_ref().map(|st| st.hwnd));
    let Some(hwnd) = hwnd else {
        return;
    };

    match PdfViewerDoc::open(path) {
        Ok(doc) => {
            let win_title = format!("{} — Luna PDF", doc.title);
            let wide_title: Vec<u16> = win_title.encode_utf16().chain(std::iter::once(0)).collect();
            VIEWER.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.doc = Some(doc);
                    st.page_index = 0;
                    st.fit_width = true;
                    st.zoom = 1.0;
                    st.scroll_x = 0;
                    st.max_scroll_x = 0;
                    st.hscroll_track = None;
                    st.hscroll_thumb = None;
                    st.dragging_hscroll = false;
                    st.scroll_y = 0;
                    st.page_layouts.clear();
                    st.max_scroll_y = 0;
                    st.scroll_anchor = None;
                    st.sidebar_scroll = 0;
                    st.last_error = None;
                }
            });
            unsafe {
                let _ = SetWindowTextW(hwnd, PCWSTR(wide_title.as_ptr()));
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
        Err(err) => {
            VIEWER.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.last_error = Some(err);
                }
            });
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
    }
}

fn show_open_file_dialog(hwnd: HWND) {
    let mut file_buf = vec![0u16; 1024];
    let filter: Vec<u16> = "PDF Documents (*.pdf)\0*.pdf\0All Files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    let ok = unsafe { GetOpenFileNameW(&mut ofn).as_bool() };
    if ok {
        let len = file_buf.iter().position(|&c| c == 0).unwrap_or(0);
        let path = String::from_utf16_lossy(&file_buf[..len]);
        if !path.is_empty() {
            open_pdf_path(&path);
        }
    }
}

fn step_page(delta: isize) {
    let hwnd = VIEWER.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        let doc = st.doc.as_ref()?;
        if doc.page_count == 0 {
            return None;
        }
        let max_idx = (doc.page_count - 1) as isize;
        let next = (st.page_index as isize + delta).clamp(0, max_idx) as u32;
        if next != st.page_index {
            st.page_index = next;
            st.scroll_anchor = Some((next, 0.0));
        }
        Some(st.hwnd)
    });
    if let Some(h) = hwnd {
        unsafe {
            let _ = InvalidateRect(Some(h), None, false);
        }
    }
}

fn adjust_zoom(delta: Option<f32>) {
    let hwnd = VIEWER.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        if let Some(page) = st.page_layouts.get(st.page_index as usize) {
            let fraction = (st.scroll_y - page.top) as f32 / page.height.max(1) as f32;
            st.scroll_anchor = Some((st.page_index, fraction.clamp(0.0, 1.0)));
        }
        match delta {
            Some(d) => {
                st.fit_width = false;
                st.zoom = (st.zoom + d).clamp(0.35, 3.5);
            }
            None => {
                st.fit_width = true;
                st.scroll_x = 0;
            }
        }
        Some(st.hwnd)
    });
    if let Some(h) = hwnd {
        unsafe {
            let _ = InvalidateRect(Some(h), None, false);
        }
    }
}

fn paint_viewer(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };

    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    let w = (rc.right - rc.left).max(1);
    let h = (rc.bottom - rc.top).max(1);

    let mem_dc = unsafe { CreateCompatibleDC(Some(hdc)) };
    let mem_bmp = unsafe { CreateCompatibleBitmap(hdc, w, h) };
    let old_bmp = unsafe { SelectObject(mem_dc, mem_bmp.into()) };

    VIEWER.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return;
        };
        let dpi = st.dpi;
        let bar_h = px(52, dpi);
        let pad = px(24, dpi);
        let has_doc = st.doc.is_some();
        let side_w = sidebar_width(w, dpi, st.sidebar_open, has_doc);
        let content_w = w - side_w;
        st.buttons = build_toolbar_buttons(w, dpi, has_doc);
        st.thumbnail_hits.clear();

        unsafe {
            // Canvas background
            let canvas_br = CreateSolidBrush(rgb(77, 79, 84));
            let _ = FillRect(mem_dc, &rc, canvas_br);
            let _ = DeleteObject(canvas_br.into());

            // Top bar
            let bar_rc = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: bar_h,
            };
            let bar_br = CreateSolidBrush(rgb(34, 36, 40));
            let _ = FillRect(mem_dc, &bar_rc, bar_br);
            let _ = DeleteObject(bar_br.into());

            let div_rc = RECT {
                left: 0,
                top: bar_h - 1,
                right: w,
                bottom: bar_h,
            };
            let div_br = CreateSolidBrush(rgb(59, 62, 68));
            let _ = FillRect(mem_dc, &div_rc, div_br);
            let _ = DeleteObject(div_br.into());

            let _ = SetBkMode(mem_dc, TRANSPARENT);
            let old_f = SelectObject(mem_dc, st.ui_font.into());

            for b in &st.buttons {
                let hovered = st.hover_btn == Some(b.id);
                let is_primary = b.id == ToolbarBtn::Open;
                let (bg, border, fg, label) = match b.id {
                    ToolbarBtn::ToggleSidebar => (
                        if st.sidebar_open { rgb(65, 75, 91) } else if hovered { rgb(61, 64, 70) } else { rgb(43, 45, 50) },
                        rgb(70, 74, 81), rgb(236, 239, 244), "▤",
                    ),
                    ToolbarBtn::Open => (
                        if hovered { rgb(72, 108, 178) } else { rgb(55, 88, 153) },
                        rgb(72, 108, 178), rgb(255, 255, 255), "Open",
                    ),
                    ToolbarBtn::PrevPage => (
                        if hovered { rgb(61, 64, 70) } else { rgb(43, 45, 50) },
                        rgb(70, 74, 81), rgb(236, 239, 244), "‹",
                    ),
                    ToolbarBtn::NextPage => (
                        if hovered { rgb(61, 64, 70) } else { rgb(43, 45, 50) },
                        rgb(70, 74, 81), rgb(236, 239, 244), "›",
                    ),
                    ToolbarBtn::ZoomOut => (
                        if hovered { rgb(61, 64, 70) } else { rgb(43, 45, 50) },
                        rgb(70, 74, 81), rgb(236, 239, 244), "−",
                    ),
                    ToolbarBtn::FitWidth => (
                        if st.fit_width { rgb(65, 75, 91) } else if hovered { rgb(61, 64, 70) } else { rgb(43, 45, 50) },
                        rgb(70, 74, 81),
                        if st.fit_width { rgb(168, 197, 255) } else { rgb(236, 239, 244) }, "Fit",
                    ),
                    ToolbarBtn::ZoomIn => (
                        if hovered { rgb(61, 64, 70) } else { rgb(43, 45, 50) },
                        rgb(70, 74, 81), rgb(236, 239, 244), "+",
                    ),
                    ToolbarBtn::DefaultPdf => (
                        if hovered { rgb(61, 64, 70) } else { rgb(43, 45, 50) },
                        rgb(70, 74, 81), rgb(236, 239, 244), "Set default",
                    ),
                };

                let br = CreateSolidBrush(bg);
                let pen = CreatePen(PS_SOLID, 1, border);
                let op = SelectObject(mem_dc, pen.into());
                let ob = SelectObject(mem_dc, br.into());
                let _ = RoundRect(
                    mem_dc,
                    b.rect.left,
                    b.rect.top,
                    b.rect.right,
                    b.rect.bottom,
                    px(8, dpi),
                    px(8, dpi),
                );
                SelectObject(mem_dc, ob);
                SelectObject(mem_dc, op);
                let _ = DeleteObject(br.into());
                let _ = DeleteObject(pen.into());

                if is_primary {
                    SelectObject(mem_dc, st.ui_bold.into());
                } else {
                    SelectObject(mem_dc, st.ui_font.into());
                }
                let _ = SetTextColor(mem_dc, fg);
                let mut tr = b.rect;
                draw_text_line(
                    mem_dc,
                    label,
                    &mut tr,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }

            let mut view_h = (h - bar_h).max(1);
            let avail_w = (content_w - pad * 2).max(160);

            if let Some(doc) = st.doc.as_mut() {
                let page_count = doc.page_count.max(1);
                st.page_layouts = layout_pages(doc, dpi, st.fit_width, st.zoom, avail_w);
                let total_h = st.page_layouts.last()
                    .map(|page| page.top.saturating_add(page.height).saturating_add(pad))
                    .unwrap_or(0);
                st.max_scroll_y = (total_h - view_h).max(0);
                if let Some((page_index, fraction)) = st.scroll_anchor.take() {
                    if let Some(page) = st.page_layouts.get(page_index as usize) {
                        st.scroll_y = page.top.saturating_add((page.height as f32 * fraction) as i32);
                    }
                }
                st.scroll_y = st.scroll_y.clamp(0, st.max_scroll_y);
                st.page_index = page_at_scroll(&st.page_layouts, st.scroll_y, view_h)
                    .min(page_count - 1);
                st.max_scroll_x = st.page_layouts.get(st.page_index as usize)
                    .map(|page| (page.width + pad * 2 - content_w).max(0))
                    .unwrap_or(0);
                st.scroll_x = st.scroll_x.clamp(0, st.max_scroll_x);
                if st.max_scroll_x > 0 {
                    view_h = (view_h - px(25, dpi)).max(1);
                    st.max_scroll_y = (total_h - view_h).max(0);
                }
                let content_bottom = bar_h + view_h;
                let page_idx = st.page_index;
                let (aspect_w, _) = doc.page_aspect_size(page_idx);
                if st.fit_width {
                    let display_width = st.page_layouts.get(page_idx as usize)
                        .map(|page| page.width).unwrap_or(avail_w);
                    st.zoom = (display_width as f32 / (aspect_w * dpi as f32 / 96.0))
                        .clamp(0.35, 3.5);
                }

                // Page label between < and >
                let mut page_rc = RECT {
                    left: px(178, dpi),
                    top: 0,
                    right: px(266, dpi),
                    bottom: bar_h,
                };
                SelectObject(mem_dc, st.ui_bold.into());
                let _ = SetTextColor(mem_dc, rgb(238, 241, 245));
                let page_lbl = format!("{} / {}", page_idx + 1, page_count);
                draw_text_line(
                    mem_dc,
                    &page_lbl,
                    &mut page_rc,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );

                // Zoom percentage label right of Fit button
                if let Some(fit_btn) = st.buttons.iter().find(|b| b.id == ToolbarBtn::FitWidth) {
                    let mut z_rc = RECT {
                        left: fit_btn.rect.right + px(4, dpi),
                        top: 0,
                        right: fit_btn.rect.right + px(54, dpi),
                        bottom: bar_h,
                    };
                    SelectObject(mem_dc, st.ui_font.into());
                    let _ = SetTextColor(mem_dc, rgb(205, 210, 219));
                    let z_txt = format!("{}%", (st.zoom * 100.0).round() as i32);
                    draw_text_line(
                        mem_dc,
                        &z_txt,
                        &mut z_rc,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                }

                // Title in middle if room
                let title_left = px(338, dpi);
                let title_right = st
                    .buttons
                    .iter()
                    .find(|b| b.id == ToolbarBtn::ZoomOut)
                    .map(|b| b.rect.left - px(14, dpi))
                    .unwrap_or(w - px(120, dpi));
                if title_right > title_left + px(80, dpi) {
                    let mut t_rc = RECT {
                        left: title_left,
                        top: 0,
                        right: title_right,
                        bottom: bar_h,
                    };
                    SelectObject(mem_dc, st.ui_font.into());
                    let _ = SetTextColor(mem_dc, rgb(215, 218, 224));
                    let title_text = doc.title.clone();
                    draw_text_line(
                        mem_dc,
                        &title_text,
                        &mut t_rc,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                }

                let scroll_geometry = horizontal_scrollbar(
                    content_w, h, dpi, st.max_scroll_x, st.scroll_x);
                st.hscroll_track = scroll_geometry.map(|(track, _)| track);
                st.hscroll_thumb = scroll_geometry.map(|(_, thumb)| thumb);
                let page_dc = SaveDC(mem_dc);
                let _ = IntersectClipRect(mem_dc, 0, bar_h, content_w, content_bottom);
                for (index, page) in st.page_layouts.iter().copied().enumerate() {
                    let dest_y = bar_h.saturating_add(page.top).saturating_sub(st.scroll_y);
                    if dest_y >= content_bottom || dest_y.saturating_add(page.height) <= bar_h {
                        continue;
                    }
                    let dest_x = if page.width + pad * 2 <= content_w {
                        (content_w - page.width) / 2
                    } else {
                        pad - st.scroll_x
                    };
                    match doc.render_page(index as u32, page.width as u32) {
                        Ok(bmp) => {
                            let border_rc = RECT {
                                left: dest_x - 1, top: dest_y - 1,
                                right: dest_x + page.width + 1,
                                bottom: dest_y + page.height + 1,
                            };
                            let border_br = CreateSolidBrush(rgb(44, 46, 50));
                            let _ = FillRect(mem_dc, &border_rc, border_br);
                            let _ = DeleteObject(border_br.into());
                            let bmi_ptr = bmp.raw_bmp.as_ptr().add(14) as *const BITMAPINFO;
                            let bits_ptr = bmp.raw_bmp.as_ptr().add(bmp.pixel_offset);
                            let _ = SetStretchBltMode(mem_dc, HALFTONE);
                            let _ = StretchDIBits(mem_dc, dest_x, dest_y, page.width, page.height,
                                0, 0, bmp.width, bmp.height,
                                Some(bits_ptr as *const core::ffi::c_void), bmi_ptr,
                                DIB_RGB_COLORS, SRCCOPY);
                        }
                        Err(err) => {
                        let mut err_rc = RECT {
                            left: pad, top: dest_y,
                            right: content_w - pad, bottom: dest_y + px(48, dpi),
                        };
                        SelectObject(mem_dc, st.ui_bold.into());
                        let _ = SetTextColor(mem_dc, rgb(255, 160, 160));
                        draw_text_line(
                            mem_dc,
                            &err,
                            &mut err_rc,
                            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                        );
                        }
                    }
                }
                let _ = RestoreDC(mem_dc, page_dc);

                if let Some((track, thumb)) = scroll_geometry {
                    let strip = RECT { left: 0, top: content_bottom, right: content_w, bottom: h };
                    let strip_br = CreateSolidBrush(rgb(42, 44, 49));
                    let _ = FillRect(mem_dc, &strip, strip_br);
                    let _ = DeleteObject(strip_br.into());
                    let track_br = CreateSolidBrush(rgb(71, 74, 81));
                    let _ = FillRect(mem_dc, &track, track_br);
                    let _ = DeleteObject(track_br.into());
                    let thumb_br = CreateSolidBrush(if st.dragging_hscroll {
                        rgb(168, 197, 255)
                    } else {
                        rgb(138, 180, 248)
                    });
                    let _ = FillRect(mem_dc, &thumb, thumb_br);
                    let _ = DeleteObject(thumb_br.into());
                }

                if side_w > 0 {
                    let side_rc = RECT { left: content_w, top: bar_h, right: w, bottom: h };
                    let side_br = CreateSolidBrush(rgb(42, 44, 49));
                    let _ = FillRect(mem_dc, &side_rc, side_br);
                    let _ = DeleteObject(side_br.into());
                    let sep_rc = RECT { left: content_w, top: bar_h, right: content_w + 1, bottom: h };
                    let sep_br = CreateSolidBrush(rgb(65, 68, 73));
                    let _ = FillRect(mem_dc, &sep_rc, sep_br);
                    let _ = DeleteObject(sep_br.into());

                    let mut heading = RECT {
                        left: content_w + px(18, dpi), top: bar_h + px(8, dpi),
                        right: w - px(10, dpi), bottom: bar_h + px(36, dpi),
                    };
                    SelectObject(mem_dc, st.ui_bold.into());
                    let _ = SetTextColor(mem_dc, rgb(226, 229, 234));
                    draw_text_line(mem_dc, "Pages", &mut heading, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

                    let row_h = px(188, dpi);
                    let list_top = bar_h + px(42, dpi);
                    let max_side_scroll = (doc.page_count as i32 * row_h - (h - list_top)).max(0);
                    st.sidebar_scroll = st.sidebar_scroll.clamp(0, max_side_scroll);
                    let first = (st.sidebar_scroll / row_h).max(0) as u32;
                    let visible = ((h - list_top) / row_h).max(0) as u32 + 2;
                    let thumb_dc = SaveDC(mem_dc);
                    let _ = IntersectClipRect(mem_dc, content_w + 1, list_top, w, h);
                    for idx in first..(first + visible).min(doc.page_count) {
                        let row_top = list_top + idx as i32 * row_h - st.sidebar_scroll;
                        let thumb_box = RECT {
                            left: content_w + px(22, dpi), top: row_top,
                            right: w - px(22, dpi), bottom: row_top + px(158, dpi),
                        };
                        let active = idx == page_idx;
                        let frame_br = CreateSolidBrush(if active { rgb(138, 180, 248) } else { rgb(69, 72, 78) });
                        let _ = FillRect(mem_dc, &thumb_box, frame_br);
                        let _ = DeleteObject(frame_br.into());
                        let inner = RECT {
                            left: thumb_box.left + px(2, dpi), top: thumb_box.top + px(2, dpi),
                            right: thumb_box.right - px(2, dpi), bottom: thumb_box.bottom - px(2, dpi),
                        };
                        let inner_br = CreateSolidBrush(rgb(57, 59, 64));
                        let _ = FillRect(mem_dc, &inner, inner_br);
                        let _ = DeleteObject(inner_br.into());
                        if let Ok(thumb) = doc.render_thumbnail(idx) {
                            let inner_w = (thumb_box.right - thumb_box.left - px(6, dpi)).max(1);
                            let inner_h = (thumb_box.bottom - thumb_box.top - px(6, dpi)).max(1);
                            let scale = (inner_w as f32 / thumb.width as f32)
                                .min(inner_h as f32 / thumb.height as f32);
                            let tw = (thumb.width as f32 * scale).round() as i32;
                            let th = (thumb.height as f32 * scale).round() as i32;
                            let tx = (thumb_box.left + thumb_box.right - tw) / 2;
                            let ty = (thumb_box.top + thumb_box.bottom - th) / 2;
                            let bmi = thumb.raw_bmp.as_ptr().add(14) as *const BITMAPINFO;
                            let bits = thumb.raw_bmp.as_ptr().add(thumb.pixel_offset);
                            let _ = StretchDIBits(mem_dc, tx, ty, tw, th, 0, 0,
                                thumb.width, thumb.height, Some(bits as *const core::ffi::c_void),
                                bmi, DIB_RGB_COLORS, SRCCOPY);
                        }
                        let mut number = RECT {
                            left: thumb_box.left, top: thumb_box.bottom + px(2, dpi),
                            right: thumb_box.right, bottom: thumb_box.bottom + px(24, dpi),
                        };
                        SelectObject(mem_dc, st.ui_font.into());
                        let _ = SetTextColor(mem_dc, if active { rgb(168, 197, 255) } else { rgb(183, 187, 195) });
                        draw_text_line(mem_dc, &(idx + 1).to_string(), &mut number,
                            DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                        st.thumbnail_hits.push((idx, RECT {
                            left: thumb_box.left, top: row_top, right: thumb_box.right,
                            bottom: row_top + row_h,
                        }));
                    }
                    let _ = RestoreDC(mem_dc, thumb_dc);
                }
            } else {
                // Clean welcome / drop-zone screen
                let center_y = bar_h + view_h / 2;
                let mut h_rc = RECT {
                    left: pad,
                    top: center_y - px(44, dpi),
                    right: w - pad,
                    bottom: center_y - px(4, dpi),
                };
                SelectObject(mem_dc, st.empty_title_font.into());
                let _ = SetTextColor(mem_dc, rgb(239, 242, 246));
                draw_text_line(
                    mem_dc,
                    "Luna PDF Reader",
                    &mut h_rc,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );

                let msg = st
                    .last_error
                    .as_deref()
                    .unwrap_or("Drop a PDF here or choose Open (Ctrl+O)");
                let mut sub_rc = RECT {
                    left: pad,
                    top: center_y,
                    right: w - pad,
                    bottom: center_y + px(34, dpi),
                };
                SelectObject(mem_dc, st.ui_font.into());
                let _ = SetTextColor(
                    mem_dc,
                    if st.last_error.is_some() {
                        rgb(255, 160, 160)
                    } else {
                        rgb(194, 198, 207)
                    },
                );
                draw_text_line(
                    mem_dc,
                    msg,
                    &mut sub_rc,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }

            SelectObject(mem_dc, old_f);
        }
    });

    unsafe {
        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem_dc), 0, 0, SRCCOPY);
        SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(mem_bmp.into());
        let _ = DeleteDC(mem_dc);
        let _ = EndPaint(hwnd, &ps);
    }
}

extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let _cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
            unsafe {
                DragAcceptFiles(hwnd, true);
            }

            let ui_font = unsafe {
                CreateFontW(
                    -px(13, dpi),
                    0,
                    0,
                    0,
                    400,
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
            };
            let ui_bold = unsafe {
                CreateFontW(
                    -px(13, dpi),
                    0,
                    0,
                    0,
                    600,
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
            };
            let empty_title_font = unsafe {
                CreateFontW(
                    -px(24, dpi),
                    0,
                    0,
                    0,
                    700,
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
            };

            VIEWER.with(|cell| {
                *cell.borrow_mut() = Some(ViewerState {
                    hwnd,
                    dpi,
                    ui_font,
                    ui_bold,
                    empty_title_font,
                    doc: None,
                    page_index: 0,
                    zoom: 1.0,
                    fit_width: true,
                    scroll_x: 0,
                    max_scroll_x: 0,
                    hscroll_track: None,
                    hscroll_thumb: None,
                    dragging_hscroll: false,
                    hscroll_drag_offset: 0,
                    scroll_y: 0,
                    page_layouts: Vec::new(),
                    max_scroll_y: 0,
                    scroll_anchor: None,
                    sidebar_open: true,
                    sidebar_scroll: 0,
                    thumbnail_hits: Vec::new(),
                    last_error: None,
                    hover_btn: None,
                    buttons: Vec::new(),
                });
            });
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as u32;
            let suggested = unsafe { &*(lparam.0 as *const RECT) };
            VIEWER.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.dpi = new_dpi.max(96);
                }
            });
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER
                        | windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE,
                );
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let grabbed = VIEWER.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let st = borrow.as_mut()?;
                let (track, thumb) = (st.hscroll_track?, st.hscroll_thumb?);
                if x < track.left || x > track.right
                    || y < track.top - px(6, st.dpi) || y > track.bottom + px(6, st.dpi) {
                    return None;
                }
                st.hscroll_drag_offset = if x >= thumb.left && x <= thumb.right {
                    x - thumb.left
                } else {
                    (thumb.right - thumb.left) / 2
                };
                st.dragging_hscroll = true;
                st.scroll_x = scroll_for_thumb_x(x, track, thumb,
                    st.hscroll_drag_offset, st.max_scroll_x);
                Some(())
            });
            if grabbed.is_some() {
                unsafe {
                    let _ = SetCapture(hwnd);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let (changed, over_btn) = VIEWER.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let Some(st) = borrow.as_mut() else {
                    return (false, false);
                };
                if st.dragging_hscroll {
                    if let (Some(track), Some(thumb)) = (st.hscroll_track, st.hscroll_thumb) {
                        let next_x = scroll_for_thumb_x(x, track, thumb,
                            st.hscroll_drag_offset, st.max_scroll_x);
                        let changed = next_x != st.scroll_x;
                        st.scroll_x = next_x;
                        return (changed, true);
                    }
                }
                let next = st
                    .buttons
                    .iter()
                    .find(|b| pt_in_rect(x, y, b.rect))
                    .map(|b| b.id);
                let ch = st.hover_btn != next;
                st.hover_btn = next;
                let over_thumb = st.thumbnail_hits.iter().any(|(_, rc)| pt_in_rect(x, y, *rc));
                let over_scrollbar = st.hscroll_track.map(|track| {
                    x >= track.left && x <= track.right
                        && y >= track.top - px(6, st.dpi)
                        && y <= track.bottom + px(6, st.dpi)
                }).unwrap_or(false);
                (ch, next.is_some() || over_thumb || over_scrollbar)
            });
            unsafe {
                if over_btn {
                    if let Ok(hand) = LoadCursorW(None, IDC_HAND) {
                        let _ = SetCursor(Some(hand));
                    }
                } else if let Ok(arrow) = LoadCursorW(None, IDC_ARROW) {
                    let _ = SetCursor(Some(arrow));
                }
                if changed {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let was_dragging = VIEWER.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let Some(st) = borrow.as_mut() else { return false; };
                let was_dragging = st.dragging_hscroll;
                st.dragging_hscroll = false;
                was_dragging
            });
            if was_dragging {
                unsafe {
                    let _ = ReleaseCapture();
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                return LRESULT(0);
            }
            let btn = VIEWER.with(|cell| {
                let borrow = cell.borrow();
                let st = borrow.as_ref()?;
                st.buttons
                    .iter()
                    .find(|b| pt_in_rect(x, y, b.rect))
                    .map(|b| b.id)
            });
            if btn.is_none() {
                let selected = VIEWER.with(|cell| {
                    let mut borrow = cell.borrow_mut();
                    let st = borrow.as_mut()?;
                    let page = st.thumbnail_hits.iter()
                        .find(|(_, rc)| pt_in_rect(x, y, *rc))?.0;
                    st.page_index = page;
                    st.scroll_x = 0;
                    st.scroll_anchor = Some((page, 0.0));
                    Some(())
                });
                if selected.is_some() {
                    unsafe { let _ = InvalidateRect(Some(hwnd), None, false); }
                    return LRESULT(0);
                }
            }
            match btn {
                Some(ToolbarBtn::ToggleSidebar) => {
                    VIEWER.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            if let Some(page) = st.page_layouts.get(st.page_index as usize) {
                                let fraction = (st.scroll_y - page.top) as f32 / page.height.max(1) as f32;
                                st.scroll_anchor = Some((st.page_index, fraction.clamp(0.0, 1.0)));
                            }
                            st.sidebar_open = !st.sidebar_open;
                            st.scroll_x = 0;
                        }
                    });
                    unsafe { let _ = InvalidateRect(Some(hwnd), None, false); }
                }
                Some(ToolbarBtn::Open) => show_open_file_dialog(hwnd),
                Some(ToolbarBtn::PrevPage) => step_page(-1),
                Some(ToolbarBtn::NextPage) => step_page(1),
                Some(ToolbarBtn::ZoomOut) => adjust_zoom(Some(-0.15)),
                Some(ToolbarBtn::FitWidth) => adjust_zoom(None),
                Some(ToolbarBtn::ZoomIn) => adjust_zoom(Some(0.15)),
                Some(ToolbarBtn::DefaultPdf) => open_default_pdf_apps_settings(),
                None => {}
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            VIEWER.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.dragging_hscroll = false;
                }
            });
            unsafe { let _ = InvalidateRect(Some(hwnd), None, false); }
            LRESULT(0)
        }
        WM_DROPFILES => {
            let hdrop = HDROP(wparam.0 as *mut core::ffi::c_void);
            let len = unsafe { DragQueryFileW(hdrop, 0, None) };
            let dropped = if len > 0 {
                let mut buf = vec![0u16; (len as usize) + 1];
                let copied = unsafe { DragQueryFileW(hdrop, 0, Some(&mut buf)) };
                Some(String::from_utf16_lossy(&buf[..copied as usize]))
            } else {
                None
            };
            unsafe {
                DragFinish(hdrop);
            }
            if let Some(path) = dropped {
                open_pdf_path(&path);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let ctrl = unsafe { GetKeyState(i32::from(VK_CONTROL.0)) < 0 };
            let shift = unsafe { GetKeyState(i32::from(VK_SHIFT.0)) < 0 };
            if ctrl {
                let step = if delta > 0 { 0.12 } else { -0.12 };
                adjust_zoom(Some(step));
                return LRESULT(0);
            }
            if delta == 0 {
                return LRESULT(0);
            }
            let mut pointer = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            unsafe { let _ = ScreenToClient(hwnd, &mut pointer); }
            let changed = VIEWER.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let st = borrow.as_mut()?;
                st.doc.as_ref()?;
                let mut rc = RECT::default();
                unsafe { let _ = GetClientRect(hwnd, &mut rc); }
                let width = rc.right - rc.left;
                let side_w = sidebar_width(width, st.dpi, st.sidebar_open, true);
                let scroll_amt = -(delta.clamp(-(WHEEL_DELTA as i32), WHEEL_DELTA as i32)
                    * px(72, st.dpi) / WHEEL_DELTA as i32);
                if scroll_amt == 0 {
                    return Some(());
                }
                if side_w > 0 && pointer.x >= width - side_w {
                    st.sidebar_scroll = (st.sidebar_scroll + scroll_amt).max(0);
                    return Some(());
                }
                if shift {
                    st.scroll_x = st.scroll_x.saturating_add(scroll_amt)
                        .clamp(0, st.max_scroll_x);
                    return Some(());
                }
                st.scroll_y = st.scroll_y.saturating_add(scroll_amt)
                    .clamp(0, st.max_scroll_y);
                Some(())
            });
            if changed.is_some() {
                unsafe { let _ = InvalidateRect(Some(hwnd), None, false); }
            }
            LRESULT(0)
        }
        WM_MOUSEHWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let changed = VIEWER.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let st = borrow.as_mut()?;
                st.doc.as_ref()?;
                let amount = delta.clamp(-(WHEEL_DELTA as i32), WHEEL_DELTA as i32)
                    * px(72, st.dpi) / WHEEL_DELTA as i32;
                st.scroll_x = st.scroll_x.saturating_add(amount)
                    .clamp(0, st.max_scroll_x);
                Some(())
            });
            if changed.is_some() {
                unsafe { let _ = InvalidateRect(Some(hwnd), None, false); }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            let ctrl = unsafe { GetKeyState(i32::from(VK_CONTROL.0)) < 0 };
            if ctrl && vk == u16::from(b'O') {
                show_open_file_dialog(hwnd);
                return LRESULT(0);
            }
            if ctrl && (vk == VK_OEM_PLUS.0 || vk == 0x6B) {
                adjust_zoom(Some(0.15));
                return LRESULT(0);
            }
            if ctrl && (vk == VK_OEM_MINUS.0 || vk == 0x6D) {
                adjust_zoom(Some(-0.15));
                return LRESULT(0);
            }
            if ctrl && (vk == u16::from(b'0') || vk == VK_NUMPAD0.0) {
                adjust_zoom(None);
                return LRESULT(0);
            }
            match vk {
                k if k == VK_RIGHT.0 || k == VK_NEXT.0 => step_page(1),
                k if k == VK_LEFT.0 || k == VK_PRIOR.0 => step_page(-1),
                k if k == VK_HOME.0 || k == VK_END.0 => {
                    VIEWER.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            st.scroll_anchor = None;
                            st.scroll_y = if k == VK_HOME.0 { 0 } else { st.max_scroll_y };
                        }
                    });
                    unsafe { let _ = InvalidateRect(Some(hwnd), None, false); }
                }
                k if k == VK_DOWN.0 => {
                    let moved = VIEWER.with(|cell| {
                        let mut b = cell.borrow_mut();
                        let st = b.as_mut()?;
                        st.scroll_y = st.scroll_y.saturating_add(px(48, st.dpi))
                            .min(st.max_scroll_y);
                        Some(())
                    });
                    if moved.is_some() {
                        unsafe {
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                    }
                }
                k if k == VK_UP.0 => {
                    let moved = VIEWER.with(|cell| {
                        let mut b = cell.borrow_mut();
                        let st = b.as_mut()?;
                        st.scroll_y = (st.scroll_y - px(48, st.dpi)).max(0);
                        Some(())
                    });
                    if moved.is_some() {
                        unsafe {
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_PAINT => {
            paint_viewer(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            if let Some(st) = VIEWER.with(|cell| cell.borrow_mut().take()) {
                unsafe {
                    let _ = DeleteObject(st.ui_font.into());
                    let _ = DeleteObject(st.ui_bold.into());
                    let _ = DeleteObject(st.empty_title_font.into());
                }
            }
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn main() {
    unsafe {
        let _ = RoInitialize(RO_INIT_SINGLETHREADED);
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let _ = ensure_pdf_viewer_registered();
    let launch_pdf = std::env::args()
        .skip(1)
        .map(|s| s.trim().trim_matches('"').to_string())
        .find(|s| !s.is_empty() && !s.starts_with('-'));

    let hinst: HINSTANCE = unsafe { GetModuleHandleW(None) }
        .map(Into::into)
        .unwrap_or_default();

    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinst,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        hIcon: unsafe { LoadIconW(Some(hinst), PCWSTR(std::ptr::without_provenance::<u16>(1))) }
            .unwrap_or_default(),
        lpszClassName: w!("LunaPdfViewerClass"),
        ..Default::default()
    };

    unsafe {
        RegisterClassW(&wc);
    }

    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            w!("LunaPdfViewerClass"),
            w!("Luna PDF"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            120,
            70,
            1060,
            780,
            None,
            None,
            Some(hinst),
            None,
        )
    }
    .expect("Failed to create Luna PDF window");

    if let Some(path) = launch_pdf {
        open_pdf_path(&path);
    }

    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = UpdateWindow(hwnd);
    }

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&msg);
            let _ = DispatchMessageW(&msg);
        }
    }

    unsafe {
        RoUninitialize();
    }
}
