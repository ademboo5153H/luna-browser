---
name: hybrid-rust-downloader
description: Builds the hybrid Windows download manager combining WebView2 DownloadStarting interception, native pass-through for blob/data/POST downloads, HttpOnly cookie extraction, and 4-8 thread reqwest + tokio byte-range downloading. Use when implementing Stage 4 or fixing broken downloads.
---
# Hybrid Multi-Thread Rust Downloader (`downloader.rs`)

## Interception & Routing (`DownloadStarting`)
Attach `add_DownloadStarting` on `ICoreWebView2_4` inside `webview_hooks.rs`:
1. **Native Pass-Through (Mandatory):** If the URI starts with `blob:` or `data:`, or cannot be fetched via a clean `GET` request, **do not cancel**—let WebView2 download it natively so Google Docs PDF exports and web-app canvas downloads never break.
2. **Rust Multi-Thread Handoff:** For standard `http://` and `https://` files (when Multi-Thread Boost is enabled):
   - Cancel the WebView2 download (`args.SetCancel(true)`).
   - Extract `HttpOnly` session cookies for the target URI using `ICoreWebView2CookieManager::GetCookies` and capture the active `User-Agent`.
   - Pass `{ url, cookie_header, user_agent, target_dir }` to `downloader.rs`.

## Multi-Thread Download Engine
1. Send a `reqwest` `HEAD` request with the extracted `Cookie` and `User-Agent` headers.
2. Check for `Accept-Ranges: bytes` and a valid `Content-Length` (> 1 MB).
3. **If supported:** Pre-allocate the file on disk and spawn 4 or 8 `tokio` tasks (per `config.json`), each requesting a `Range: bytes=start-end` slice and streaming chunks directly to its file offset (no full-file RAM buffering).
4. **Automatic Fallback:** If `HEAD` fails, ranges are unsupported, or a parallel request returns `403`/`429`, fall back seamlessly to a single streamed `GET` download.
5. Emit progress events (`bytes_done`, `total_bytes`, `speed_bps`) to the top-bar Downloads drawer.
