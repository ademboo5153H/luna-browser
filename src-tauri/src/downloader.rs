use reqwest::header::{ACCEPT_RANGES, CONTENT_LENGTH, COOKIE, LOCATION, RANGE, USER_AGENT};
use reqwest::{Method, Response, StatusCode};
use serde::Serialize;
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::windows::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

use crate::config::ConfigState;

pub type DownloadId = u64;

const MIN_MULTITHREAD_BYTES: u64 = 1_048_576; // 1 MB

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadStatus {
    InProgress,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadItem {
    pub id: DownloadId,
    pub file_name: String,
    pub file_path: String,
    pub url: String,
    pub mode: String,
    pub status: DownloadStatus,
    pub bytes_done: u64,
    pub total_bytes: u64,
    pub speed_bps: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadsPayload {
    pub drawer_open: bool,
    pub items: Vec<DownloadItem>,
}

pub struct DownloadManager {
    items: Mutex<Vec<DownloadItem>>,
    cancel_flags: Mutex<HashMap<DownloadId, Arc<AtomicBool>>>,
    next_id: AtomicU64,
    drawer_open: AtomicBool,
}

impl DownloadManager {
    pub fn new() -> Self {
        Self {
            items: Mutex::new(Vec::new()),
            cancel_flags: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            drawer_open: AtomicBool::new(false),
        }
    }

    pub fn is_drawer_open(&self) -> bool {
        self.drawer_open.load(Ordering::Relaxed)
    }

    pub fn set_drawer_open(&self, open: bool) -> bool {
        self.drawer_open.store(open, Ordering::Relaxed);
        open
    }

    pub fn toggle_drawer(&self) -> bool {
        let prev = self.drawer_open.fetch_xor(true, Ordering::Relaxed);
        !prev
    }

    pub fn snapshot(&self) -> DownloadsPayload {
        let items = self.items.lock().map(|g| g.clone()).unwrap_or_default();
        DownloadsPayload {
            drawer_open: self.is_drawer_open(),
            items,
        }
    }

    pub fn register_download(
        &self,
        file_name: String,
        file_path: String,
        url: String,
        mode: String,
        total_bytes: u64,
        cancel_flag: Arc<AtomicBool>,
    ) -> DownloadId {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut flags) = self.cancel_flags.lock() {
            flags.insert(id, cancel_flag);
        }
        if let Ok(mut items) = self.items.lock() {
            items.insert(
                0,
                DownloadItem {
                    id,
                    file_name,
                    file_path,
                    url,
                    mode,
                    status: DownloadStatus::InProgress,
                    bytes_done: 0,
                    total_bytes,
                    speed_bps: 0,
                    error: None,
                },
            );
        }
        id
    }

    pub fn update_progress(
        &self,
        id: DownloadId,
        bytes_done: u64,
        total_bytes: Option<u64>,
        speed_bps: u64,
    ) {
        if let Ok(mut items) = self.items.lock() {
            if let Some(item) = items.iter_mut().find(|i| i.id == id) {
                if item.status == DownloadStatus::InProgress {
                    item.bytes_done = bytes_done;
                    if let Some(total) = total_bytes {
                        if total > 0 {
                            item.total_bytes = total;
                        }
                    }
                    item.speed_bps = speed_bps;
                }
            }
        }
    }

    pub fn set_mode(&self, id: DownloadId, mode: String) {
        if let Ok(mut items) = self.items.lock() {
            if let Some(item) = items.iter_mut().find(|i| i.id == id) {
                item.mode = mode;
            }
        }
    }

    pub fn mark_finished(
        &self,
        id: DownloadId,
        status: DownloadStatus,
        bytes_done: u64,
        total_bytes: Option<u64>,
        error: Option<String>,
    ) {
        if let Ok(mut items) = self.items.lock() {
            if let Some(item) = items.iter_mut().find(|i| i.id == id) {
                item.status = status;
                item.bytes_done = bytes_done;
                if let Some(total) = total_bytes {
                    if total > 0 {
                        item.total_bytes = total;
                    }
                }
                item.speed_bps = 0;
                item.error = error;
            }
        }
        if let Ok(mut flags) = self.cancel_flags.lock() {
            flags.remove(&id);
        }
    }

    pub fn cancel_download(&self, id: DownloadId) {
        if let Ok(flags) = self.cancel_flags.lock() {
            if let Some(flag) = flags.get(&id) {
                flag.store(true, Ordering::Relaxed);
            }
        }
        if let Ok(mut items) = self.items.lock() {
            if let Some(item) = items.iter_mut().find(|i| i.id == id) {
                if item.status == DownloadStatus::InProgress {
                    item.status = DownloadStatus::Cancelled;
                    item.speed_bps = 0;
                }
            }
        }
    }

    pub fn clear_finished(&self) {
        if let Ok(mut items) = self.items.lock() {
            items.retain(|i| i.status == DownloadStatus::InProgress);
        }
    }
}

impl Default for DownloadManager {
    fn default() -> Self {
        Self::new()
    }
}

pub fn emit_downloads_changed(app: &AppHandle) {
    let mgr = app.state::<DownloadManager>();
    let _ = app.emit("downloads-changed", mgr.snapshot());
}

#[derive(Debug, Clone)]
pub struct HeadProbeResult {
    pub is_method_not_allowed: bool,
    pub supports_ranges: bool,
    pub content_length: u64,
    pub final_url: String,
}

pub fn build_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| format!("failed to build HTTP client: {e}"))
}

