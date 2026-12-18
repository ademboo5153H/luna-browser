---
name: tauri-v2-shell-layout
description: Scaffolds and maintains the Tauri v2 (2.13+) Windows desktop shell, 42px Vanilla HTML/CSS/JS top bar, child WebView mounting, DPI-aware resize bounds, and shared persistent profile directory. Use when setting up Stage 1, editing Cargo.toml, tauri.conf.json, capabilities, or fixing WebView layout/clipping issues.
---
# Tauri v2 Shell & Layout (Windows-First)

## Hard Constraints
- Target **Windows + Edge WebView2** only. Do not add Linux/WebKitGTK/CEF abstractions.
- Use **Tauri v2 (`2.13.0+`)** with `features = ["unstable"]` in `Cargo.toml` for child WebView support.
- Enable `core:webview:allow-create-webview` in `src-tauri/capabilities/default.json`.
- Frontend top chrome MUST be pure **HTML + CSS + Vanilla JS** (zero React/Vue/Tailwind build bloat).

## Layout & Profile Rules
1. **Top Bar:** Fixed `42px` logical height containing Back, Forward, Reload, Omnibox (URL or search), Tab strip, Downloads button, and Settings button.
2. **Child WebView Bounds:** Mount content WebViews at `y = 42.0` (logical) with height `window_height - 42.0`.
3. **DPI & Resize Sync:** Listen to the main window's `WindowEvent::Resized` and `WindowEvent::ScaleFactorChanged` in Rust. Convert physical size using `scale_factor` and update the active child WebView's position and size immediately to prevent clipping or gaps.
4. **Shared Persistent Profile:** Point every WebView's `data_directory` to `%LOCALAPPDATA%\MiniBrowser\Profile` so all tabs share one Chromium process, cookie store, and persistent logins (Gmail, Drive, YouTube).
5. **Module Split:** Keep Rust code modular across `src-tauri/src/tabs.rs`, `webview_hooks.rs`, `downloader.rs`, `adblock.rs`, `config.rs`, and `commands.rs`.
