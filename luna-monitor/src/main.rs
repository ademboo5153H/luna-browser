#![windows_subsystem = "windows"]

mod metrics;

use std::cell::RefCell;

use metrics::{ProcessGroup, Sampler, Snapshot};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect,
    RoundRect, SelectObject, SetBkMode, SetTextColor, UpdateWindow, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE,
    DT_VCENTER, FF_SWISS, HDC, HFONT, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY,
    TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, FindWindowW, GetClientRect, GetCursorPos, GetMessageW, IsWindowVisible,
    LoadCursorW, LoadIconW, PostQuitMessage, RegisterClassW, SetForegroundWindow, SetTimer,
    ShowWindow, TrackPopupMenu, TranslateMessage, CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, IDC_ARROW,
    IDI_APPLICATION, MF_SEPARATOR, MF_STRING, MSG, SIZE_MINIMIZED, SW_HIDE, SW_RESTORE, SW_SHOW,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, WM_APP, WM_CLOSE, WM_CREATE, WM_DESTROY,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_MOUSEWHEEL, WM_PAINT,
    WM_RBUTTONUP, WM_SIZE, WM_TIMER, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

const WM_TRAY: u32 = WM_APP + 1;
const TIMER_ID: usize = 1;
const MENU_OPEN: usize = 1001;
const MENU_PAUSE: usize = 1002;
const MENU_EXIT: usize = 1003;
const ROW_HEIGHT: i32 = 34;

struct Fonts {
    title: HFONT,
    large: HFONT,
    body: HFONT,
    bold: HFONT,
    small: HFONT,
}

struct UiState {
    sampler: Sampler,
    snapshot: Snapshot,
    selected: Option<u32>,
    scroll: usize,
    paused: bool,
    dpi: u32,
    fonts: Fonts,
    tray_added: bool,
}

thread_local! {
    static UI: RefCell<Option<UiState>> = const { RefCell::new(None) };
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

fn text_line(hdc: HDC, value: &str, mut bounds: RECT, font: HFONT, color: COLORREF) {
    let mut wide: Vec<u16> = value.encode_utf16().collect();
    if wide.is_empty() {
        return;
    }
    unsafe {
        let old_font = SelectObject(hdc, font.into());
        let _ = SetTextColor(hdc, color);
        let _ = DrawTextW(
            hdc,
            &mut wide,
            &mut bounds,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
        );
        let _ = SelectObject(hdc, old_font);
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

fn fmt_mib(bytes: u64) -> String {
    let mb = bytes as f64 / 1_048_576.0;
    if mb >= 100.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{mb:.1} MB")
    }
}

fn fmt_group_ram(group: &ProcessGroup) -> String {
    let amount = fmt_mib(group.private_bytes);
    if group.unreadable == 0 {
        amount
    } else {
        format!("≥ {amount}")
    }
}

fn fmt_cpu(value: f64) -> String {
    if value < 0.05 {
        "0%".to_string()
    } else if value < 10.0 {
        format!("{value:.1}%")
    } else {
        format!("{value:.0}%")
    }
}

fn group_for_selected<'a>(st: &'a UiState) -> Option<&'a ProcessGroup> {
    st.selected.and_then(|pid| {
        st.snapshot
            .groups
            .iter()
            .find(|group| group.root_pid == pid)
    })
}

fn row_count(st: &UiState) -> usize {
    group_for_selected(st)
        .map(|group| group.processes.len())
        .unwrap_or(st.snapshot.groups.len())
}

fn table_geometry(height: i32, dpi: u32) -> (i32, usize) {
    let start = px(335, dpi);
    let row_height = px(ROW_HEIGHT, dpi);
    let available = (height - start - px(50, dpi)).max(row_height);
    (start, (available / row_height).max(1) as usize)
}