/// Only send extracted session cookies to the exact original host + port without HTTPS->HTTP downgrade.
pub fn should_forward_cookies(origin: &tauri::Url, target: &tauri::Url) -> bool {
    if origin.scheme() == "https" && target.scheme() != "https" {
        return false;
    }
    if !matches!(target.scheme(), "http" | "https") {
        return false;
    }
    match (origin.host_str(), target.host_str()) {
        (Some(a), Some(b)) => {
            a.eq_ignore_ascii_case(b)
                && origin.port_or_known_default() == target.port_or_known_default()
        }
        _ => false,
    }
}

struct RequestAuth<'a> {
    cookie_origin_url: &'a str,
    cookie_header: &'a str,
    user_agent: &'a str,
}

async fn send_with_safe_redirects(
    client: &reqwest::Client,
    method: Method,
    start_url: &str,
    auth: &RequestAuth<'_>,
    range_header: Option<&str>,
    timeout: Option<Duration>,
) -> Result<(Response, String), String> {
    const MAX_REDIRECTS: usize = 10;

    let origin = tauri::Url::parse(auth.cookie_origin_url)
        .map_err(|e| format!("invalid origin URL: {e}"))?;
    let mut current =
        tauri::Url::parse(start_url).map_err(|e| format!("invalid target URL: {e}"))?;
    if !matches!(current.scheme(), "http" | "https") {
        return Err("unsupported URL scheme".to_string());
    }

    for _ in 0..=MAX_REDIRECTS {
        let mut req = client.request(method.clone(), current.as_str());
        if let Some(t) = timeout {
            req = req.timeout(t);
        }
        if !auth.user_agent.is_empty() {
            req = req.header(USER_AGENT, auth.user_agent);
        }
        if let Some(range) = range_header {
            req = req.header(RANGE, range);
        }
        if !auth.cookie_header.is_empty() && should_forward_cookies(&origin, &current) {
            req = req.header(COOKIE, auth.cookie_header);
        }

        let resp = req
            .send()
            .await
            .map_err(|e| format!("request failed: {e}"))?;

        if matches!(
            resp.status(),
            StatusCode::MOVED_PERMANENTLY
                | StatusCode::FOUND
                | StatusCode::SEE_OTHER
                | StatusCode::TEMPORARY_REDIRECT
                | StatusCode::PERMANENT_REDIRECT
        ) {
            let Some(loc) = resp.headers().get(LOCATION).and_then(|v| v.to_str().ok()) else {
                return Ok((resp, current.to_string()));
            };
            let next = current
                .join(loc)
                .map_err(|e| format!("invalid redirect target: {e}"))?;
            if !matches!(next.scheme(), "http" | "https") {
                return Err("blocked redirect to non-HTTP(S) scheme".to_string());
            }
            current = next;
            continue;
        }

        return Ok((resp, current.to_string()));
    }

    Err("too many HTTP redirects".to_string())
}

