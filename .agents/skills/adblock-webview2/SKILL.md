---
name: adblock-webview2
description: Integrates adblock-rust into WebView2 with low-overhead subresource filtering, cosmetic CSS/scriptlet injection for YouTube, and the 6-option config.json settings page. Use when implementing Stage 5, ad blocking, or browser settings.
---
# Scoped Ad-Blocking & Settings (`adblock.rs` & `config.rs`)

## Low-Overhead Network Blocking
- Initialize `adblock::Engine` from cached EasyList + EasyPrivacy + uBlock filter lists stored in `%LOCALAPPDATA%\MiniBrowser\filters\`.
- Register `AddWebResourceRequestedFilter` ONLY for `http://*` and `https://*` subresources (Script, XHR/Fetch, Subframe, Image, Media). Do NOT intercept main document HTML or local UI assets—this prevents Rust/Chromium IPC lag.
- On match, cancel/return an empty `204` response via `CreateWebResourceResponse`.

## Cosmetic & YouTube Scriptlet Injection
- Network blocking alone will not reliably remove YouTube ads.
- Query `adblock-rust` cosmetic resources and scriptlets for the current host and inject them via `AddScriptToExecuteOnDocumentCreated` (or document-start injection) so ad containers collapse and video ad scripts are neutralized.

## Settings Page (`config.json`)
Render a lightweight internal Settings tab with exactly 6 controls persisted to `%LOCALAPPDATA%\MiniBrowser\config.json`:
1. Default Search Engine (`Google`, `DuckDuckGo`, `Brave Search`)
2. Download Folder + Multi-Thread Boost (`Off`, `4x`, `8x`)
3. Tab Memory Saver: Soft Sleep (`Off`, `3m`, `5m`, `10m`) and Hard Unload (`Off`, `15m`, `30m`, `60m`)
4. Built-in Ad & Tracker Blocker (`On`/`Off` + `Update Filter Lists` button)
5. Startup Behavior (`New Tab` or `Restore Previous Tabs`)
6. Site Permissions Reset button
