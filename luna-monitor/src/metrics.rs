use std::collections::{HashMap, HashSet};
use std::mem::size_of;

use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    GetProcessTimes, GetSystemTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

#[derive(Clone, Debug)]
pub struct ProcessRow {
    pub pid: u32,
    pub parent_pid: u32,
    pub name: String,
    pub private_bytes: u64,
    pub cpu_ticks: u64,
    pub created_ticks: u64,
    pub cpu_percent: f64,
    pub readable: bool,
}

#[derive(Clone, Debug)]
pub struct ProcessGroup {
    pub root_pid: u32,
    pub name: String,
    pub private_bytes: u64,
    pub cpu_percent: f64,
    pub unreadable: usize,
    pub processes: Vec<ProcessRow>,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub cpu_percent: f64,
    pub memory_percent: u32,
    pub used_bytes: u64,
    pub total_bytes: u64,
    pub groups: Vec<ProcessGroup>,
    pub unreadable: usize,
    pub has_cpu_sample: bool,
}

#[derive(Default)]
pub struct Sampler {
    previous_system: Option<(u64, u64)>,
    previous_process: HashMap<u32, (u64, u64)>,
}

fn ticks(value: FILETIME) -> u64 {
    (u64::from(value.dwHighDateTime) << 32) | u64::from(value.dwLowDateTime)
}

fn executable_name(name: &[u16]) -> String {
    let end = name.iter().position(|v| *v == 0).unwrap_or(name.len());
    String::from_utf16_lossy(&name[..end])
}

fn display_name(exe: &str) -> String {
    match exe.to_ascii_lowercase().as_str() {
        "minibrowser.exe" => "Luna Browser".to_string(),
        "luna-search.exe" => "Luna Search".to_string(),
        "luna-pdf.exe" => "Luna PDF".to_string(),
        "luna-monitor.exe" => "Luna Monitor".to_string(),
        "msedge.exe" => "Microsoft Edge".to_string(),
        "searchhost.exe" => "Windows Search".to_string(),
        "msmpeng.exe" => "Microsoft Defender".to_string(),
        "explorer.exe" => "File Explorer".to_string(),
        _ => exe.strip_suffix(".exe").unwrap_or(exe).to_string(),
    }
}

fn is_group_boundary(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "explorer.exe"
            | "services.exe"
            | "svchost.exe"
            | "wininit.exe"
            | "winlogon.exe"
            | "system"
            | "taskhostw.exe"
            | "cmd.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "windowsterminal.exe"
    )
}

fn group_root(pid: u32, rows: &HashMap<u32, ProcessRow>) -> u32 {
    let mut current = pid;
    let mut seen = HashSet::new();
    while seen.insert(current) {
        let Some(row) = rows.get(&current) else {
            break;
        };
        let Some(parent) = rows.get(&row.parent_pid) else {
            break;
        };
        if parent.pid == current || is_group_boundary(&parent.name) {
            break;
        }
        current = parent.pid;
    }
    current
}

fn collect_processes() -> Vec<ProcessRow> {
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return Vec::new();
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut rows = Vec::new();
    if unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok() {
        loop {
            let pid = entry.th32ProcessID;
            if pid != 0 {
                let mut row = ProcessRow {
                    pid,
                    parent_pid: entry.th32ParentProcessID,
                    name: executable_name(&entry.szExeFile),
                    private_bytes: 0,
                    cpu_ticks: 0,
                    created_ticks: 0,
                    cpu_percent: 0.0,
                    readable: false,
                };
                if let Ok(handle) =
                    unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
                {
                    let mut memory = PROCESS_MEMORY_COUNTERS_EX2 {
                        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
                        ..Default::default()
                    };
                    if unsafe {
                        GetProcessMemoryInfo(
                            handle,
                            (&mut memory as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(),
                            size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
                        )
                    }
                    .is_ok()
                    {
                        row.private_bytes = memory.PrivateWorkingSetSize as u64;
                        row.readable = true;
                    }
                    let (mut created, mut exited, mut kernel, mut user) = (
                        FILETIME::default(),
                        FILETIME::default(),
                        FILETIME::default(),
                        FILETIME::default(),
                    );
                    if unsafe {
                        GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user)
                    }
                    .is_ok()
                    {
                        row.created_ticks = ticks(created);
                        row.cpu_ticks = ticks(kernel).saturating_add(ticks(user));
                    }
                    unsafe {
                        let _ = CloseHandle(handle);
                    }
                }
                rows.push(row);
            }
            if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
                break;
            }
        }
    }
    unsafe {
        let _ = CloseHandle(snapshot);
    }
    rows
}

