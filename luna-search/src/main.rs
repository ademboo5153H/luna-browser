#![windows_subsystem = "windows"]

mod actions;
mod apps;
mod calc;
mod everything;
mod icons;

use std::cell::RefCell;
use std::sync::{Arc, Mutex};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint, FillRect,
    GetStockObject, InvalidateRect, LineTo, MoveToEx, RoundRect, SelectObject, SetBkColor,
    SetBkMode, SetTextColor, UpdateWindow, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, DRAW_TEXT_FORMAT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT,
    DT_SINGLELINE, DT_VCENTER, FF_SWISS, HBRUSH, HDC, HFONT, NULL_BRUSH, OUT_DEFAULT_PRECIS,
    PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{EM_SETCUEBANNER, EM_SETSEL};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, RegisterHotKey, ReleaseCapture, SetFocus, UnregisterHotKey, MOD_ALT, VK_CONTROL,
    VK_DOWN, VK_ESCAPE, VK_RETURN, VK_SPACE, VK_UP,
};
use windows::Win32::UI::Shell::{
    DefSubclassProc, SetWindowSubclass, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP,
    NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    DrawIconEx, FindWindowW, GetClientRect, GetCursorPos, GetMessageW, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, IsWindowVisible, LoadCursorW, LoadIconW, MoveWindow,
    PostMessageW, PostQuitMessage, RegisterClassW, SendMessageW, SetCursor, SetForegroundWindow,
    SetWindowPos, SetWindowTextW, ShowWindow, SystemParametersInfoW, TrackPopupMenu,
    TranslateMessage, CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, DI_NORMAL, EN_CHANGE, HICON,
    HTCAPTION, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, IDC_HAND, IDI_APPLICATION, MF_CHECKED,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, SPI_GETWORKAREA, SWP_NOACTIVATE, SW_HIDE, SW_SHOW,
    SW_SHOWNA, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, WA_INACTIVE, WINDOW_STYLE,
    WM_ACTIVATE, WM_APP, WM_CLOSE, WM_COMMAND, WM_COPYDATA, WM_CREATE, WM_CTLCOLOREDIT,
    WM_DESTROY, WM_EXITSIZEMOVE, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCLBUTTONDOWN, WM_PAINT, WM_RBUTTONUP, WM_SETFONT, WNDCLASSW,
    WS_CHILD, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
};

use actions::{
    copy_text_to_clipboard, find_luna_exe, install_everything_via_winget, is_startup_enabled,
    load_prefs, open_in_luna_or_browser, reveal_in_explorer, save_prefs, set_startup_enabled,
    shell_open, SearchPrefs,
};
use apps::{build_local_index, score_match, LocalItem, LocalKind};
use calc::{eval_math, format_number};
use everything::{
    is_everything_running, parse_everything_reply, query_everything_async, EverythingEntry,
    EVERYTHING_REPLY_COPYDATA_ID,
};
use icons::IconCache;

const HOTKEY_ALT_SPACE: i32 = 1;
const WM_USER_TRAY: u32 = WM_APP + 1;
const WM_USER_TOGGLE: u32 = WM_APP + 2;
const WM_USER_INDEX_READY: u32 = WM_APP + 3;

const ID_EDIT_SEARCH: usize = 101;
const ID_TRAY_OPEN: usize = 1001;
const ID_TRAY_PIN: usize = 1002;
const ID_TRAY_ON_TOP: usize = 1003;
const ID_TRAY_RESET_POS: usize = 1004;
const ID_TRAY_STARTUP: usize = 1005;
const ID_TRAY_EVERYTHING: usize = 1006;
const ID_TRAY_EXIT: usize = 1007;

const MAX_VISIBLE_ROWS: usize = 8;

#[derive(Debug, Clone)]
enum ResultAction {
    OpenPath(String),
    CopyValue(String),
    SearchLuna(String),
    InstallEverything,
}

#[derive(Debug, Clone)]
struct ResultItem {
    badge: &'static str,
    title: String,
    subtitle: String,
    action: ResultAction,
    reveal_path: Option<String>,
    icon_path: Option<String>,
    icon_is_dir: bool,
    icon_handle: Option<HICON>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WindowLayout {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    header_top: i32,
    open_upward: bool,
}

struct AppState {
    hwnd_main: HWND,
    hwnd_edit: HWND,
    edit_font: HFONT,
    title_font: HFONT,
    sub_font: HFONT,
    badge_font: HFONT,
    edit_bg_brush: HBRUSH,
    dpi: u32,
    prefs: SearchPrefs,
    open_upward: bool,
    header_top: i32,
    query: String,
    selected_idx: usize,
    local_index: Arc<Mutex<Vec<LocalItem>>>,
    everything_hits: Vec<EverythingEntry>,
    everything_active: bool,
    results: Vec<ResultItem>,
    icon_cache: IconCache,
    icon_added: bool,
}

#[derive(Clone)]
struct PaintSnapshot {
    dpi: u32,
    everything_active: bool,
    pinned: bool,
    open_upward: bool,
    header_top: i32,
    selected_idx: usize,
    results: Vec<ResultItem>,
    title_font: HFONT,
    sub_font: HFONT,
    badge_font: HFONT,
}

thread_local! {
    static STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

fn px(base_96: i32, dpi: u32) -> i32 {
    (((base_96 as i64 * dpi as i64) + 48) / 96) as i32
}

fn to_wide_vec(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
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

fn read_edit_text(hwnd_edit: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd_edit) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len as usize) + 1];
    let copied = unsafe { GetWindowTextW(hwnd_edit, &mut buf) };
    String::from_utf16_lossy(&buf[..copied.max(0) as usize])
}

fn get_work_area() -> RECT {
    let mut wa = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut wa as *mut RECT as *mut core::ffi::c_void),
            Default::default(),
        );
    }
    wa
}