pub async fn probe_head(
    client: &reqwest::Client,
    url: &str,
    cookie_header: &str,
    user_agent: &str,
) -> HeadProbeResult {
    let auth = RequestAuth {
        cookie_origin_url: url,
        cookie_header,
        user_agent,
    };
    match send_with_safe_redirects(
        client,
        Method::HEAD,
        url,
        &auth,
        None,
        Some(Duration::from_secs(10)),
    )
    .await
    {
        Ok((resp, final_url)) => {
            let status = resp.status();
            if status == StatusCode::METHOD_NOT_ALLOWED {
                return HeadProbeResult {
                    is_method_not_allowed: true,
                    supports_ranges: false,
                    content_length: 0,
                    final_url,
                };
            }
            if !status.is_success() {
                return HeadProbeResult {
                    is_method_not_allowed: false,
                    supports_ranges: false,
                    content_length: 0,
                    final_url,
                };
            }

            let accept_ranges = resp
                .headers()
                .get(ACCEPT_RANGES)
                .and_then(|v| v.to_str().ok())
                .map(|v| v.to_ascii_lowercase().contains("bytes"))
                .unwrap_or(false);

            let content_length = resp
                .headers()
                .get(CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok())
                .unwrap_or(0);

            HeadProbeResult {
                is_method_not_allowed: false,
                supports_ranges: accept_ranges && content_length > MIN_MULTITHREAD_BYTES,
                content_length,
                final_url,
            }
        }
        Err(_) => HeadProbeResult {
            is_method_not_allowed: false,
            supports_ranges: false,
            content_length: 0,
            final_url: url.to_string(),
        },
    }
}

pub fn resolve_target_path(
    app: &AppHandle,
    suggested_path: &str,
    url: &str,
) -> Result<(String, PathBuf), String> {
    let download_dir_str = app.state::<ConfigState>().snapshot().download_dir;
    let target_dir = PathBuf::from(&download_dir_str);
    fs::create_dir_all(&target_dir).map_err(|e| {
        format!(
            "failed to create download dir {}: {e}",
            target_dir.display()
        )
    })?;

    let raw_name = Path::new(suggested_path)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .or_else(|| {
            tauri::Url::parse(url).ok().and_then(|u| {
                u.path_segments()
                    .and_then(|mut segs| segs.next_back())
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string)
            })
        })
        .unwrap_or_else(|| "download.bin".to_string());

    let clean_name = sanitize_filename(&raw_name);
    let unique_path = make_unique_path(&target_dir, &clean_name);
    let final_name = unique_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("download.bin")
        .to_string();

    Ok((final_name, unique_path))
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "download.bin".to_string()
    } else {
        trimmed.to_string()
    }
}

fn make_unique_path(dir: &Path, filename: &str) -> PathBuf {
    let candidate = dir.join(filename);
    if !candidate.exists() && !part_path_for(&candidate).exists() {
        return candidate;
    }

    let path = Path::new(filename);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("download");
    let ext = path.extension().and_then(|e| e.to_str());

    for n in 1..10_000 {
        let next_name = match ext {
            Some(ext) if !ext.is_empty() => format!("{stem} ({n}).{ext}"),
            _ => format!("{stem} ({n})"),
        };
        let next_path = dir.join(next_name);
        if !next_path.exists() && !part_path_for(&next_path).exists() {
            return next_path;
        }
    }

    dir.join(format!("{stem}_{}", Instant::now().elapsed().as_nanos()))
}