fn draw_card(
    hdc: HDC,
    bounds: RECT,
    label: &str,
    value: &str,
    detail: &str,
    fraction: f64,
    st: &UiState,
) {
    panel(
        hdc,
        bounds,
        rgb(23, 34, 49),
        rgb(43, 60, 78),
        px(12, st.dpi),
    );
    let p = px(16, st.dpi);
    text_line(
        hdc,
        label,
        rect(
            bounds.left + p,
            bounds.top + px(10, st.dpi),
            bounds.right - p,
            bounds.top + px(34, st.dpi),
        ),
        st.fonts.small,
        rgb(157, 176, 197),
    );
    text_line(
        hdc,
        value,
        rect(
            bounds.left + p,
            bounds.top + px(31, st.dpi),
            bounds.right - p,
            bounds.top + px(72, st.dpi),
        ),
        st.fonts.large,
        rgb(244, 248, 253),
    );
    text_line(
        hdc,
        detail,
        rect(
            bounds.left + px(102, st.dpi),
            bounds.top + px(39, st.dpi),
            bounds.right - p,
            bounds.top + px(64, st.dpi),
        ),
        st.fonts.small,
        rgb(157, 176, 197),
    );
    let x = bounds.left + p;
    let right = bounds.right - p;
    let y = bounds.bottom - px(16, st.dpi);
    fill(hdc, rect(x, y, right, y + px(5, st.dpi)), rgb(43, 60, 78));
    let progress = x + (((right - x) as f64 * fraction.clamp(0.0, 1.0)) as i32);
    fill(
        hdc,
        rect(x, y, progress, y + px(5, st.dpi)),
        rgb(69, 176, 204),
    );
}

fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let screen_dc = unsafe { BeginPaint(hwnd, &mut ps) };
    let mut client = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut client);
    }
    let width = (client.right - client.left).max(1);
    let height = (client.bottom - client.top).max(1);
    let mem_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };
    let bitmap = unsafe { CreateCompatibleBitmap(screen_dc, width, height) };
    let old_bitmap = unsafe { SelectObject(mem_dc, bitmap.into()) };
    UI.with(|cell| {
        let borrow = cell.borrow();
        let Some(st) = borrow.as_ref() else {
            return;
        };
        let dpi = st.dpi;
        let pad = px(20, dpi);
        unsafe {
            let _ = SetBkMode(mem_dc, TRANSPARENT);
        }
        fill(mem_dc, client, rgb(12, 20, 31));
        fill(mem_dc, rect(0, 0, width, px(74, dpi)), rgb(17, 27, 40));
        fill(
            mem_dc,
            rect(0, px(73, dpi), width, px(74, dpi)),
            rgb(42, 57, 74),
        );
        fill(
            mem_dc,
            rect(pad, px(23, dpi), pad + px(5, dpi), px(49, dpi)),
            rgb(69, 176, 204),
        );
        text_line(
            mem_dc,
            "Luna Monitor",
            rect(
                pad + px(16, dpi),
                px(13, dpi),
                width - px(270, dpi),
                px(48, dpi),
            ),
            st.fonts.title,
            rgb(245, 248, 252),
        );
        text_line(
            mem_dc,
            "System activity · read only",
            rect(
                pad + px(16, dpi),
                px(43, dpi),
                width - px(270, dpi),
                px(66, dpi),
            ),
            st.fonts.small,
            rgb(143, 163, 184),
        );
        let pause = rect(
            width - px(193, dpi),
            px(21, dpi),
            width - px(108, dpi),
            px(53, dpi),
        );
        let refresh = rect(width - px(99, dpi), px(21, dpi), width - pad, px(53, dpi));
        panel(mem_dc, pause, rgb(29, 43, 59), rgb(54, 73, 92), px(8, dpi));
        panel(
            mem_dc,
            refresh,
            rgb(29, 43, 59),
            rgb(54, 73, 92),
            px(8, dpi),
        );
        text_line(
            mem_dc,
            if st.paused { "Resume" } else { "Pause" },
            rect(
                pause.left + px(15, dpi),
                pause.top,
                pause.right,
                pause.bottom,
            ),
            st.fonts.bold,
            rgb(221, 233, 244),
        );
        text_line(
            mem_dc,
            "Refresh",
            rect(
                refresh.left + px(13, dpi),
                refresh.top,
                refresh.right,
                refresh.bottom,
            ),
            st.fonts.bold,
            rgb(221, 233, 244),
        );

        let gap = px(12, dpi);
        let card_w = (width - pad * 2 - gap) / 2;
        let card_y = px(88, dpi);
        let card_h = px(100, dpi);
        let cpu = if st.snapshot.has_cpu_sample {
            fmt_cpu(st.snapshot.cpu_percent)
        } else {
            "…".into()
        };
        draw_card(
            mem_dc,
            rect(pad, card_y, pad + card_w, card_y + card_h),
            "CPU",
            &cpu,
            "total use",
            st.snapshot.cpu_percent / 100.0,
            st,
        );
        let used_gb = st.snapshot.used_bytes as f64 / 1_073_741_824.0;
        let total_gb = st.snapshot.total_bytes as f64 / 1_073_741_824.0;
        draw_card(
            mem_dc,
            rect(pad + card_w + gap, card_y, width - pad, card_y + card_h),
            "MEMORY",
            &format!("{}%", st.snapshot.memory_percent),
            &format!("{used_gb:.1} / {total_gb:.1} GB"),
            st.snapshot.memory_percent as f64 / 100.0,
            st,
        );

        let luna = st.snapshot.groups.iter().find(|g| g.name == "Luna Browser");
        let luna_box = rect(pad, px(202, dpi), width - pad, px(274, dpi));
        panel(
            mem_dc,
            luna_box,
            rgb(27, 42, 58),
            rgb(49, 92, 108),
            px(11, dpi),
        );
        text_line(
            mem_dc,
            "LUNA BROWSER",
            rect(
                luna_box.left + px(15, dpi),
                luna_box.top + px(9, dpi),
                luna_box.right - px(120, dpi),
                luna_box.top + px(32, dpi),
            ),
            st.fonts.small,
            rgb(92, 196, 219),
        );
        let luna_detail = if let Some(g) = luna {
            format!(
                "{} processes · {} CPU",
                g.processes.len(),
                fmt_cpu(g.cpu_percent)
            )
        } else {
            "Not running".to_string()
        };
        text_line(
            mem_dc,
            &luna_detail,
            rect(
                luna_box.left + px(15, dpi),
                luna_box.top + px(34, dpi),
                luna_box.right - px(190, dpi),
                luna_box.bottom - px(8, dpi),
            ),
            st.fonts.bold,
            rgb(233, 242, 248),
        );
        if let Some(g) = luna {
            text_line(
                mem_dc,
                &fmt_group_ram(g),
                rect(
                    luna_box.right - px(152, dpi),
                    luna_box.top + px(26, dpi),
                    luna_box.right - px(15, dpi),
                    luna_box.bottom - px(12, dpi),
                ),
                st.fonts.large,
                rgb(233, 242, 248),
            );
        }

        let selected = group_for_selected(st);
        let section_title = selected
            .map(|g| format!("‹  {} · processes", g.name))
            .unwrap_or_else(|| "Top applications".to_string());
        text_line(
            mem_dc,
            &section_title,
            rect(pad, px(287, dpi), width - pad, px(317, dpi)),
            st.fonts.bold,
            rgb(239, 245, 250),
        );
        let right = width - pad;
        let mem_col = right - px(112, dpi);
        let cpu_col = mem_col - px(82, dpi);
        let count_col = cpu_col - px(86, dpi);
        text_line(
            mem_dc,
            "APP / PROCESS",
            rect(pad + px(8, dpi), px(316, dpi), count_col, px(338, dpi)),
            st.fonts.small,
            rgb(139, 160, 183),
        );
        text_line(
            mem_dc,
            if selected.is_some() { "PID" } else { "COUNT" },
            rect(count_col, px(316, dpi), cpu_col, px(338, dpi)),
            st.fonts.small,
            rgb(139, 160, 183),
        );
        text_line(
            mem_dc,
            "CPU",
            rect(cpu_col, px(316, dpi), mem_col, px(338, dpi)),
            st.fonts.small,
            rgb(139, 160, 183),
        );
        text_line(
            mem_dc,
            "PRIVATE RAM",
            rect(mem_col, px(316, dpi), right, px(338, dpi)),
            st.fonts.small,
            rgb(139, 160, 183),
        );

        let (row_top, visible_rows) = table_geometry(height, dpi);
        let row_h = px(ROW_HEIGHT, dpi);
        for visible_idx in 0..visible_rows {
            let row_idx = st.scroll + visible_idx;
            let data = if let Some(group) = selected {
                group.processes.get(row_idx).map(|p| {
                    (
                        p.name.clone(),
                        p.pid.to_string(),
                        p.cpu_percent,
                        if p.readable {
                            fmt_mib(p.private_bytes)
                        } else {
                            "Restricted".to_string()
                        },
                    )
                })
            } else {
                st.snapshot.groups.get(row_idx).map(|g| {
                    (
                        g.name.clone(),
                        g.processes.len().to_string(),
                        g.cpu_percent,
                        fmt_group_ram(g),
                    )
                })
            };
            let Some((name, count, cpu, ram)) = data else {
                break;
            };
            let top = row_top + visible_idx as i32 * row_h;
            let row = rect(pad, top, right, top + row_h - px(3, dpi));
            if visible_idx % 2 == 0 {
                fill(mem_dc, row, rgb(19, 30, 44));
            }
            if selected.is_none() && name == "Luna Browser" {
                fill(
                    mem_dc,
                    rect(row.left, row.top, row.left + px(3, dpi), row.bottom),
                    rgb(69, 176, 204),
                );
            }
            text_line(
                mem_dc,
                &name,
                rect(
                    row.left + px(9, dpi),
                    row.top,
                    count_col - px(7, dpi),
                    row.bottom,
                ),
                st.fonts.body,
                rgb(229, 237, 246),
            );
            text_line(
                mem_dc,
                &count,
                rect(count_col, row.top, cpu_col, row.bottom),
                st.fonts.body,
                rgb(167, 185, 203),
            );
            text_line(
                mem_dc,
                &fmt_cpu(cpu),
                rect(cpu_col, row.top, mem_col, row.bottom),
                st.fonts.body,
                rgb(167, 185, 203),
            );
            text_line(
                mem_dc,
                &ram,
                rect(mem_col, row.top, right - px(3, dpi), row.bottom),
                st.fonts.bold,
                rgb(238, 245, 250),
            );
        }

        fill(
            mem_dc,
            rect(0, height - px(39, dpi), width, height),
            rgb(17, 27, 40),
        );
        fill(
            mem_dc,
            rect(0, height - px(39, dpi), width, height - px(38, dpi)),
            rgb(42, 57, 74),
        );
        let footer = if st.paused {
            "Paused · "
        } else {
            "Updates every 2 sec · "
        };
        let note = format!(
            "{footer}Private RAM excludes shared pages · {} restricted process RAM values",
            st.snapshot.unreadable
        );
        text_line(
            mem_dc,
            &note,
            rect(pad, height - px(36, dpi), width - pad, height - px(4, dpi)),
            st.fonts.small,
            rgb(139, 160, 183),
        );
    });
    unsafe {
        let _ = BitBlt(screen_dc, 0, 0, width, height, Some(mem_dc), 0, 0, SRCCOPY);
        let _ = SelectObject(mem_dc, old_bitmap);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(mem_dc);
        let _ = EndPaint(hwnd, &ps);
    }
}