fn desired_window_height(num_rows: usize, dpi: u32) -> i32 {
    let header_h = px(58, dpi);
    if num_rows == 0 {
        header_h
    } else {
        header_h + px(8, dpi) + (num_rows as i32 * px(52, dpi)) + px(8, dpi)
    }
}

fn default_anchor(wa: RECT, prefs: SearchPrefs, dpi: u32) -> (i32, i32) {
    let width = px(680, dpi);
    let header_h = px(58, dpi);
    let wa_w = (wa.right - wa.left).max(width);
    let wa_h = (wa.bottom - wa.top).max(header_h);
    let def_x = wa.left + (wa_w - width) / 2;
    let def_y = if prefs.pinned {
        wa.bottom - header_h - px(8, dpi)
    } else {
        wa.top + (wa_h / 5)
    };
    (
        prefs.anchor_x.unwrap_or(def_x),
        prefs.anchor_y.unwrap_or(def_y),
    )
}

fn compute_window_layout(wa: RECT, prefs: SearchPrefs, num_rows: usize, dpi: u32) -> WindowLayout {
    let width = px(680, dpi);
    let header_h = px(58, dpi);
    let height = desired_window_height(num_rows, dpi);
    let (raw_x, raw_y) = default_anchor(wa, prefs, dpi);

    let min_x = wa.left + px(8, dpi);
    let max_x = (wa.right - width - px(8, dpi)).max(min_x);
    let x = raw_x.clamp(min_x, max_x);

    let min_y = wa.top + px(6, dpi);
    let max_pill_y = (wa.bottom - header_h - px(6, dpi)).max(min_y);
    let pill_y = raw_y.clamp(min_y, max_pill_y);

    let wa_mid_y = (wa.top + wa.bottom) / 2;
    let open_upward = num_rows > 0 && (pill_y > wa_mid_y || pill_y + height > wa.bottom);

    let (y, header_top) = if open_upward {
        let pill_bottom = pill_y + header_h;
        let wy = (pill_bottom - height).max(min_y);
        (wy, (height - header_h).max(0))
    } else {
        (pill_y, 0)
    };

    WindowLayout {
        x,
        y,
        width,
        height,
        header_top,
        open_upward,
    }
}

fn pin_button_rect(width: i32, header_top: i32, dpi: u32) -> RECT {
    let btn_w = px(60, dpi);
    let btn_h = px(24, dpi);
    let header_h = px(58, dpi);
    let right = width - px(14, dpi);
    let top = header_top + (header_h - btn_h) / 2;
    RECT {
        left: right - btn_w,
        top,
        right,
        bottom: top + btn_h,
    }
}

fn apply_layout(activate_topmost: bool) {
    let wa = get_work_area();
    let info = STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        let layout = compute_window_layout(wa, st.prefs, st.results.len(), st.dpi);
        st.open_upward = layout.open_upward;
        st.header_top = layout.header_top;
        Some((st.hwnd_main, st.hwnd_edit, st.dpi, st.prefs, layout))
    });
    let Some((hwnd_main, hwnd_edit, dpi, prefs, layout)) = info else {
        return;
    };

    let edit_h = px(28, dpi);
    let edit_x = px(48, dpi);
    let edit_w = px(432, dpi);
    let edit_y = layout.header_top + (px(58, dpi) - edit_h) / 2 + px(2, dpi);

    let z_order = if activate_topmost || prefs.always_on_top {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };

    unsafe {
        let _ = MoveWindow(hwnd_edit, edit_x, edit_y, edit_w, edit_h, true);
        let _ = SetWindowPos(
            hwnd_main,
            Some(z_order),
            layout.x,
            layout.y,
            layout.width,
            layout.height,
            SWP_NOACTIVATE,
        );
    }
}

fn build_results(
    query: &str,
    local_items: &[LocalItem],
    everything_hits: &[EverythingEntry],
    everything_active: bool,
) -> Vec<ResultItem> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let q_lower = trimmed.to_lowercase();
    let mut out = Vec::with_capacity(MAX_VISIBLE_ROWS);

    if let Some(val) = eval_math(trimmed) {
        let formatted = format_number(val);
        out.push(ResultItem {
            badge: "CALC",
            title: format!("= {formatted}"),
            subtitle: "Press Enter to copy result to clipboard".to_string(),
            action: ResultAction::CopyValue(formatted),
            reveal_path: None,
            icon_path: None,
            icon_is_dir: false,
            icon_handle: None,
        });
    }

    if !everything_active && (q_lower == "everything" || q_lower == "install everything") {
        out.push(ResultItem {
            badge: "GET",
            title: "Install Everything Search Engine (voidtools)".to_string(),
            subtitle: "Press Enter to install instant full-PC indexing via winget".to_string(),
            action: ResultAction::InstallEverything,
            reveal_path: None,
            icon_path: None,
            icon_is_dir: false,
            icon_handle: None,
        });
    }

    let mut ranked_apps: Vec<(i32, &LocalItem)> = local_items
        .iter()
        .filter(|item| item.kind == LocalKind::App || !everything_active)
        .filter_map(|item| {
            let s = score_match(&item.name_lower, &q_lower, item.kind == LocalKind::App)?;
            Some((s, item))
        })
        .collect();
    ranked_apps.sort_by_key(|a| std::cmp::Reverse(a.0));

    let max_local = if everything_active {
        3
    } else {
        MAX_VISIBLE_ROWS.saturating_sub(1)
    };
    for (_, item) in ranked_apps.into_iter().take(max_local) {
        let badge = match item.kind {
            LocalKind::App => "APP",
            LocalKind::Folder => "DIR",
            LocalKind::File => "FILE",
        };
        out.push(ResultItem {
            badge,
            title: item.name.clone(),
            subtitle: item.path.clone(),
            action: ResultAction::OpenPath(item.path.clone()),
            reveal_path: Some(item.path.clone()),
            icon_path: Some(item.path.clone()),
            icon_is_dir: item.kind == LocalKind::Folder,
            icon_handle: None,
        });
    }

    for hit in everything_hits {
        if out.len() >= MAX_VISIBLE_ROWS.saturating_sub(1) {
            break;
        }
        if out.iter().any(|r| {
            matches!(&r.action, ResultAction::OpenPath(p) if p.eq_ignore_ascii_case(&hit.full_path))
        }) {
            continue;
        }
        out.push(ResultItem {
            badge: if hit.is_folder { "DIR" } else { "FILE" },
            title: hit.name.clone(),
            subtitle: if hit.folder_path.is_empty() {
                hit.full_path.clone()
            } else {
                hit.folder_path.clone()
            },
            action: ResultAction::OpenPath(hit.full_path.clone()),
            reveal_path: Some(hit.full_path.clone()),
            icon_path: Some(hit.full_path.clone()),
            icon_is_dir: hit.is_folder,
            icon_handle: None,
        });
    }

    if out.len() < MAX_VISIBLE_ROWS {
        let is_url = trimmed.starts_with("http://")
            || trimmed.starts_with("https://")
            || (!trimmed.contains(' ') && trimmed.contains('.'));
        let luna_icon = find_luna_exe().map(|p| p.to_string_lossy().into_owned());
        out.push(ResultItem {
            badge: "WEB",
            title: if is_url {
                format!("Open in Luna: {trimmed}")
            } else {
                format!("Search in Luna: {trimmed}")
            },
            subtitle: "Opens directly in Luna Browser".to_string(),
            action: ResultAction::SearchLuna(trimmed.to_string()),
            reveal_path: None,
            icon_path: luna_icon,
            icon_is_dir: false,
            icon_handle: None,
        });
    }

    out
}