fn part_path_for(target: &Path) -> PathBuf {
    let mut os = target.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

pub fn compute_byte_ranges(total_bytes: u64, threads: u8) -> Vec<(u64, u64)> {
    if total_bytes == 0 {
        return Vec::new();
    }
    let min_chunk = 262_144_u64; // 256 KB
    let max_by_size = (total_bytes / min_chunk).max(1);
    let count = u64::from(threads.clamp(1, 8)).min(max_by_size);
    let base = total_bytes / count;
    let rem = total_bytes % count;

    let mut ranges = Vec::with_capacity(count as usize);
    let mut offset = 0_u64;
    for i in 0..count {
        let len = base + if i < rem { 1 } else { 0 };
        if len > 0 {
            ranges.push((offset, offset + len - 1));
            offset += len;
        }
    }
    ranges
}

pub struct DownloadJob {
    pub url: String,
    pub cookie_header: String,
    pub user_agent: String,
    pub target_path: PathBuf,
    pub file_name: String,
    pub threads: u8,
}

pub async fn start_http_download(
    app: AppHandle,
    client: reqwest::Client,
    job: DownloadJob,
    head: HeadProbeResult,
) {
    let DownloadJob {
        url,
        cookie_header,
        user_agent,
        target_path,
        file_name,
        threads,
    } = job;
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let use_multi = head.supports_ranges && threads >= 4;
    let mode_label = if use_multi {
        format!("{threads}x")
    } else {
        "1x".to_string()
    };

    let mgr = app.state::<DownloadManager>();
    let id = mgr.register_download(
        file_name,
        target_path.to_string_lossy().into_owned(),
        url.clone(),
        mode_label,
        head.content_length,
        cancel_flag.clone(),
    );
    mgr.set_drawer_open(true);
    emit_downloads_changed(&app);
    crate::tabs::sync_active_bounds_from_window(&app);

    let part_path = part_path_for(&target_path);
    let cookie_origin_url = url.clone();
    let effective_url = if head.final_url.is_empty() {
        url
    } else {
        head.final_url
    };

    let done_counter = Arc::new(AtomicU64::new(0));
    let total_atomic = Arc::new(AtomicU64::new(head.content_length));
    let ticker_stop = Arc::new(AtomicBool::new(false));

    // Spawn 200ms progress reporter
    let app_tick = app.clone();
    let done_tick = done_counter.clone();
    let total_tick = total_atomic.clone();
    let stop_tick = ticker_stop.clone();
    let cancel_tick = cancel_flag.clone();
    let ticker = tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(200));
        let mut last_bytes = 0_u64;
        let mut last_time = Instant::now();
        loop {
            interval.tick().await;
            if stop_tick.load(Ordering::Relaxed) || cancel_tick.load(Ordering::Relaxed) {
                break;
            }
            let now = Instant::now();
            let cur_bytes = done_tick.load(Ordering::Relaxed);
            let elapsed = now.saturating_duration_since(last_time).as_secs_f64();
            let speed = if elapsed > 0.05 {
                ((cur_bytes.saturating_sub(last_bytes)) as f64 / elapsed) as u64
            } else {
                0
            };
            last_bytes = cur_bytes;
            last_time = now;

            let total = total_tick.load(Ordering::Relaxed);
            app_tick.state::<DownloadManager>().update_progress(
                id,
                cur_bytes,
                (total > 0).then_some(total),
                speed,
            );
            emit_downloads_changed(&app_tick);
        }
    });

    let mut completed_ok = false;
    let mut final_error: Option<String> = None;

    if use_multi {
        match run_parallel_ranges(
            &client,
            &effective_url,
            &cookie_origin_url,
            &cookie_header,
            &user_agent,
            &part_path,
            head.content_length,
            threads,
            &done_counter,
            &cancel_flag,
        )
        .await
        {
            Ok(()) => {
                completed_ok = true;
            }
            Err(RangeError::Cancelled) => {
                final_error = None;
            }
            Err(RangeError::FallbackToSingle(reason)) => {
                eprintln!("[downloader] Falling back to single-stream GET for id={id}: {reason}");
                done_counter.store(0, Ordering::Relaxed);
                app.state::<DownloadManager>()
                    .set_mode(id, "1x Fallback".to_string());
                emit_downloads_changed(&app);

                match run_single_stream(
                    &client,
                    &effective_url,
                    &cookie_origin_url,
                    &cookie_header,
                    &user_agent,
                    &part_path,
                    &done_counter,
                    &total_atomic,
                    &cancel_flag,
                )
                .await
                {
                    Ok(()) => completed_ok = true,
                    Err(err) => final_error = Some(err),
                }
            }
        }
    } else {
        match run_single_stream(
            &client,
            &effective_url,
            &cookie_origin_url,
            &cookie_header,
            &user_agent,
            &part_path,
            &done_counter,
            &total_atomic,
            &cancel_flag,
        )
        .await
        {
            Ok(()) => completed_ok = true,
            Err(err) => final_error = Some(err),
        }
    }

    ticker_stop.store(true, Ordering::Relaxed);
    let _ = ticker.await;

    let was_cancelled = cancel_flag.load(Ordering::Relaxed);
    let final_bytes = done_counter.load(Ordering::Relaxed);
    let final_total = total_atomic.load(Ordering::Relaxed);

    if was_cancelled {
        let _ = fs::remove_file(&part_path);
        app.state::<DownloadManager>().mark_finished(
            id,
            DownloadStatus::Cancelled,
            final_bytes,
            (final_total > 0).then_some(final_total),
            None,
        );
    } else if completed_ok {
        if let Err(err) = fs::rename(&part_path, &target_path) {
            let _ = fs::remove_file(&part_path);
            app.state::<DownloadManager>().mark_finished(
                id,
                DownloadStatus::Failed,
                final_bytes,
                (final_total > 0).then_some(final_total),
                Some(format!("Failed to finalize file: {err}")),
            );
        } else {
            let done_total = if final_total > 0 {
                final_total
            } else {
                final_bytes
            };
            app.state::<DownloadManager>().mark_finished(
                id,
                DownloadStatus::Completed,
                done_total,
                Some(done_total),
                None,
            );
        }
    } else {
        let _ = fs::remove_file(&part_path);
        app.state::<DownloadManager>().mark_finished(
            id,
            DownloadStatus::Failed,
            final_bytes,
            (final_total > 0).then_some(final_total),
            final_error.or_else(|| Some("Download failed".to_string())),
        );
    }

    emit_downloads_changed(&app);
}