fn add_tray(hwnd: HWND, instance: HINSTANCE) -> bool {
    let icon = unsafe { LoadIconW(Some(instance), IDI_APPLICATION) }
        .or_else(|_| unsafe { LoadIconW(None, IDI_APPLICATION) })
        .unwrap_or_default();
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: icon,
        ..Default::default()
    };
    for (dest, source) in data.szTip.iter_mut().zip("Luna Monitor".encode_utf16()) {
        *dest = source;
    }
    unsafe { Shell_NotifyIconW(NIM_ADD, &data).as_bool() }
}

fn remove_tray(hwnd: HWND) {
    let data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

fn show_monitor(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let _ = SetForegroundWindow(hwnd);
    }
    UI.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            if !st.paused {
                st.snapshot = st.sampler.sample();
            }
        }
    });
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn tray_menu(hwnd: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, MENU_OPEN, w!("Open Luna Monitor"));
        let paused = UI.with(|cell| cell.borrow().as_ref().is_some_and(|st| st.paused));
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            MENU_PAUSE,
            if paused { w!("Resume") } else { w!("Pause") },
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, MENU_EXIT, w!("Exit"));
        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        let _ = SetForegroundWindow(hwnd);
        let command = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
            point.x,
            point.y,
            None,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        match command.0 as usize {
            MENU_OPEN => show_monitor(hwnd),
            MENU_PAUSE => UI.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.paused = !st.paused;
                }
            }),
            MENU_EXIT => {
                let _ = DestroyWindow(hwnd);
            }
            _ => {}
        }
    }
}

fn on_click(hwnd: HWND, x: i32, y: i32) {
    let mut client = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut client);
    }
    UI.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else { return };
        let dpi = st.dpi;
        let width = client.right;
        if y >= px(21, dpi) && y <= px(53, dpi) {
            if x >= width - px(193, dpi) && x <= width - px(108, dpi) {
                st.paused = !st.paused;
            } else if x >= width - px(99, dpi) && x <= width - px(20, dpi) {
                st.snapshot = st.sampler.sample();
            }
        } else if y >= px(202, dpi) && y <= px(274, dpi) {
            if let Some(group) = st.snapshot.groups.iter().find(|g| g.name == "Luna Browser") {
                st.selected = Some(group.root_pid);
                st.scroll = 0;
            }
        } else if y >= px(287, dpi) && y <= px(317, dpi) && st.selected.is_some() {
            st.selected = None;
            st.scroll = 0;
        } else {
            let (top, visible) = table_geometry(client.bottom, dpi);
            let row_h = px(ROW_HEIGHT, dpi);
            if y >= top && y < top + visible as i32 * row_h && st.selected.is_none() {
                let row = st.scroll + ((y - top) / row_h) as usize;
                if let Some(group) = st.snapshot.groups.get(row) {
                    st.selected = Some(group.root_pid);
                    st.scroll = 0;
                }
            }
        }
    });
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