fn populate_result_icons(results: &mut [ResultItem], cache: &mut IconCache) {
    for item in results.iter_mut() {
        if let Some(ref p) = item.icon_path {
            item.icon_handle = cache.get_or_load(p, item.icon_is_dir);
        }
    }
}

fn show_launcher(focus_input: bool) {
    let info = STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        st.everything_active = is_everything_running();
        Some((st.hwnd_main, st.hwnd_edit))
    });
    let Some((hwnd_main, hwnd_edit)) = info else {
        return;
    };

    apply_layout(focus_input);
    unsafe {
        if focus_input {
            let _ = ShowWindow(hwnd_main, SW_SHOW);
            let _ = SetForegroundWindow(hwnd_main);
            let _ = SetFocus(Some(hwnd_edit));
            let _ = SendMessageW(hwnd_edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1isize)));
        } else {
            let _ = ShowWindow(hwnd_main, SW_SHOWNA);
        }
        let _ = InvalidateRect(Some(hwnd_main), None, false);
    }
}

fn dismiss_or_collapse() {
    let info = STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        st.query.clear();
        st.everything_hits.clear();
        st.results.clear();
        st.selected_idx = 0;
        Some((st.hwnd_main, st.hwnd_edit, st.prefs.pinned))
    });
    let Some((hwnd_main, hwnd_edit, pinned)) = info else {
        return;
    };

    unsafe {
        let _ = SetWindowTextW(hwnd_edit, w!(""));
    }
    if pinned {
        apply_layout(false);
        unsafe {
            let _ = InvalidateRect(Some(hwnd_main), None, false);
        }
    } else {
        unsafe {
            let _ = ShowWindow(hwnd_main, SW_HIDE);
        }
    }
}

fn toggle_launcher() {
    let info = STATE.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|st| (st.hwnd_main, st.hwnd_edit, st.prefs.pinned))
    });
    let Some((hwnd_main, hwnd_edit, pinned)) = info else {
        return;
    };
    let visible = unsafe { IsWindowVisible(hwnd_main).as_bool() };
    let focused = unsafe {
        let fg = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow();
        fg == hwnd_main || fg == hwnd_edit
    };
    if visible && (!pinned || focused) {
        dismiss_or_collapse();
    } else {
        show_launcher(true);
    }
}

fn toggle_pinned_mode() {
    let info = STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        st.prefs.pinned = !st.prefs.pinned;
        if st.prefs.pinned {
            st.prefs.anchor_x = None;
            st.prefs.anchor_y = None;
        }
        save_prefs(st.prefs);
        Some((st.hwnd_main, st.prefs.pinned))
    });
    let Some((hwnd_main, pinned)) = info else {
        return;
    };
    if pinned {
        show_launcher(false);
    } else {
        apply_layout(true);
        unsafe {
            let _ = InvalidateRect(Some(hwnd_main), None, false);
        }
    }
}

fn toggle_always_on_top() {
    let updated = STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        st.prefs.always_on_top = !st.prefs.always_on_top;
        save_prefs(st.prefs);
        Some(())
    });
    if updated.is_some() {
        apply_layout(false);
    }
}

fn reset_bar_position() {
    let updated = STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        st.prefs.pinned = true;
        st.prefs.anchor_x = None;
        st.prefs.anchor_y = None;
        save_prefs(st.prefs);
        Some(())
    });
    if updated.is_some() {
        show_launcher(false);
    }
}

fn refresh_query_results() {
    let hwnd_edit = STATE.with(|cell| cell.borrow().as_ref().map(|st| st.hwnd_edit));
    let Some(hwnd_edit) = hwnd_edit else {
        return;
    };
    let query = read_edit_text(hwnd_edit);
    let everything_active = is_everything_running();

    let hwnd_main = STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        st.query = query.clone();
        st.everything_hits.clear();
        st.everything_active = everything_active;
        let snapshot = st.local_index.lock().map(|g| g.clone()).unwrap_or_default();
        st.results = build_results(&st.query, &snapshot, &[], everything_active);
        populate_result_icons(&mut st.results, &mut st.icon_cache);
        st.selected_idx = 0;
        Some(st.hwnd_main)
    });
    let Some(hwnd_main) = hwnd_main else {
        return;
    };

    apply_layout(true);
    if everything_active && !query.trim().is_empty() {
        let _ = query_everything_async(hwnd_main, query.trim(), 20);
    }
    unsafe {
        let _ = InvalidateRect(Some(hwnd_main), None, false);
    }
}

