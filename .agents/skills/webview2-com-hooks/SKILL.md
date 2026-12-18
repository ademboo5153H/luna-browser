---
name: webview2-com-hooks
description: Attaches native Windows WebView2 COM event handlers via webview.with_webview and webview2-com for smart OAuth popups, web permissions, and clean desktop User-Agent. Use when implementing Stage 3 or debugging Google Sign-In, popups, or site permissions.
---
# Native WebView2 COM Hooks (`webview_hooks.rs`)

## Critical API Rule
Do NOT invent cross-platform Tauri callbacks for popups or permissions. Drop into native Windows COM inside `webview.with_webview(|platform_webview| { ... })` using `webview2-com` and `windows`.

## Required Handlers
1. **Clean Desktop User-Agent:** Keep WebView2's default Chromium/Edge User-Agent or set a clean desktop Chrome UA via `ICoreWebView2Settings2::SetUserAgent` with zero custom app tokens (prevents Google `403 disallowed_useragent`).
2. **Smart Popup Routing (`NewWindowRequested`):**
   - Inspect `args.Uri()` and `args.IsUserInitiated()`.
   - **OAuth / Auth / Payment domains** (`accounts.google.com`, `login.microsoftonline.com`, `appleid.apple.com`, `paypal.com`, 3DS/bank auth): Allow a real child popup window sharing the same WebView2 environment (or use `GetDeferral` + `SetNewWindow`) so `window.opener` and `postMessage` stay intact.
   - **Standard `target="_blank"` links:** Call `args.SetHandled(true)` and emit an event to open the URI as a new tab in `tabs.rs`.
3. **Web Permissions (`PermissionRequested`):**
   - Handle Clipboard Read/Write (Google Docs), Notifications (Gmail), and Camera/Microphone (Google Meet).
   - Defer the request (`GetDeferral`), prompt the user via a slim non-blocking bar in the top chrome, and apply `Allow` or `Deny` cleanly. Persist grants per origin in `config.json`.
