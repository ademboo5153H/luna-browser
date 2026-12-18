# Luna Monitor

A read-only Windows process monitor built with Rust and Win32. It shows system CPU and memory use, ranks application process groups by private working set, and opens any group to show its child processes. Luna Browser and its WebView2 children appear in one group.

The displayed **Private RAM** is the sum of each process's private working set. It excludes shared pages, so it is more meaningful to sum than total working sets. Processes that Windows does not let the app inspect show **Restricted** instead of a RAM value. A group with missing RAM values shows **≥** before its measured total. The footer counts these restricted processes. CPU is sampled over successive 2-second intervals.

The app has no End Task, RAM trimming, registry changes, network traffic, or startup registration. Closing the window exits it. Minimizing leaves it in the system tray; double-click the tray icon to reopen it.

Build with `cargo build --release` from this directory. The executable is `target/release/luna-monitor.exe`.