fn execute_selected(reveal_only: bool) {
    let item_opt = STATE.with(|cell| {
        let borrow = cell.borrow();
        let st = borrow.as_ref()?;
        st.results.get(st.selected_idx).cloned()
    });
    let Some(item) = item_opt else {
        return;
    };

    dismiss_or_collapse();

    if reveal_only {
        if let Some(path) = item.reveal_path {
            reveal_in_explorer(&path);
            return;
        }
    }

    match item.action {
        ResultAction::OpenPath(path) => shell_open(&path, None),
        ResultAction::CopyValue(val) => {
            let _ = copy_text_to_clipboard(&val);
        }
        ResultAction::SearchLuna(q) => open_in_luna_or_browser(&q),
        ResultAction::InstallEverything => install_everything_via_winget(),
    }
}

fn paint_window(hwnd: HWND) {
    let snapshot = STATE.with(|cell| {
        cell.borrow().as_ref().map(|st| PaintSnapshot {
            dpi: st.dpi,
            everything_active: st.everything_active,
            pinned: st.prefs.pinned,
            open_upward: st.open_upward,
            header_top: st.header_top,
            selected_idx: st.selected_idx,
            results: st.results.clone(),
            title_font: st.title_font,
            sub_font: st.sub_font,
            badge_font: st.badge_font,
        })
    });

    let mut ps = PAINTSTRUCT::default();
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };

    let Some(st) = snapshot else {
        unsafe {
            let _ = EndPaint(hwnd, &ps);
        }
        return;
    };

    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    let w = (rc.right - rc.left).max(1);
    let h = (rc.bottom - rc.top).max(1);

    let mem_dc = unsafe { CreateCompatibleDC(Some(hdc)) };
    let mem_bmp = unsafe { CreateCompatibleBitmap(hdc, w, h) };
    let old_bmp = unsafe { SelectObject(mem_dc, mem_bmp.into()) };

    let dpi = st.dpi;
    let header_h = px(58, dpi);
    let h_top = st.header_top;

    unsafe {
        let bg_brush = CreateSolidBrush(rgb(255, 255, 255));
        let _ = FillRect(mem_dc, &rc, bg_brush);
        let _ = DeleteObject(bg_brush.into());

        let border_pen = CreatePen(PS_SOLID, 1, rgb(212, 222, 238));
        let null_brush = GetStockObject(NULL_BRUSH);
        let old_pen = SelectObject(mem_dc, border_pen.into());
        let old_br = SelectObject(mem_dc, null_brush);
        let _ = RoundRect(mem_dc, 0, 0, w, h, px(16, dpi), px(16, dpi));
        SelectObject(mem_dc, old_br);
        SelectObject(mem_dc, old_pen);
        let _ = DeleteObject(border_pen.into());

        let icon_pen = CreatePen(PS_SOLID, px(2, dpi).max(2), rgb(11, 87, 208));
        let old_pen2 = SelectObject(mem_dc, icon_pen.into());
        let old_br2 = SelectObject(mem_dc, null_brush);
        let cx = px(28, dpi);
        let cy = h_top + px(27, dpi);
        let r = px(8, dpi);
        let _ = Ellipse(mem_dc, cx - r, cy - r, cx + r, cy + r);
        let _ = MoveToEx(mem_dc, cx + px(6, dpi), cy + px(6, dpi), None);
        let _ = LineTo(mem_dc, cx + px(12, dpi), cy + px(12, dpi));
        SelectObject(mem_dc, old_br2);
        SelectObject(mem_dc, old_pen2);
        let _ = DeleteObject(icon_pen.into());

        let _ = SetBkMode(mem_dc, TRANSPARENT);
        let old_f = SelectObject(mem_dc, st.badge_font.into());

        // Pin / Unpin chip at far right of search pill
        let mut pin_rc = pin_button_rect(w, h_top, dpi);
        let (pin_bg, pin_fg, pin_label) = if st.pinned {
            (rgb(211, 227, 253), rgb(11, 87, 208), "Pinned")
        } else {
            (rgb(241, 243, 248), rgb(95, 107, 128), "Pin")
        };
        let pin_br = CreateSolidBrush(pin_bg);
        let pin_pen = CreatePen(PS_SOLID, 1, pin_bg);
        let pp = SelectObject(mem_dc, pin_pen.into());
        let pb = SelectObject(mem_dc, pin_br.into());
        let _ = RoundRect(
            mem_dc,
            pin_rc.left,
            pin_rc.top,
            pin_rc.right,
            pin_rc.bottom,
            px(24, dpi),
            px(24, dpi),
        );
        SelectObject(mem_dc, pb);
        SelectObject(mem_dc, pp);
        let _ = DeleteObject(pin_br.into());
        let _ = DeleteObject(pin_pen.into());
        let _ = SetTextColor(mem_dc, pin_fg);
        draw_text_line(
            mem_dc,
            pin_label,
            &mut pin_rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        // Status pill ("Everything" vs "Apps + Local") left of Pin button
        let pill_w = px(92, dpi);
        let pill_h = px(24, dpi);
        let pill_x = pin_rc.left - pill_w - px(8, dpi);
        let pill_y = h_top + (header_h - pill_h) / 2;
        let (pill_bg, pill_fg, pill_text) = if st.everything_active {
            (rgb(230, 244, 234), rgb(19, 115, 51), "Everything")
        } else {
            (rgb(238, 242, 249), rgb(95, 107, 128), "Apps + Local")
        };
        let pill_br = CreateSolidBrush(pill_bg);
        let pill_pen = CreatePen(PS_SOLID, 1, pill_bg);
        let op = SelectObject(mem_dc, pill_pen.into());
        let ob = SelectObject(mem_dc, pill_br.into());
        let _ = RoundRect(
            mem_dc,
            pill_x,
            pill_y,
            pill_x + pill_w,
            pill_y + pill_h,
            pill_h,
            pill_h,
        );
        SelectObject(mem_dc, ob);
        SelectObject(mem_dc, op);
        let _ = DeleteObject(pill_br.into());
        let _ = DeleteObject(pill_pen.into());

        let _ = SetTextColor(mem_dc, pill_fg);
        let mut pill_rc = RECT {
            left: pill_x,
            top: pill_y,
            right: pill_x + pill_w,
            bottom: pill_y + pill_h,
        };
        draw_text_line(
            mem_dc,
            pill_text,
            &mut pill_rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        if !st.results.is_empty() {
            let div_y = if st.open_upward {
                h_top - 1
            } else {
                header_h
            };
            let div_rc = RECT {
                left: px(16, dpi),
                top: div_y,
                right: w - px(16, dpi),
                bottom: div_y + 1,
            };
            let div_br = CreateSolidBrush(rgb(230, 236, 245));
            let _ = FillRect(mem_dc, &div_rc, div_br);
            let _ = DeleteObject(div_br.into());

            let row_h = px(52, dpi);
            let start_y = if st.open_upward {
                px(8, dpi)
            } else {
                header_h + px(8, dpi)
            };

            for (idx, item) in st.results.iter().enumerate() {
                let y = start_y + (idx as i32) * row_h;
                let selected = idx == st.selected_idx;

                if selected {
                    let sel_rc = RECT {
                        left: px(10, dpi),
                        top: y + px(2, dpi),
                        right: w - px(10, dpi),
                        bottom: y + row_h - px(2, dpi),
                    };
                    let sel_br = CreateSolidBrush(rgb(235, 243, 255));
                    let sel_pen = CreatePen(PS_SOLID, 1, rgb(206, 224, 255));
                    let sp = SelectObject(mem_dc, sel_pen.into());
                    let sb = SelectObject(mem_dc, sel_br.into());
                    let _ = RoundRect(
                        mem_dc,
                        sel_rc.left,
                        sel_rc.top,
                        sel_rc.right,
                        sel_rc.bottom,
                        px(10, dpi),
                        px(10, dpi),
                    );
                    SelectObject(mem_dc, sb);
                    SelectObject(mem_dc, sp);
                    let _ = DeleteObject(sel_br.into());
                    let _ = DeleteObject(sel_pen.into());

                    let bar_rc = RECT {
                        left: px(14, dpi),
                        top: y + px(12, dpi),
                        right: px(18, dpi),
                        bottom: y + row_h - px(12, dpi),
                    };
                    let bar_br = CreateSolidBrush(rgb(11, 87, 208));
                    let _ = FillRect(mem_dc, &bar_rc, bar_br);
                    let _ = DeleteObject(bar_br.into());
                }

                let ico_sz = px(32, dpi);
                let ico_x = px(26, dpi);
                let ico_y = y + (row_h - ico_sz) / 2;

                let (b_bg, b_fg) = match item.badge {
                    "APP" => (rgb(211, 227, 253), rgb(11, 87, 208)),
                    "CALC" => (rgb(230, 244, 234), rgb(19, 115, 51)),
                    "WEB" => (rgb(254, 239, 227), rgb(194, 86, 12)),
                    "DIR" => (rgb(241, 243, 248), rgb(68, 76, 94)),
                    "GET" => (rgb(243, 232, 255), rgb(118, 41, 180)),
                    _ => (rgb(238, 242, 248), rgb(71, 85, 105)),
                };

                if let Some(hicon) = item.icon_handle {
                    let _ = DrawIconEx(
                        mem_dc,
                        ico_x,
                        ico_y,
                        hicon,
                        ico_sz,
                        ico_sz,
                        0,
                        None,
                        DI_NORMAL,
                    );
                } else {
                    let bw = px(40, dpi);
                    let bh = px(24, dpi);
                    let bx = px(22, dpi);
                    let by = y + (row_h - bh) / 2;
                    let b_br = CreateSolidBrush(b_bg);
                    let b_pen = CreatePen(PS_SOLID, 1, b_bg);
                    let bp = SelectObject(mem_dc, b_pen.into());
                    let bb = SelectObject(mem_dc, b_br.into());
                    let _ = RoundRect(mem_dc, bx, by, bx + bw, by + bh, px(6, dpi), px(6, dpi));
                    SelectObject(mem_dc, bb);
                    SelectObject(mem_dc, bp);
                    let _ = DeleteObject(b_br.into());
                    let _ = DeleteObject(b_pen.into());

                    SelectObject(mem_dc, st.badge_font.into());
                    let _ = SetTextColor(mem_dc, b_fg);
                    let mut badge_rc = RECT {
                        left: bx,
                        top: by,
                        right: bx + bw,
                        bottom: by + bh,
                    };
                    draw_text_line(
                        mem_dc,
                        item.badge,
                        &mut badge_rc,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                }

                // Right-side compact type tag when icon is shown
                let tag_w = px(44, dpi);
                let tag_h = px(20, dpi);
                let tag_x = w - tag_w - px(22, dpi);
                let tag_y = y + (row_h - tag_h) / 2;
                let text_left = px(72, dpi);
                let text_right = if item.icon_handle.is_some() {
                    let t_br = CreateSolidBrush(b_bg);
                    let t_pen = CreatePen(PS_SOLID, 1, b_bg);
                    let tp = SelectObject(mem_dc, t_pen.into());
                    let tb = SelectObject(mem_dc, t_br.into());
                    let _ = RoundRect(
                        mem_dc,
                        tag_x,
                        tag_y,
                        tag_x + tag_w,
                        tag_y + tag_h,
                        px(6, dpi),
                        px(6, dpi),
                    );
                    SelectObject(mem_dc, tb);
                    SelectObject(mem_dc, tp);
                    let _ = DeleteObject(t_br.into());
                    let _ = DeleteObject(t_pen.into());

                    SelectObject(mem_dc, st.badge_font.into());
                    let _ = SetTextColor(mem_dc, b_fg);
                    let mut tag_rc = RECT {
                        left: tag_x,
                        top: tag_y,
                        right: tag_x + tag_w,
                        bottom: tag_y + tag_h,
                    };
                    draw_text_line(
                        mem_dc,
                        item.badge,
                        &mut tag_rc,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                    tag_x - px(12, dpi)
                } else {
                    w - px(24, dpi)
                };

                SelectObject(mem_dc, st.title_font.into());
                let _ = SetTextColor(mem_dc, rgb(18, 24, 38));
                let mut title_rc = RECT {
                    left: text_left,
                    top: y + px(7, dpi),
                    right: text_right,
                    bottom: y + px(28, dpi),
                };
                draw_text_line(
                    mem_dc,
                    &item.title,
                    &mut title_rc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );

                SelectObject(mem_dc, st.sub_font.into());
                let _ = SetTextColor(mem_dc, rgb(95, 109, 132));
                let mut sub_rc = RECT {
                    left: text_left,
                    top: y + px(28, dpi),
                    right: text_right,
                    bottom: y + px(46, dpi),
                };
                draw_text_line(
                    mem_dc,
                    &item.subtitle,
                    &mut sub_rc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
        }

        SelectObject(mem_dc, old_f);
        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem_dc), 0, 0, SRCCOPY);
        SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(mem_bmp.into());
        let _ = DeleteDC(mem_dc);
        let _ = EndPaint(hwnd, &ps);
    }
}

fn hit_test_row(y: i32, dpi: u32, count: usize, open_upward: bool) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let start_y = if open_upward {
        px(8, dpi)
    } else {
        px(58, dpi) + px(8, dpi)
    };
    let row_h = px(52, dpi);
    if y < start_y {
        return None;
    }
    let idx = ((y - start_y) / row_h) as usize;
    (idx < count).then_some(idx)
}

fn pt_in_rect(x: i32, y: i32, rc: RECT) -> bool {
    x >= rc.left && x <= rc.right && y >= rc.top && y <= rc.bottom
}

fn show_tray_menu(hwnd: HWND) {
    let prefs = STATE
        .with(|cell| cell.borrow().as_ref().map(|st| st.prefs))
        .unwrap_or_default();

    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            ID_TRAY_OPEN,
            w!("Open Luna Search  (Alt+Space)"),
        );
        let pin_flag = if prefs.pinned {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        let _ = AppendMenuW(menu, pin_flag, ID_TRAY_PIN, w!("Pin Search Bar Above Taskbar"));

        let top_flag = if prefs.always_on_top {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        let _ = AppendMenuW(menu, top_flag, ID_TRAY_ON_TOP, w!("Always on Top"));
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            ID_TRAY_RESET_POS,
            w!("Snap Bar Right Above Taskbar"),
        );

        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let startup_flag = if is_startup_enabled() {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        let _ = AppendMenuW(menu, startup_flag, ID_TRAY_STARTUP, w!("Run at Windows Startup"));
        if !is_everything_running() {
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                ID_TRAY_EVERYTHING,
                w!("Install Everything Search Engine"),
            );
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, ID_TRAY_EXIT, w!("Exit Luna Search"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);

        match cmd.0 as usize {
            ID_TRAY_OPEN => show_launcher(true),
            ID_TRAY_PIN => toggle_pinned_mode(),
            ID_TRAY_ON_TOP => toggle_always_on_top(),
            ID_TRAY_RESET_POS => reset_bar_position(),
            ID_TRAY_STARTUP => set_startup_enabled(!is_startup_enabled()),
            ID_TRAY_EVERYTHING => install_everything_via_winget(),
            ID_TRAY_EXIT => {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            _ => {}
        }
    }
}

fn add_tray_icon(hwnd: HWND, hinstance: HINSTANCE) -> bool {
    let icon = unsafe {
        LoadIconW(
            Some(hinstance),
            PCWSTR(std::ptr::without_provenance::<u16>(1)),
        )
    }
    .or_else(|_| unsafe { LoadIconW(None, IDI_APPLICATION) });
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_USER_TRAY,
        hIcon: icon.unwrap_or_default(),
        ..Default::default()
    };
    let tip = "Luna Search (Alt+Space)";
    for (dst, src) in nid.szTip.iter_mut().zip(tip.encode_utf16()) {
        *dst = src;
    }
    unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() }
}

fn remove_tray_icon(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

extern "system" fn edit_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid_subclass: usize,
    _dw_ref_data: usize,
) -> LRESULT {
    if msg == WM_KEYDOWN {
        let vk = wparam.0 as u16;
        if vk == VK_DOWN.0 {
            let main_h = STATE.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let st = borrow.as_mut()?;
                if st.results.is_empty() {
                    return None;
                }
                st.selected_idx = (st.selected_idx + 1) % st.results.len();
                Some(st.hwnd_main)
            });
            if let Some(h) = main_h {
                unsafe {
                    let _ = InvalidateRect(Some(h), None, false);
                }
            }
            return LRESULT(0);
        }
        if vk == VK_UP.0 {
            let main_h = STATE.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let st = borrow.as_mut()?;
                if st.results.is_empty() {
                    return None;
                }
                st.selected_idx = if st.selected_idx == 0 {
                    st.results.len() - 1
                } else {
                    st.selected_idx - 1
                };
                Some(st.hwnd_main)
            });
            if let Some(h) = main_h {
                unsafe {
                    let _ = InvalidateRect(Some(h), None, false);
                }
            }
            return LRESULT(0);
        }
        if vk == VK_RETURN.0 {
            let ctrl = unsafe { GetKeyState(i32::from(VK_CONTROL.0)) < 0 };
            execute_selected(ctrl);
            return LRESULT(0);
        }
        if vk == VK_ESCAPE.0 {
            dismiss_or_collapse();
            return LRESULT(0);
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
            let hinst = cs.hInstance;
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
            let prefs = load_prefs();

            let pref = DWMWCP_ROUND;
            unsafe {
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    &pref as *const _ as *const core::ffi::c_void,
                    std::mem::size_of_val(&pref) as u32,
                );
            }

            let edit_h = px(28, dpi);
            let edit_x = px(48, dpi);
            let edit_w = px(432, dpi);
            let edit_y = (px(58, dpi) - edit_h) / 2 + px(2, dpi);

            let hwnd_edit = unsafe {
                CreateWindowExW(
                    Default::default(),
                    w!("EDIT"),
                    w!(""),
                    WS_CHILD | WS_VISIBLE | WINDOW_STYLE(0x0080),
                    edit_x,
                    edit_y,
                    edit_w,
                    edit_h,
                    Some(hwnd),
                    Some(windows::Win32::UI::WindowsAndMessaging::HMENU(
                        ID_EDIT_SEARCH as *mut core::ffi::c_void,
                    )),
                    Some(hinst),
                    None,
                )
            }
            .unwrap_or_default();

            let edit_font = unsafe {
                CreateFontW(
                    -px(17, dpi),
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
            let title_font = unsafe {
                CreateFontW(
                    -px(14, dpi),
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
            let sub_font = unsafe {
                CreateFontW(
                    -px(11, dpi),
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
            let badge_font = unsafe {
                CreateFontW(
                    -px(11, dpi),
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

            unsafe {
                let _ = SendMessageW(
                    hwnd_edit,
                    WM_SETFONT,
                    Some(WPARAM(edit_font.0 as usize)),
                    Some(LPARAM(1)),
                );
                let cue = to_wide_vec("Search Everything, apps, math, or web...");
                let _ = SendMessageW(
                    hwnd_edit,
                    EM_SETCUEBANNER,
                    Some(WPARAM(1)),
                    Some(LPARAM(cue.as_ptr() as isize)),
                );
                let _ = SetWindowSubclass(hwnd_edit, Some(edit_subclass_proc), 1, 0);
                let _ = RegisterHotKey(
                    Some(hwnd),
                    HOTKEY_ALT_SPACE,
                    MOD_ALT,
                    u32::from(VK_SPACE.0),
                );
            }

            let edit_bg_brush = unsafe { CreateSolidBrush(rgb(255, 255, 255)) };
            let local_index = Arc::new(Mutex::new(Vec::new()));
            let bg_index = Arc::clone(&local_index);
            let hwnd_val = hwnd.0 as usize;
            std::thread::spawn(move || {
                let built = build_local_index();
                if let Ok(mut guard) = bg_index.lock() {
                    *guard = built;
                }
                let target = HWND(hwnd_val as *mut core::ffi::c_void);
                unsafe {
                    let _ = PostMessageW(Some(target), WM_USER_INDEX_READY, WPARAM(0), LPARAM(0));
                }
            });

            let icon_added = add_tray_icon(hwnd, hinst);

            STATE.with(|cell| {
                *cell.borrow_mut() = Some(AppState {
                    hwnd_main: hwnd,
                    hwnd_edit,
                    edit_font,
                    title_font,
                    sub_font,
                    badge_font,
                    edit_bg_brush,
                    dpi,
                    prefs,
                    open_upward: false,
                    header_top: 0,
                    query: String::new(),
                    selected_idx: 0,
                    local_index,
                    everything_hits: Vec::new(),
                    everything_active: is_everything_running(),
                    results: Vec::new(),
                    icon_cache: IconCache::new(),
                    icon_added,
                });
            });

            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut core::ffi::c_void);
            unsafe {
                let _ = SetTextColor(hdc, rgb(18, 24, 38));
                let _ = SetBkColor(hdc, rgb(255, 255, 255));
            }
            let br_ptr = STATE.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .map(|st| st.edit_bg_brush.0 as isize)
                    .unwrap_or(0)
            });
            LRESULT(br_ptr)
        }
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            if id == ID_EDIT_SEARCH && code == EN_CHANGE {
                refresh_query_results();
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_COPYDATA => {
            let cds = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
            if cds.dwData == EVERYTHING_REPLY_COPYDATA_ID as usize
                && !cds.lpData.is_null()
                && cds.cbData > 0
            {
                let bytes = unsafe {
                    std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize)
                };
                let hits = parse_everything_reply(bytes);
                let main_h = STATE.with(|cell| {
                    let mut borrow = cell.borrow_mut();
                    let st = borrow.as_mut()?;
                    st.everything_hits = hits;
                    let snapshot = st.local_index.lock().map(|g| g.clone()).unwrap_or_default();
                    st.results = build_results(
                        &st.query,
                        &snapshot,
                        &st.everything_hits,
                        st.everything_active,
                    );
                    populate_result_icons(&mut st.results, &mut st.icon_cache);
                    if st.selected_idx >= st.results.len() {
                        st.selected_idx = 0;
                    }
                    Some(st.hwnd_main)
                });
                if let Some(main_h) = main_h {
                    apply_layout(true);
                    unsafe {
                        let _ = InvalidateRect(Some(main_h), None, false);
                    }
                }
                return LRESULT(1);
            }
            LRESULT(0)
        }
        WM_USER_INDEX_READY => {
            let has_query = STATE.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .is_some_and(|st| !st.query.trim().is_empty())
            });
            if has_query {
                refresh_query_results();
            }
            LRESULT(0)
        }
        WM_HOTKEY if wparam.0 as i32 == HOTKEY_ALT_SPACE => {
            toggle_launcher();
            LRESULT(0)
        }
        WM_USER_TOGGLE => {
            toggle_launcher();
            LRESULT(0)
        }
        WM_USER_TRAY => {
            let ev = lparam.0 as u32;
            if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
                show_launcher(true);
            } else if ev == WM_RBUTTONUP {
                show_tray_menu(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut cr = RECT::default();
            unsafe {
                let _ = GetClientRect(hwnd, &mut cr);
            }
            let w = (cr.right - cr.left).max(1);

            let update = STATE.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let st = borrow.as_mut()?;
                let pin_rc = pin_button_rect(w, st.header_top, st.dpi);
                if pt_in_rect(x, y, pin_rc) {
                    return Some((st.hwnd_main, false, true));
                }
                let idx = hit_test_row(y, st.dpi, st.results.len(), st.open_upward)?;
                let changed = st.selected_idx != idx;
                if changed {
                    st.selected_idx = idx;
                }
                Some((st.hwnd_main, changed, true))
            });
            if let Some((main_h, changed, over_interactive)) = update {
                unsafe {
                    if over_interactive {
                        if let Ok(hand) = LoadCursorW(None, IDC_HAND) {
                            let _ = SetCursor(Some(hand));
                        }
                    }
                    if changed {
                        let _ = InvalidateRect(Some(main_h), None, false);
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut cr = RECT::default();
            unsafe {
                let _ = GetClientRect(hwnd, &mut cr);
            }
            let w = (cr.right - cr.left).max(1);

            let action_kind = STATE.with(|cell| {
                let borrow = cell.borrow();
                let st = borrow.as_ref()?;
                let pin_rc = pin_button_rect(w, st.header_top, st.dpi);
                if pt_in_rect(x, y, pin_rc) {
                    return Some(1u8);
                }
                if hit_test_row(y, st.dpi, st.results.len(), st.open_upward).is_some() {
                    return Some(2u8);
                }
                Some(3u8)
            });

            if action_kind == Some(3) {
                unsafe {
                    let _ = ReleaseCapture();
                    let _ = SendMessageW(
                        hwnd,
                        WM_NCLBUTTONDOWN,
                        Some(WPARAM(HTCAPTION as usize)),
                        Some(LPARAM(0)),
                    );
                }
                return LRESULT(0);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut cr = RECT::default();
            unsafe {
                let _ = GetClientRect(hwnd, &mut cr);
            }
            let w = (cr.right - cr.left).max(1);

            let hit = STATE.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let st = borrow.as_mut()?;
                let pin_rc = pin_button_rect(w, st.header_top, st.dpi);
                if pt_in_rect(x, y, pin_rc) {
                    return Some(1u8);
                }
                let idx = hit_test_row(y, st.dpi, st.results.len(), st.open_upward)?;
                st.selected_idx = idx;
                Some(2u8)
            });
            match hit {
                Some(1) => toggle_pinned_mode(),
                Some(2) => {
                    let ctrl = unsafe { GetKeyState(i32::from(VK_CONTROL.0)) < 0 };
                    execute_selected(ctrl);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => {
            let mut wr = RECT::default();
            unsafe {
                let _ = GetWindowRect(hwnd, &mut wr);
            }
            let _ = STATE.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let st = borrow.as_mut()?;
                let header_h = px(58, st.dpi);
                let pill_y = if st.open_upward {
                    wr.bottom - header_h
                } else {
                    wr.top
                };
                st.prefs.anchor_x = Some(wr.left);
                st.prefs.anchor_y = Some(pill_y);
                save_prefs(st.prefs);
                Some(())
            });
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            show_tray_menu(hwnd);
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                dismiss_or_collapse();
            } else {
                apply_layout(true);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            paint_window(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ALT_SPACE);
            }
            let removed = STATE.with(|cell| cell.borrow_mut().take());
            if let Some(st) = removed {
                if st.icon_added {
                    remove_tray_icon(hwnd);
                }
                unsafe {
                    let _ = DeleteObject(st.edit_font.into());
                    let _ = DeleteObject(st.title_font.into());
                    let _ = DeleteObject(st.sub_font.into());
                    let _ = DeleteObject(st.badge_font.into());
                    let _ = DeleteObject(st.edit_bg_brush.into());
                }
            }
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn main() {
    let tray_only = std::env::args().any(|a| a == "--tray");

    if let Ok(existing) = unsafe { FindWindowW(w!("LunaSearchBarClass"), PCWSTR::null()) } {
        if !existing.0.is_null() {
            if !tray_only {
                unsafe {
                    let _ = PostMessageW(Some(existing), WM_USER_TOGGLE, WPARAM(0), LPARAM(0));
                }
            }
            return;
        }
    }

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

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
        lpszClassName: w!("LunaSearchBarClass"),
        ..Default::default()
    };

    unsafe {
        RegisterClassW(&wc);
    }

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("LunaSearchBarClass"),
            w!("Luna Search"),
            WS_POPUP,
            0,
            0,
            680,
            58,
            None,
            None,
            Some(hinst),
            None,
        )
    }
    .expect("Failed to create Luna Search window");

    let start_pinned = STATE.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|st| st.prefs.pinned)
            .unwrap_or(true)
    });

    if !tray_only {
        show_launcher(true);
        unsafe {
            let _ = UpdateWindow(hwnd);
        }
    } else if start_pinned {
        show_launcher(false);
        unsafe {
            let _ = UpdateWindow(hwnd);
        }
    }

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&msg);
            let _ = DispatchMessageW(&msg);
        }
    }
    unsafe {
        CoUninitialize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_bar_sits_above_taskbar_and_expands_upward() {
        let wa = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        let prefs = SearchPrefs::default();
        let compact = compute_window_layout(wa, prefs, 0, 96);
        assert!(!compact.open_upward);
        assert_eq!(compact.header_top, 0);
        assert_eq!(compact.y + compact.height, 1024);

        let expanded = compute_window_layout(wa, prefs, 4, 96);
        assert!(expanded.open_upward);
        assert_eq!(expanded.y + expanded.height, 1024);
        assert_eq!(expanded.header_top, expanded.height - 58);
    }
}
