use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::app_data_dir;

const MAX_ENTRIES: usize = 2_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: u64,
    pub url: String,
    pub title: String,
    pub visited_at_ms: u64,
}

#[derive(Serialize, Deserialize)]
struct HistoryData {
    entries: Vec<HistoryEntry>,
    next_id: u64,
}

pub struct HistoryState {
    data: Mutex<HistoryData>,
    path: PathBuf,
}

impl HistoryState {
    pub fn load() -> Self {
        Self::from_path(app_data_dir().join("history.json"))
    }

    fn from_path(path: PathBuf) -> Self {
        let mut data = match fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<HistoryData>(&raw) {
                Ok(data) => data,
                Err(err) => {
                    if let Ok(entries) = serde_json::from_str::<Vec<HistoryEntry>>(&raw) {
                        HistoryData {
                            entries,
                            next_id: 1,
                        }
                    } else {
                        eprintln!("[history] Could not parse history: {err}");
                        HistoryData {
                            entries: Vec::new(),
                            next_id: 1,
                        }
                    }
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => HistoryData {
                entries: Vec::new(),
                next_id: 1,
            },
            Err(err) => {
                eprintln!("[history] Could not read history: {err}");
                HistoryData {
                    entries: Vec::new(),
                    next_id: 1,
                }
            }
        };
        let next_after_entries = data
            .entries
            .iter()
            .map(|entry| entry.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        data.next_id = data.next_id.max(next_after_entries);
        Self {
            data: Mutex::new(data),
            path,
        }
    }

    pub fn entries(&self) -> Result<Vec<HistoryEntry>, String> {
        let data = self.data.lock().map_err(|err| err.to_string())?;
        Ok(data.entries.iter().rev().cloned().collect())
    }

    pub fn record_visit(&self, url: &str, title: &str) -> Result<Option<u64>, String> {
        let Ok(parsed) = tauri::Url::parse(url) else {
            return Ok(None);
        };
        if !matches!(parsed.scheme(), "http" | "https") {
            return Ok(None);
        }
        let mut data = self.data.lock().map_err(|err| err.to_string())?;
        let id = data.next_id;
        data.next_id = data.next_id.saturating_add(1);
        let visited_at_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis() as u64)
            .unwrap_or(0);
        data.entries.push(HistoryEntry {
            id,
            url: parsed.to_string(),
            title: clean_title(title, url),
            visited_at_ms,
        });
        if data.entries.len() > MAX_ENTRIES {
            let excess = data.entries.len() - MAX_ENTRIES;
            data.entries.drain(..excess);
        }
        self.save(&data)?;
        Ok(Some(id))
    }

    pub fn update_title(&self, id: u64, title: &str) -> Result<(), String> {
        let mut data = self.data.lock().map_err(|err| err.to_string())?;
        if let Some(entry) = data.entries.iter_mut().find(|entry| entry.id == id) {
            let cleaned = clean_title(title, &entry.url);
            if entry.title != cleaned {
                entry.title = cleaned;
                self.save(&data)?;
            }
        }
        Ok(())
    }

    pub fn remove(&self, id: u64) -> Result<(), String> {
        let mut data = self.data.lock().map_err(|err| err.to_string())?;
        let before = data.entries.len();
        data.entries.retain(|entry| entry.id != id);
        if data.entries.len() != before {
            self.save(&data)?;
        }
        Ok(())
    }

    pub fn clear(&self) -> Result<(), String> {
        let mut data = self.data.lock().map_err(|err| err.to_string())?;
        data.entries.clear();
        self.save(&data)
    }

    fn save(&self, data: &HistoryData) -> Result<(), String> {
        let raw = serde_json::to_vec(data).map_err(|err| err.to_string())?;
        fs::write(&self.path, raw).map_err(|err| format!("Could not save history: {err}"))
    }
}

fn clean_title(title: &str, url: &str) -> String {
    let trimmed = title.trim();
    if trimmed.is_empty() || trimmed == "New Tab" {
        url.to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_persists_and_removes_web_visits() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("minibrowser-history-{unique}.json"));
        let history = HistoryState::from_path(path.clone());

        assert_eq!(
            history
                .record_visit("minibrowser://newtab", "New Tab")
                .unwrap(),
            None
        );
        let first = history
            .record_visit("https://example.com/", "")
            .unwrap()
            .unwrap();
        let second = history
            .record_visit("https://example.org/", "Example")
            .unwrap()
            .unwrap();
        history.update_title(first, "Example Domain").unwrap();

        let reloaded = HistoryState::from_path(path.clone());
        let entries = reloaded.entries().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].id, second);
        assert_eq!(entries[1].title, "Example Domain");

        reloaded.remove(first).unwrap();
        assert_eq!(
            HistoryState::from_path(path.clone())
                .entries()
                .unwrap()
                .len(),
            1
        );
        reloaded.clear().unwrap();
        assert!(HistoryState::from_path(path.clone())
            .entries()
            .unwrap()
            .is_empty());
        let after_clear = HistoryState::from_path(path.clone())
            .record_visit("https://example.net/", "New visit")
            .unwrap()
            .unwrap();
        assert!(after_clear > second);
        reloaded.update_title(after_clear, "Old tab title").unwrap();
        assert_eq!(
            HistoryState::from_path(path.clone()).entries().unwrap()[0].title,
            "New visit"
        );
        fs::remove_file(path).unwrap();
    }
}