extern "system" fn wnd_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_CREATE => {
            let _creation = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
            let mut sampler = Sampler::default();
            let snapshot = sampler.sample();
            let instance: HINSTANCE = unsafe { GetModuleHandleW(None) }
                .map(Into::into)
                .unwrap_or_default();
            let fonts = Fonts {
                title: font(23, 700, dpi),
                large: font(28, 700, dpi),
                body: font(13, 400, dpi),
                bold: font(13, 600, dpi),
                small: font(11, 400, dpi),
            };
            let tray_added = add_tray(hwnd, instance);
            UI.with(|cell| {
                *cell.borrow_mut() = Some(UiState {
                    sampler,
                    snapshot,
                    selected: None,
                    scroll: 0,
                    paused: false,
                    dpi,
                    fonts,
                    tray_added,
                });
            });
            unsafe {
                let _ = SetTimer(Some(hwnd), TIMER_ID, 2_000, None);
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_ID => {
            if unsafe { IsWindowVisible(hwnd) }.as_bool() {
                UI.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        if !st.paused {
                            st.snapshot = st.sampler.sample();
                            if st.selected.is_some() && group_for_selected(st).is_none() {
                                st.selected = None;
                                st.scroll = 0;
                            }
                            let mut client = RECT::default();
                            unsafe {
                                let _ = GetClientRect(hwnd, &mut client);
                            }
                            let (_, visible) = table_geometry(client.bottom, st.dpi);
                            st.scroll = st.scroll.min(row_count(st).saturating_sub(visible));
                        }
                    }
                });
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_TRAY => {
            match lparam.0 as u32 {
                WM_LBUTTONDBLCLK => show_monitor(hwnd),
                WM_RBUTTONUP => tray_menu(hwnd),
                _ => {}
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 as u32 & 0xffff) as i16 as i32;
            let y = ((lparam.0 as u32 >> 16) & 0xffff) as i16 as i32;
            on_click(hwnd, x, y);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 as u32 >> 16) & 0xffff) as i16;
            let mut client = RECT::default();
            unsafe {
                let _ = GetClientRect(hwnd, &mut client);
            }
            UI.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    let (_, visible) = table_geometry(client.bottom, st.dpi);
                    let max_scroll = row_count(st).saturating_sub(visible);
                    if delta < 0 {
                        st.scroll = (st.scroll + 3).min(max_scroll);
                    } else {
                        st.scroll = st.scroll.saturating_sub(3);
                    }
                }
            });
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 == 0x1b {
                UI.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.selected = None;
                        st.scroll = 0;
                    }
                });
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        WM_SIZE => {
            if wparam.0 == SIZE_MINIMIZED as usize {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let removed = UI.with(|cell| cell.borrow_mut().take());
            if let Some(st) = removed {
                if st.tray_added {
                    remove_tray(hwnd);
                }
                for font in [
                    st.fonts.title,
                    st.fonts.large,
                    st.fonts.body,
                    st.fonts.bold,
                    st.fonts.small,
                ] {
                    unsafe {
                        let _ = DeleteObject(font.into());
                    }
                }
            }
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    if let Ok(existing) = unsafe { FindWindowW(w!("LunaMonitorWindow"), PCWSTR::null()) } {
        if !existing.0.is_null() {
            show_monitor(existing);
            return;
        }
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
        lpszClassName: w!("LunaMonitorWindow"),
        ..Default::default()
    };
    unsafe {
        RegisterClassW(&class);
    }
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let window = unsafe {
        CreateWindowExW(
            Default::default(),
            w!("LunaMonitorWindow"),
            w!("Luna Monitor"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            px(140, dpi),
            px(80, dpi),
            px(680, dpi),
            px(620, dpi),
            None,
            None,
            Some(instance),
            None,
        )
    }
    .expect("Could not create Luna Monitor window");
    unsafe {
        let enabled = true;
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &enabled as *const bool as *const core::ffi::c_void,
            std::mem::size_of::<bool>() as u32,
        );
        let _ = ShowWindow(window, SW_SHOW);
        let _ = UpdateWindow(window);
    }
    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&message);
            let _ = DispatchMessageW(&message);
        }
    }
}
