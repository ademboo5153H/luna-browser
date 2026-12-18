(() => {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;
  const appWindow = window.__TAURI__.window.getCurrentWindow();

  const btnBack = document.getElementById("btn-back");
  const btnForward = document.getElementById("btn-forward");
  const btnReload = document.getElementById("btn-reload");
  const btnHome = document.getElementById("btn-home");
  const btnNewTab = document.getElementById("btn-new-tab");
  const btnWindowMinimize = document.getElementById("btn-window-minimize");
  const btnWindowMaximize = document.getElementById("btn-window-maximize");
  const btnWindowClose = document.getElementById("btn-window-close");
  const tabbarRow = document.querySelector(".tabbar-row");
  const btnZoom = document.getElementById("btn-zoom");
  const btnShield = document.getElementById("btn-shield");
  const shieldCountEl = document.getElementById("shield-count");
  const omniboxSecurity = document.getElementById("omnibox-security");
  const btnHistory = document.getElementById("btn-history");
  const btnBookmarkStar = document.getElementById("btn-bookmark-star");
  const btnBookmarksToggle = document.getElementById("btn-bookmarks-toggle");
  const btnDownloads = document.getElementById("btn-downloads");
  const btnSettings = document.getElementById("btn-settings");
  const tabStrip = document.getElementById("tab-strip");
  const omniboxForm = document.getElementById("omnibox-form");
  const omnibox = document.getElementById("omnibox");
  const statusPill = document.getElementById("status-pill");

  const bookmarksBar = document.getElementById("bookmarks-bar");
  const bookmarkEditorBar = document.getElementById("bookmark-editor-bar");
  const bookmarkEditorForm = document.getElementById("bookmark-editor-form");
  const bmTitleInput = document.getElementById("bm-title-input");
  const bmPinHome = document.getElementById("bm-pin-home");
  const btnBmRemove = document.getElementById("btn-bm-remove");
  const btnBmClose = document.getElementById("btn-bm-close");

  const findbar = document.getElementById("findbar");
  const findForm = document.getElementById("find-form");
  const findInput = document.getElementById("find-input");
  const btnFindPrev = document.getElementById("btn-find-prev");
  const btnFindClose = document.getElementById("btn-find-close");

  const permissionBar = document.getElementById("permission-bar");
  const permissionText = document.getElementById("permission-text");
  const btnPermAllow = document.getElementById("btn-perm-allow");
  const btnPermDeny = document.getElementById("btn-perm-deny");
  const btnPermClose = document.getElementById("btn-perm-close");

  const downloadsDrawer = document.getElementById("downloads-drawer");
  const downloadsList = document.getElementById("downloads-list");
  const btnDownloadsClear = document.getElementById("btn-downloads-clear");
  const btnDownloadsClose = document.getElementById("btn-downloads-close");

  let statusTimer = null;
  let currentPermissionRequestId = null;
  let currentActiveTab = null;
  let draggedTabId = null;
  let lastShieldRefreshAt = 0;
  let bookmarksState = {
    bookmarks: [],
    quick_links: [],
    show_bookmarks_bar: true,
    theme: "horizon",
  };

  function showStatus(message) {
    statusPill.textContent = message;
    statusPill.hidden = false;
    if (statusTimer) {
      clearTimeout(statusTimer);
    }
    statusTimer = setTimeout(() => {
      statusPill.hidden = true;
    }, 2200);
  }

  async function updateMaximizeButton() {
    try {
      const maximized = await appWindow.isMaximized();
      btnWindowMaximize.classList.toggle("is-maximized", maximized);
      const label = maximized ? "Restore" : "Maximize";
      btnWindowMaximize.title = label;
      btnWindowMaximize.setAttribute("aria-label", label);
    } catch (err) {
      showStatus(String(err));
    }
  }

  function normalizeTheme(theme) {
    if (theme === "obsidian") return "obsidian";
    if (theme === "midnight") return "midnight";
    if (theme === "espresso") return "espresso";
    return "horizon";
  }

  function applyTheme(theme) {
    const resolved = normalizeTheme(theme);
    document.documentElement.setAttribute("data-theme", resolved);
    document.body.setAttribute("data-theme", resolved);
  }

  function createSvgIcon(paths, strokeColor = "currentColor") {
    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    svg.setAttribute("viewBox", "0 0 16 16");
    svg.setAttribute("width", "13");
    svg.setAttribute("height", "13");
    svg.setAttribute("fill", "none");
    svg.setAttribute("stroke", strokeColor);
    svg.setAttribute("stroke-width", "1.6");
    svg.setAttribute("stroke-linecap", "round");
    svg.setAttribute("stroke-linejoin", "round");
    for (const d of paths) {
      const p = document.createElementNS("http://www.w3.org/2000/svg", "path");
      p.setAttribute("d", d);
      svg.appendChild(p);
    }
    return svg;
  }

  function updateOmniboxSecurity(url) {
    if (!omniboxSecurity) return;
    omniboxSecurity.textContent = "";
    omniboxSecurity.classList.remove("is-https", "is-http", "is-internal");
    if (typeof url === "string" && url.startsWith("https://")) {
      omniboxSecurity.classList.add("is-https");
      omniboxSecurity.title = "Secure HTTPS connection";
      omniboxSecurity.appendChild(
        createSvgIcon([
          "M4.5 7.2V5.5a3.5 3.5 0 0 1 7 0v1.7",
          "M3.5 7.2h9a1 1 0 0 1 1 1v4.6a1 1 0 0 1-1 1h-9a1 1 0 0 1-1-1V8.2a1 1 0 0 1 1-1z",
        ])
      );
    } else if (typeof url === "string" && url.startsWith("http://")) {
      omniboxSecurity.classList.add("is-http");
      omniboxSecurity.title = "Not encrypted (HTTP)";
      omniboxSecurity.appendChild(
        createSvgIcon([
          "M8 2.4L2.2 13h11.6L8 2.4z",
          "M8 6.4v3.1",
          "M8 11.4h.01",
        ])
      );
    } else if (typeof url === "string" && url.startsWith("luna://")) {
      omniboxSecurity.classList.add("is-internal");
      omniboxSecurity.title = "Luna internal page";
      omniboxSecurity.appendChild(
        createSvgIcon([
          "M8 2.2L3.2 4.1v3.7c0 3 2 5.3 4.8 6.1 2.8-.8 4.8-3.1 4.8-6.1V4.1L8 2.2z",
        ])
      );
    } else {
      omniboxSecurity.title = "Search or web address";
      omniboxSecurity.appendChild(
        createSvgIcon(["M7 2.7a4.3 4.3 0 1 0 0 8.6 4.3 4.3 0 0 0 0-8.6z", "M10.4 10.4L13.5 13.5"])
      );
    }
  }

  async function refreshShieldStats(force = false) {
    if (!btnShield || !shieldCountEl) return;
    const now = Date.now();
    if (!force && now - lastShieldRefreshAt < 2500) return;
    lastShieldRefreshAt = now;
    try {
      const payload = await invoke("get_settings_state");
      if (payload && payload.adblock) {
        const count = Number(payload.adblock.blocked_count || 0);
        shieldCountEl.textContent = String(count);
        btnShield.classList.toggle("is-off", !payload.adblock.enabled);
        btnShield.title = payload.adblock.enabled
          ? `Ad & Tracker Blocker On • ${count} blocked this session (Click for Settings)`
          : "Ad & Tracker Blocker Off (Click for Settings)";
      }
    } catch {
      // Ignore transient errors
    }
  }

  function isHttpUrl(url) {
    return typeof url === "string" && (url.startsWith("http://") || url.startsWith("https://"));
  }

  function findBookmarkForUrl(url) {
    if (!url) return null;
    const clean = url.trim();
    return bookmarksState.bookmarks.find((b) => b.url === clean || b.url.replace(/\/$/, "") === clean.replace(/\/$/, "")) || null;
  }

  function findQuickLinkForUrl(url) {
    if (!url) return null;
    const clean = url.trim();
    return bookmarksState.quick_links.find((q) => q.url === clean || q.url.replace(/\/$/, "") === clean.replace(/\/$/, "")) || null;
  }

  function updateBookmarkStar() {
    const activeUrl = currentActiveTab?.url || "";
    const bookmarked = Boolean(findBookmarkForUrl(activeUrl));
    btnBookmarkStar.classList.toggle("is-bookmarked", bookmarked);
    btnBookmarkStar.title = bookmarked
      ? "Edit or remove bookmark (Ctrl+D)"
      : "Bookmark this website (Ctrl+D)";
  }

  function renderBookmarksBar() {
    bookmarksBar.hidden = !bookmarksState.show_bookmarks_bar;
    btnBookmarksToggle.classList.toggle("is-active-tool", Boolean(bookmarksState.show_bookmarks_bar));
    bookmarksBar.textContent = "";

    if (!bookmarksState.show_bookmarks_bar) {
      return;
    }

    if (!bookmarksState.bookmarks || bookmarksState.bookmarks.length === 0) {
      const hint = document.createElement("span");
      hint.className = "bm-empty-hint";
      hint.textContent = "Bookmarks Bar — click ☆ in the address bar or Ctrl+D to pin any site";
      bookmarksBar.appendChild(hint);
      return;
    }

    for (const bm of bookmarksState.bookmarks) {
      const pill = document.createElement("div");
      pill.className = "bm-pill";
      pill.title = `${bm.title}\n${bm.url}`;

      if (bm.favicon) {
        const img = document.createElement("img");
        img.className = "bm-favicon";
        img.src = bm.favicon;
        img.alt = "";
        img.onerror = () => img.remove();
        pill.appendChild(img);
      }

      const title = document.createElement("span");
      title.className = "bm-title";
      title.textContent = bm.title || bm.url;
      pill.appendChild(title);

      const rmBtn = document.createElement("button");
      rmBtn.className = "bm-remove";
      rmBtn.type = "button";
      rmBtn.title = `Remove ${bm.title}`;
      rmBtn.setAttribute("aria-label", `Remove ${bm.title}`);
      rmBtn.textContent = "×";
      rmBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        invoke("remove_bookmark", { url: bm.url })
          .then((next) => applyBookmarksState(next))
          .catch((err) => showStatus(String(err)));
      });
      pill.appendChild(rmBtn);

      pill.addEventListener("click", () => {
        invoke("navigate", { input: bm.url }).catch((err) => showStatus(String(err)));
      });

      bookmarksBar.appendChild(pill);
    }
  }

  function applyBookmarksState(payload) {
    if (!payload) return;
    bookmarksState = payload;
    applyTheme(payload.theme);
    renderBookmarksBar();
    updateBookmarkStar();
  }

  function renderTabs(tabs, activeTabId) {
    tabStrip.textContent = "";
    tabs.forEach((tab, index) => {
      const isActive = tab.id === activeTabId;
      const tabEl = document.createElement("div");
      tabEl.className = "tab";
      tabEl.setAttribute("role", "tab");
      tabEl.setAttribute("aria-selected", String(isActive));
      tabEl.draggable = true;

      tabEl.addEventListener("dragstart", (e) => {
        draggedTabId = tab.id;
        if (e.dataTransfer) {
          e.dataTransfer.effectAllowed = "move";
          e.dataTransfer.setData("text/plain", String(tab.id));
        }
      });

      tabEl.addEventListener("dragover", (e) => {
        if (draggedTabId === null || draggedTabId === tab.id) return;
        e.preventDefault();
        tabEl.classList.add("is-drag-over");
      });

      tabEl.addEventListener("dragleave", () => {
        tabEl.classList.remove("is-drag-over");
      });

      tabEl.addEventListener("drop", (e) => {
        e.preventDefault();
        tabEl.classList.remove("is-drag-over");
        if (draggedTabId === null || draggedTabId === tab.id) return;
        const movingId = draggedTabId;
        draggedTabId = null;
        invoke("reorder_tab_to", { tabId: movingId, toIndex: index }).catch((err) =>
          showStatus(String(err))
        );
      });

      tabEl.addEventListener("dragend", () => {
        draggedTabId = null;
        tabEl.classList.remove("is-drag-over");
      });

      if (isActive) {
        tabEl.classList.add("active");
      }
      if (tab.sleep_state === "soft_slept") {
        tabEl.classList.add("is-soft-slept");
      } else if (tab.sleep_state === "hard_unloaded") {
        tabEl.classList.add("is-hard-unloaded");
      }

      const sleepHint =
        tab.sleep_state === "soft_slept"
          ? " (Sleeping)"
          : tab.sleep_state === "hard_unloaded"
          ? " (Unloaded — click to reload)"
          : "";
      tabEl.title = `${tab.title || "New Tab"}${sleepHint}`;

      const indicator = document.createElement("span");
      indicator.className = "tab-indicator";
      if (tab.favicon && tab.sleep_state === "active") {
        const img = document.createElement("img");
        img.className = "tab-favicon";
        img.src = tab.favicon;
        img.alt = "";
        img.onerror = () => {
          indicator.textContent = "";
          const dot = document.createElement("span");
          dot.className = "tab-dot";
          indicator.appendChild(dot);
        };
        indicator.appendChild(img);
      } else {
        const dot = document.createElement("span");
        dot.className = "tab-dot";
        indicator.appendChild(dot);
      }

      const titleSpan = document.createElement("span");
      titleSpan.className = "tab-title";
      titleSpan.textContent = tab.title || "New Tab";

      const closeBtn = document.createElement("button");
      closeBtn.className = "tab-close";
      closeBtn.type = "button";
      closeBtn.title = "Close Tab (Ctrl+W)";
      closeBtn.setAttribute("aria-label", `Close ${tab.title || "tab"}`);
      closeBtn.textContent = "×";
      closeBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        invoke("close_tab_by_id", { tabId: tab.id }).catch((err) => showStatus(String(err)));
      });

      tabEl.addEventListener("click", () => {
        invoke("switch_to_tab", { tabId: tab.id }).catch((err) => showStatus(String(err)));
      });

      tabEl.addEventListener("auxclick", (e) => {
        if (e.button === 1) {
          e.preventDefault();
          invoke("close_tab_by_id", { tabId: tab.id }).catch((err) => showStatus(String(err)));
        }
      });

      tabEl.appendChild(indicator);
      tabEl.appendChild(titleSpan);
      tabEl.appendChild(closeBtn);
      tabStrip.appendChild(tabEl);

      if (isActive) {
        tabEl.scrollIntoView({ block: "nearest", inline: "nearest" });
      }
    });
  }

  function applyShellState(state) {
    if (!state || !Array.isArray(state.tabs)) return;
    if (state.theme) {
      applyTheme(state.theme);
    }
    if (typeof state.show_bookmarks_bar === "boolean") {
      bookmarksState.show_bookmarks_bar = state.show_bookmarks_bar;
      renderBookmarksBar();
    }

    renderTabs(state.tabs, state.active_tab_id);

    const activeTab = state.tabs.find((t) => t.id === state.active_tab_id);
    currentActiveTab = activeTab || null;
    if (activeTab) {
      if (document.activeElement !== omnibox && typeof activeTab.url === "string") {
        omnibox.value = activeTab.url === "luna://newtab" ? "" : activeTab.url;
      }
      updateOmniboxSecurity(activeTab.url);
      btnReload.classList.toggle("is-loading", Boolean(activeTab.is_loading));
      if (!activeTab.is_loading) {
        refreshShieldStats(false);
      }
      const pct = Math.round((activeTab.zoom_factor || 1.0) * 100);
      if (pct !== 100) {
        btnZoom.textContent = `${pct}%`;
        btnZoom.hidden = false;
      } else {
        btnZoom.hidden = true;
      }
    }
    updateBookmarkStar();

    bookmarkEditorBar.hidden = !state.bookmark_editor_open;
    findbar.hidden = !state.find_open;

    const perm = state.active_permission;
    if (perm && typeof perm.request_id === "number") {
      currentPermissionRequestId = perm.request_id;
      permissionText.textContent = `${perm.origin} wants to use ${perm.permission_label}`;
      permissionBar.hidden = false;
    } else {
      currentPermissionRequestId = null;
      permissionBar.hidden = true;
    }
  }

  async function openBookmarkEditorForActiveTab() {
    if (!currentActiveTab || !isHttpUrl(currentActiveTab.url)) {
      showStatus("Navigate to a website first to bookmark it");
      return;
    }
    const existing = findBookmarkForUrl(currentActiveTab.url);
    const inQuickLinks = Boolean(findQuickLinkForUrl(currentActiveTab.url));

    if (!existing) {
      try {
        const next = await invoke("save_bookmark", {
          title: currentActiveTab.title || currentActiveTab.url,
          url: currentActiveTab.url,
          alsoAddQuickLink: inQuickLinks,
        });
        applyBookmarksState(next);
      } catch (err) {
        showStatus(String(err));
        return;
      }
    }

    bmTitleInput.value = (existing && existing.title) || currentActiveTab.title || currentActiveTab.url;
    bmPinHome.checked = inQuickLinks;
    bookmarkEditorBar.hidden = false;
    await invoke("set_bookmark_editor_open_state", { open: true }).catch(() => {});
    bmTitleInput.focus();
    bmTitleInput.select();
  }

  omniboxForm.addEventListener("submit", async (event) => {
    event.preventDefault();
    const input = omnibox.value.trim();
    if (!input) return;

    try {
      await invoke("navigate", { input });
      omnibox.blur();
    } catch (err) {
      showStatus(String(err));
    }
  });

  omnibox.addEventListener("focus", () => {
    omnibox.select();
  });

  btnBack.addEventListener("click", () => {
    invoke("go_back").catch((err) => showStatus(String(err)));
  });

  btnForward.addEventListener("click", () => {
    invoke("go_forward").catch((err) => showStatus(String(err)));
  });

  btnReload.addEventListener("click", () => {
    invoke("reload_active_tab").catch((err) => showStatus(String(err)));
  });

  btnHome.addEventListener("click", () => {
    invoke("navigate", { input: "luna://newtab" }).catch((err) => showStatus(String(err)));
  });

  btnNewTab.addEventListener("click", () => {
    invoke("new_tab", { url: "luna://newtab", focusOmniboxBar: true }).catch((err) =>
      showStatus(String(err))
    );
  });

  btnWindowMinimize.addEventListener("click", () => {
    appWindow.minimize().catch((err) => showStatus(String(err)));
  });
  btnWindowMaximize.addEventListener("click", () => {
    appWindow.toggleMaximize()
      .then(updateMaximizeButton)
      .catch((err) => showStatus(String(err)));
  });
  btnWindowClose.addEventListener("click", () => {
    appWindow.close().catch((err) => showStatus(String(err)));
  });
  tabbarRow.addEventListener("mousedown", (event) => {
    if (event.button !== 0 || event.target.closest(".tabs-wrapper, .window-controls, .status-pill")) return;
    if (event.detail === 2) {
      appWindow.toggleMaximize()
        .then(updateMaximizeButton)
        .catch((err) => showStatus(String(err)));
    } else {
      appWindow.startDragging().catch((err) => showStatus(String(err)));
    }
  });
  window.addEventListener("resize", updateMaximizeButton);

  btnZoom.addEventListener("click", () => {
    invoke("zoom_tab", { reset: true }).catch((err) => showStatus(String(err)));
  });

  btnBookmarkStar.addEventListener("click", () => {
    if (!bookmarkEditorBar.hidden) {
      invoke("set_bookmark_editor_open_state", { open: false }).catch(() => {});
    } else {
      openBookmarkEditorForActiveTab();
    }
  });

  btnBookmarksToggle.addEventListener("click", () => {
    invoke("toggle_bookmarks_bar")
      .then((next) => applyBookmarksState(next))
      .catch((err) => showStatus(String(err)));
  });

  bookmarkEditorForm.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (!currentActiveTab || !isHttpUrl(currentActiveTab.url)) return;
    try {
      const next = await invoke("save_bookmark", {
        title: bmTitleInput.value.trim() || currentActiveTab.title || currentActiveTab.url,
        url: currentActiveTab.url,
        alsoAddQuickLink: bmPinHome.checked,
      });
      applyBookmarksState(next);
      await invoke("set_bookmark_editor_open_state", { open: false });
      showStatus("Bookmark saved");
    } catch (err) {
      showStatus(String(err));
    }
  });

  btnBmRemove.addEventListener("click", async () => {
    if (!currentActiveTab) return;
    try {
      const next = await invoke("remove_bookmark", { url: currentActiveTab.url });
      applyBookmarksState(next);
      await invoke("set_bookmark_editor_open_state", { open: false });
      showStatus("Bookmark removed");
    } catch (err) {
      showStatus(String(err));
    }
  });

  btnBmClose.addEventListener("click", () => {
    invoke("set_bookmark_editor_open_state", { open: false }).catch(() => {});
  });

  function formatBytes(bytes) {
    if (!bytes || bytes <= 0) return "0 B";
    const units = ["B", "KB", "MB", "GB"];
    let val = bytes;
    let idx = 0;
    while (val >= 1024 && idx < units.length - 1) {
      val /= 1024;
      idx += 1;
    }
    return `${val.toFixed(idx === 0 ? 0 : 1)} ${units[idx]}`;
  }

  function applyDownloadsState(payload) {
    if (!payload) return;
    downloadsDrawer.hidden = !payload.drawer_open;
    const hasActive =
      Array.isArray(payload.items) &&
      payload.items.some((item) => item.status === "in_progress");
    btnDownloads.classList.toggle("has-active-downloads", hasActive);

    downloadsList.textContent = "";
    const items = payload.items || [];
    if (items.length === 0) {
      const empty = document.createElement("div");
      empty.className = "downloads-empty";
      empty.textContent = "No downloads yet.";
      downloadsList.appendChild(empty);
      return;
    }

    for (const item of items) {
      const card = document.createElement("div");
      card.className = "dl-item";

      const top = document.createElement("div");
      top.className = "dl-top";

      const nameEl = document.createElement("span");
      nameEl.className = "dl-name";
      nameEl.textContent = item.filename;
      nameEl.title = item.file_path;

      const modeEl = document.createElement("span");
      modeEl.className = "dl-mode";
      modeEl.textContent = item.mode_label || "Native";

      top.appendChild(nameEl);
      top.appendChild(modeEl);

      const track = document.createElement("div");
      track.className = "dl-progress-track";
      const fill = document.createElement("div");
      fill.className = "dl-progress-fill";

      if (item.status === "completed") {
        fill.classList.add("is-done");
        fill.style.width = "100%";
      } else if (item.status === "failed" || item.status === "cancelled") {
        fill.classList.add("is-error");
        fill.style.width = "100%";
      } else if (item.total_bytes > 0) {
        const pct = Math.min(100, Math.round((item.bytes_done / item.total_bytes) * 100));
        fill.style.width = `${pct}%`;
      } else {
        fill.classList.add("is-indeterminate");
      }
      track.appendChild(fill);

      const bottom = document.createElement("div");
      bottom.className = "dl-bottom";

      const metaEl = document.createElement("span");
      if (item.status === "in_progress") {
        const doneStr = formatBytes(item.bytes_done);
        const totalStr = item.total_bytes > 0 ? ` / ${formatBytes(item.total_bytes)}` : "";
        const speedStr = item.speed_bps > 0 ? ` • ${formatBytes(item.speed_bps)}/s` : "";
        metaEl.textContent = `${doneStr}${totalStr}${speedStr}`;
      } else if (item.status === "completed") {
        metaEl.textContent = `Completed • ${formatBytes(item.total_bytes || item.bytes_done)}`;
      } else if (item.status === "cancelled") {
        metaEl.textContent = "Cancelled";
      } else {
        metaEl.textContent = item.error ? `Failed: ${item.error}` : "Failed";
      }

      const actionBtn = document.createElement("button");
      actionBtn.className = "dl-btn";
      actionBtn.type = "button";
      if (item.status === "in_progress") {
        actionBtn.textContent = "Cancel";
        actionBtn.addEventListener("click", () => {
          invoke("cancel_download", { downloadId: item.id }).catch((err) => showStatus(String(err)));
        });
      } else if (item.status === "completed") {
        actionBtn.textContent = "Show";
        actionBtn.addEventListener("click", () => {
          invoke("reveal_download_in_folder", { filePath: item.file_path }).catch((err) =>
            showStatus(String(err))
          );
        });
      } else {
        actionBtn.hidden = true;
      }

      bottom.appendChild(metaEl);
      bottom.appendChild(actionBtn);

      card.appendChild(top);
      card.appendChild(track);
      card.appendChild(bottom);
      downloadsList.appendChild(card);
    }
  }

  btnDownloads.addEventListener("click", () => {
    invoke("toggle_downloads_drawer").catch((err) => showStatus(String(err)));
  });

  btnDownloadsClose.addEventListener("click", () => {
    invoke("set_downloads_drawer_open", { open: false }).catch((err) => showStatus(String(err)));
  });

  btnDownloadsClear.addEventListener("click", () => {
    invoke("clear_finished_downloads").catch((err) => showStatus(String(err)));
  });

  btnSettings.addEventListener("click", () => {
    invoke("open_settings").catch((err) => showStatus(String(err)));
  });

  if (btnShield) {
    btnShield.addEventListener("click", () => {
      invoke("open_settings").catch((err) => showStatus(String(err)));
    });
  }

  btnHistory.addEventListener("click", () => {
    invoke("open_history").catch((err) => showStatus(String(err)));
  });

  async function runFind(backwards) {
    const query = findInput.value;
    try {
      await invoke("find_in_page", { query, backwards });
    } catch (err) {
      showStatus(String(err));
    }
  }

  findForm.addEventListener("submit", (event) => {
    event.preventDefault();
    runFind(false);
  });

  findInput.addEventListener("input", () => {
    runFind(false);
  });

  findInput.addEventListener("keydown", (event) => {
    if (event.key === "Enter" && event.shiftKey) {
      event.preventDefault();
      runFind(true);
    } else if (event.key === "Escape") {
      event.preventDefault();
      invoke("set_find_open", { open: false });
    }
  });

  btnFindPrev.addEventListener("click", () => {
    runFind(true);
  });

  btnFindClose.addEventListener("click", () => {
    invoke("set_find_open", { open: false });
  });

  async function answerPermission(decision) {
    if (currentPermissionRequestId === null) return;
    const requestId = currentPermissionRequestId;
    try {
      await invoke("resolve_permission", { requestId, decision });
    } catch (err) {
      showStatus(String(err));
    }
  }

  btnPermAllow.addEventListener("click", () => answerPermission(true));
  btnPermDeny.addEventListener("click", () => answerPermission(false));
  btnPermClose.addEventListener("click", () => answerPermission(null));

  async function init() {
    updateMaximizeButton();
    await listen("shell-state-changed", (event) => {
      applyShellState(event.payload);
    });
    await listen("downloads-changed", (event) => {
      applyDownloadsState(event.payload);
    });
    await listen("bookmarks-changed", (event) => {
      applyBookmarksState(event.payload);
    });
    await listen("focus-omnibox", () => {
      omnibox.focus();
      omnibox.select();
    });
    await listen("focus-find", () => {
      findbar.hidden = false;
      findInput.focus();
      findInput.select();
    });
    await listen("shortcut-bookmark", () => {
      openBookmarkEditorForActiveTab();
    });
    try {
      const [initial, initialDownloads, initialBookmarks] = await Promise.all([
        invoke("get_shell_state"),
        invoke("get_downloads_state"),
        invoke("get_bookmarks_state"),
      ]);
      applyBookmarksState(initialBookmarks);
      applyShellState(initial);
      applyDownloadsState(initialDownloads);
      refreshShieldStats(true);
    } catch (err) {
      showStatus(String(err));
    }
  }

  init();
})();