enum RangeError {
    Cancelled,
    FallbackToSingle(String),
}

#[allow(clippy::too_many_arguments)]
async fn run_parallel_ranges(
    client: &reqwest::Client,
    url: &str,
    cookie_origin_url: &str,
    cookie_header: &str,
    user_agent: &str,
    part_path: &Path,
    total_bytes: u64,
    threads: u8,
    done_counter: &Arc<AtomicU64>,
    cancel_flag: &Arc<AtomicBool>,
) -> Result<(), RangeError> {
    let ranges = compute_byte_ranges(total_bytes, threads);
    if ranges.is_empty() {
        return Err(RangeError::FallbackToSingle(
            "empty byte ranges".to_string(),
        ));
    }

    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(part_path)
        .map_err(|e| RangeError::FallbackToSingle(format!("file open failed: {e}")))?;

    file.set_len(total_bytes)
        .map_err(|e| RangeError::FallbackToSingle(format!("pre-allocation failed: {e}")))?;

    let shared_file = Arc::new(file);
    let abort_flag = Arc::new(AtomicBool::new(false));
    let mut handles = Vec::with_capacity(ranges.len());

    for (start, end) in ranges {
        let client_c = client.clone();
        let url_c = url.to_string();
        let origin_c = cookie_origin_url.to_string();
        let cookie_c = cookie_header.to_string();
        let ua_c = user_agent.to_string();
        let file_c = shared_file.clone();
        let done_c = done_counter.clone();
        let cancel_c = cancel_flag.clone();
        let abort_c = abort_flag.clone();

        handles.push(tauri::async_runtime::spawn(async move {
            let range_str = format!("bytes={start}-{end}");
            let auth = RequestAuth {
                cookie_origin_url: &origin_c,
                cookie_header: &cookie_c,
                user_agent: &ua_c,
            };
            let (mut resp, _) = send_with_safe_redirects(
                &client_c,
                Method::GET,
                &url_c,
                &auth,
                Some(&range_str),
                None,
            )
            .await
            .map_err(|e| {
                abort_c.store(true, Ordering::Relaxed);
                format!("range request error: {e}")
            })?;

            if resp.status() != StatusCode::PARTIAL_CONTENT {
                abort_c.store(true, Ordering::Relaxed);
                return Err(format!("unexpected status {} for range", resp.status()));
            }

            let mut write_offset = start;
            while let Some(chunk) = resp.chunk().await.map_err(|e| {
                abort_c.store(true, Ordering::Relaxed);
                format!("range stream error: {e}")
            })? {
                if cancel_c.load(Ordering::Relaxed) || abort_c.load(Ordering::Relaxed) {
                    return Err("aborted".to_string());
                }
                let expected_max = end - write_offset + 1;
                let slice_len = (chunk.len() as u64).min(expected_max) as usize;
                write_all_at(&file_c, &chunk[..slice_len], write_offset).map_err(|e| {
                    abort_c.store(true, Ordering::Relaxed);
                    format!("disk write error: {e}")
                })?;
                write_offset += slice_len as u64;
                done_c.fetch_add(slice_len as u64, Ordering::Relaxed);
                if write_offset > end {
                    break;
                }
            }

            if write_offset <= end {
                abort_c.store(true, Ordering::Relaxed);
                return Err("range ended early".to_string());
            }

            Ok::<(), String>(())
        }));
    }

    let mut first_err: Option<String> = None;
    for handle in handles {
        match handle.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some(format!("worker panicked: {e}"));
                }
            }
        }
    }

    drop(shared_file);

    if cancel_flag.load(Ordering::Relaxed) {
        return Err(RangeError::Cancelled);
    }
    if let Some(err) = first_err {
        return Err(RangeError::FallbackToSingle(err));
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_single_stream(
    client: &reqwest::Client,
    url: &str,
    cookie_origin_url: &str,
    cookie_header: &str,
    user_agent: &str,
    part_path: &Path,
    done_counter: &Arc<AtomicU64>,
    total_atomic: &Arc<AtomicU64>,
    cancel_flag: &Arc<AtomicBool>,
) -> Result<(), String> {
    let auth = RequestAuth {
        cookie_origin_url,
        cookie_header,
        user_agent,
    };
    let (mut resp, _) = send_with_safe_redirects(client, Method::GET, url, &auth, None, None)
        .await
        .map_err(|e| format!("GET failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP error {}", resp.status()));
    }

    if let Some(len) = resp.content_length() {
        if len > 0 {
            total_atomic.store(len, Ordering::Relaxed);
        }
    }

    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(part_path)
        .map_err(|e| format!("failed to open part file: {e}"))?;

    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("stream error: {e}"))?
    {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("cancelled".to_string());
        }
        file.write_all(&chunk)
            .map_err(|e| format!("disk write error: {e}"))?;
        done_counter.fetch_add(chunk.len() as u64, Ordering::Relaxed);
    }

    file.flush().map_err(|e| format!("flush error: {e}"))?;
    Ok(())
}