impl Sampler {
    pub fn sample(&mut self) -> Snapshot {
        let mut result = Snapshot::default();
        let mut memory = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if unsafe { GlobalMemoryStatusEx(&mut memory) }.is_ok() {
            result.memory_percent = memory.dwMemoryLoad;
            result.total_bytes = memory.ullTotalPhys;
            result.used_bytes = memory.ullTotalPhys.saturating_sub(memory.ullAvailPhys);
        }

        let (mut idle, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        let system_now =
            if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }
                .is_ok()
            {
                let total = ticks(kernel).saturating_add(ticks(user));
                Some((total, ticks(idle)))
            } else {
                None
            };
        let total_delta = match (self.previous_system, system_now) {
            (Some((old_total, old_idle)), Some((total, idle))) if total > old_total => {
                let total_delta = total - old_total;
                let idle_delta = idle.saturating_sub(old_idle);
                result.cpu_percent = (100.0 * total_delta.saturating_sub(idle_delta) as f64
                    / total_delta as f64)
                    .clamp(0.0, 100.0);
                result.has_cpu_sample = true;
                total_delta
            }
            _ => 0,
        };
        self.previous_system = system_now;

        let mut rows = collect_processes();
        let mut current_times = HashMap::with_capacity(rows.len());
        for row in &mut rows {
            if total_delta != 0 {
                if let Some((old_ticks, old_created)) = self.previous_process.get(&row.pid) {
                    if *old_created == row.created_ticks && row.created_ticks != 0 {
                        let delta = row.cpu_ticks.saturating_sub(*old_ticks);
                        row.cpu_percent =
                            (delta as f64 * 100.0 / total_delta as f64).clamp(0.0, 100.0);
                    }
                }
            }
            current_times.insert(row.pid, (row.cpu_ticks, row.created_ticks));
            if !row.readable {
                result.unreadable += 1;
            }
        }
        self.previous_process = current_times;

        let by_pid: HashMap<u32, ProcessRow> = rows.iter().cloned().map(|r| (r.pid, r)).collect();
        let mut groups: HashMap<u32, ProcessGroup> = HashMap::new();
        for row in rows {
            let root_pid = group_root(row.pid, &by_pid);
            let root_name = by_pid
                .get(&root_pid)
                .map(|root| display_name(&root.name))
                .unwrap_or_else(|| display_name(&row.name));
            let group = groups.entry(root_pid).or_insert_with(|| ProcessGroup {
                root_pid,
                name: root_name,
                private_bytes: 0,
                cpu_percent: 0.0,
                unreadable: 0,
                processes: Vec::new(),
            });
            group.private_bytes = group.private_bytes.saturating_add(row.private_bytes);
            group.cpu_percent += row.cpu_percent;
            if !row.readable {
                group.unreadable += 1;
            }
            group.processes.push(row);
        }
        result.groups = groups.into_values().collect();
        for group in &mut result.groups {
            group
                .processes
                .sort_by(|a, b| b.private_bytes.cmp(&a.private_bytes));
        }
        result
            .groups
            .sort_by(|a, b| b.private_bytes.cmp(&a.private_bytes));
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_webview_children_with_browser_not_desktop_shell() {
        let rows: HashMap<u32, ProcessRow> = [
            (1, 0, "explorer.exe"),
            (2, 1, "minibrowser.exe"),
            (3, 2, "msedgewebview2.exe"),
            (4, 3, "msedgewebview2.exe"),
            (5, 1, "luna-search.exe"),
        ]
        .into_iter()
        .map(|(pid, parent_pid, name)| {
            (
                pid,
                ProcessRow {
                    pid,
                    parent_pid,
                    name: name.into(),
                    private_bytes: 0,
                    cpu_ticks: 0,
                    created_ticks: 0,
                    cpu_percent: 0.0,
                    readable: true,
                },
            )
        })
        .collect();
        assert_eq!(group_root(4, &rows), 2);
        assert_eq!(group_root(5, &rows), 5);
    }

    #[test]
    fn current_process_memory_is_readable() {
        let snapshot = Sampler::default().sample();
        let own_pid = std::process::id();
        let own = snapshot
            .groups
            .iter()
            .flat_map(|group| &group.processes)
            .find(|process| process.pid == own_pid)
            .expect("current process should appear in process snapshot");
        assert!(own.readable && own.private_bytes > 0);
    }
}
