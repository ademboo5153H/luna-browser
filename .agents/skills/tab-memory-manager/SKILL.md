---
name: tab-memory-manager
description: Implements multi-tab state management, keyboard shortcuts, and two-tier WebView2 RAM saving (Soft Sleep via TrySuspend and Hard Unload with audio guard). Use when building Stage 2, tab switching, closing, or memory optimization.
---
# Multi-Tab State & Two-Tier Memory Saver

## State Model (`tabs.rs`)
- Store tabs in a thread-safe `HashMap<TabId, TabState>` inside managed Tauri state.
- `TabState` fields: `id`, `url`, `title`, `favicon`, `last_active: Instant`, `sleep_state: Active | SoftSlept | HardUnloaded`, `webview_label: Option<String>`.
- Only the active tab's child WebView is visible (`show()`); inactive tabs are hidden (`hide()`).

## Two-Tier Memory Loop
Run a background `tokio` interval (every 30s) inspecting inactive tabs:
1. **Audio Guard:** Never suspend or unload a tab if WebView2's `IsDocumentPlayingAudio` returns `true`.
2. **Tier 1 — Soft Sleep (default 5 min):** Call `ICoreWebView2_3::TrySuspend()` on the hidden child WebView. Reclaims working-set RAM while preserving DOM, forms, and scroll position. Calling `show()` / resuming on click restores it instantly.
3. **Tier 2 — Hard Unload (default 20 min):** Close and drop the child WebView (`close()`), set `webview_label = None`, and keep metadata in Rust. Clicking the tab recreates the child WebView at the saved `url`.

## Required Daily-Driver Shortcuts
Wire global/window accelerators for:
- `Ctrl+T` (new tab), `Ctrl+W` (close active tab), `Ctrl+Tab` / `Ctrl+Shift+Tab` (cycle tabs)
- `Ctrl+L` (focus Omnibox), `Ctrl+R` / `F5` (reload), `Ctrl+F` (toggle find-in-page bar)
- `Ctrl+Plus` / `Ctrl+Minus` / `Ctrl+0` (zoom in/out/reset)
