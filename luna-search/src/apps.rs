use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalKind {
    App,
    Folder,
    File,
}

#[derive(Debug, Clone)]
pub struct LocalItem {
    pub name: String,
    pub name_lower: String,
    pub path: String,
    pub kind: LocalKind,
}

fn push_item(out: &mut Vec<LocalItem>, seen: &mut HashSet<String>, name: String, path: String, kind: LocalKind) {
    let key = path.to_lowercase();
    if seen.insert(key) {
        let name_lower = name.to_lowercase();
        out.push(LocalItem {
            name,
            name_lower,
            path,
            kind,
        });
    }
}

fn scan_dir(
    dir: &Path,
    depth: usize,
    max_depth: usize,
    is_start_menu: bool,
    out: &mut Vec<LocalItem>,
    seen: &mut HashSet<String>,
    limit: usize,
) {
    if out.len() >= limit || depth > max_depth {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        if out.len() >= limit {
            break;
        }
        let path = entry.path();
        let Some(file_name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if file_name.starts_with('.') || file_name.eq_ignore_ascii_case("desktop.ini") {
            continue;
        }

        if path.is_dir() {
            if !is_start_menu {
                push_item(
                    out,
                    seen,
                    file_name.to_string(),
                    path.to_string_lossy().into_owned(),
                    LocalKind::Folder,
                );
            }
            scan_dir(&path, depth + 1, max_depth, is_start_menu, out, seen, limit);
            continue;
        }

        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();

        if is_start_menu {
            if matches!(ext.as_str(), "lnk" | "url" | "appref-ms" | "exe") {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    if stem.to_ascii_lowercase().contains("uninstall") {
                        continue;
                    }
                    push_item(
                        out,
                        seen,
                        stem.to_string(),
                        path.to_string_lossy().into_owned(),
                        LocalKind::App,
                    );
                }
            }
        } else {
            let kind = if matches!(ext.as_str(), "exe" | "lnk") {
                LocalKind::App
            } else {
                LocalKind::File
            };
            push_item(
                out,
                seen,
                file_name.to_string(),
                path.to_string_lossy().into_owned(),
                kind,
            );
        }
    }
}

/// Build an ultra-fast in-memory index of Start Menu apps and key user folders (~<1 MB RAM).
pub fn build_local_index() -> Vec<LocalItem> {
    let mut out = Vec::with_capacity(512);
    let mut seen = HashSet::new();

    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        let luna_exe = PathBuf::from(&local_app_data)
            .join("MiniBrowser")
            .join("minibrowser.exe");
        if luna_exe.is_file() {
            push_item(
                &mut out,
                &mut seen,
                "Luna Browser".to_string(),
                luna_exe.to_string_lossy().into_owned(),
                LocalKind::App,
            );
        }
    }

    if let Some(appdata) = std::env::var_os("APPDATA") {
        let user_sm = PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs");
        scan_dir(&user_sm, 0, 3, true, &mut out, &mut seen, 1500);
    }

    if let Some(prog_data) = std::env::var_os("ProgramData") {
        let sys_sm = PathBuf::from(prog_data)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs");
        scan_dir(&sys_sm, 0, 3, true, &mut out, &mut seen, 2500);
    }

    if let Some(profile) = std::env::var_os("USERPROFILE") {
        let prof = PathBuf::from(profile);
        for sub in ["Desktop", "Downloads", "Documents"] {
            let dir = prof.join(sub);
            scan_dir(&dir, 0, 2, false, &mut out, &mut seen, 4000);
        }
    }

    out
}

pub fn score_match(name_lower: &str, query_lower: &str, is_app: bool) -> Option<i32> {
    if query_lower.is_empty() {
        return None;
    }
    let mut score = if name_lower == query_lower {
        500
    } else if name_lower.starts_with(query_lower) {
        350
    } else if name_lower.contains(query_lower) {
        200
    } else {
        // Subsequence match (e.g. "lbr" -> "Luna Browser")
        let mut qi = query_lower.chars().peekable();
        for ch in name_lower.chars() {
            if qi.peek() == Some(&ch) {
                qi.next();
            }
        }
        if qi.peek().is_some() {
            return None;
        }
        80
    };
    if is_app {
        score += 60;
    }
    score -= (name_lower.len() as i32).min(50);
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_prefix_and_apps_above_subsequence() {
        let prefix = score_match("luna browser", "lun", true).unwrap();
        let subseq = score_match("calendar_launch_notes", "lun", false).unwrap();
        assert!(prefix > subseq);
        assert!(score_match("notepad", "zzz", true).is_none());
    }
}