fn write_all_at(file: &File, mut buf: &[u8], mut offset: u64) -> std::io::Result<()> {
    while !buf.is_empty() {
        let written = file.seek_write(buf, offset)?;
        if written == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "seek_write wrote 0 bytes",
            ));
        }
        buf = &buf[written..];
        offset += written as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_byte_ranges_contiguously() {
        let ranges = compute_byte_ranges(10_000_003, 4);
        assert_eq!(ranges.len(), 4);
        assert_eq!(ranges[0].0, 0);
        assert_eq!(ranges.last().unwrap().1, 10_000_002);
        for pair in ranges.windows(2) {
            assert_eq!(pair[0].1 + 1, pair[1].0);
        }
    }

    #[test]
    fn sanitizes_windows_filenames() {
        assert_eq!(sanitize_filename("report:final?.pdf"), "report_final_.pdf");
        assert_eq!(sanitize_filename("   ...  "), "download.bin");
    }

    #[test]
    fn strips_cookies_on_cross_host_and_https_downgrade_redirects() {
        let origin = tauri::Url::parse("https://files.example.com/dl").unwrap();
        assert!(should_forward_cookies(
            &origin,
            &tauri::Url::parse("https://files.example.com/cdn/file.zip").unwrap()
        ));
        assert!(!should_forward_cookies(
            &origin,
            &tauri::Url::parse("http://files.example.com/cdn/file.zip").unwrap()
        ));
        assert!(!should_forward_cookies(
            &origin,
            &tauri::Url::parse("https://evil-tracker.net/file.zip").unwrap()
        ));
        assert!(!should_forward_cookies(
            &origin,
            &tauri::Url::parse("https://files.example.com:8443/file.zip").unwrap()
        ));
    }
}
