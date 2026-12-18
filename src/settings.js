(() => {
  const { invoke } = window.__TAURI__.core;

  document.querySelector(".settings-nav").addEventListener("click", (event) => {
    const button = event.target.closest("button[data-section]");
    if (!button) return;
    const section = document.getElementById(button.dataset.section);
    section.tabIndex = -1;
    section.focus({ preventScroll: true });
    section.scrollIntoView({ block: "start" });
  });

  const saveStatusEl = document.getElementById("save-status");
  const searchEngineEl = document.getElementById("default-search-engine");
  const downloadDirEl = document.getElementById("download-dir");
  const btnSaveDir = document.getElementById("btn-save-dir");
  const downloadThreadsEl = document.getElementById("download-threads");
  const softSleepEl = document.getElementById("soft-sleep-secs");
  const hardUnloadEl = document.getElementById("hard-unload-secs");
  const ultraSaverEl = document.getElementById("ultra-saver-enabled");
  const adblockEnabledEl = document.getElementById("adblock-enabled");
  const btnUpdateFilters = document.getElementById("btn-update-filters");
  const adblockListsEl = document.getElementById("adblock-lists");
  const adblockBlockedEl = document.getElementById("adblock-blocked");
  const adblockUpdatedEl = document.getElementById("adblock-updated");
  const startupBehaviorEl = document.getElementById("startup-behavior");
  const defaultBrowserStatusEl = document.getElementById("default-browser-status");
  const btnSetDefaultBrowser = document.getElementById("btn-set-default-browser");
  const permissionsSummaryEl = document.getElementById("permissions-summary");
  const btnResetPermissions = document.getElementById("btn-reset-permissions");
  const updateStatusEl = document.getElementById("update-status");
  const updateNotesEl = document.getElementById("update-notes");
  const btnCheckUpdates = document.getElementById("btn-check-updates");
  const btnInstallUpdate = document.getElementById("btn-install-update");
  let availableUpdateVersion = null;

  function setStatus(text, kind = "") {
    saveStatusEl.textContent = text;
    saveStatusEl.className = `save-status ${kind}`.trim();
  }

  function ensureSelectOption(selectEl, value, labelSuffix = "s (custom)") {
    const strVal = String(value);
    const exists = Array.from(selectEl.options).some((opt) => opt.value === strVal);
    if (!exists) {
      const opt = document.createElement("option");
      opt.value = strVal;
      opt.textContent = `${strVal}${labelSuffix}`;
      selectEl.appendChild(opt);
    }
    selectEl.value = strVal;
  }

  function renderAdblock(adblock) {
    adblockEnabledEl.checked = Boolean(adblock.enabled);
    adblockListsEl.textContent = String(adblock.lists_loaded ?? 0);
    adblockBlockedEl.textContent = String(adblock.blocked_count ?? 0);
    adblockUpdatedEl.textContent = adblock.last_updated || "Never";
  }

  function renderDefaultBrowser(isDefault) {
    defaultBrowserStatusEl.textContent = isDefault
      ? "Luna is your default browser."
      : "Luna is not your default browser yet.";
    btnSetDefaultBrowser.hidden = Boolean(isDefault);
  }

  function renderState(payload) {
    const { config, adblock } = payload;
    const theme =
      config.theme === "obsidian"
        ? "obsidian"
        : config.theme === "midnight"
        ? "midnight"
        : config.theme === "espresso"
        ? "espresso"
        : "horizon";
    document.documentElement.setAttribute("data-theme", theme);
    document.body.setAttribute("data-theme", theme);
    ensureSelectOption(searchEngineEl, config.default_search_engine || "google", "");
    downloadDirEl.value = config.download_dir || "";
    ensureSelectOption(downloadThreadsEl, config.download_threads ?? 4, "x");
    const ultraSaver = Boolean(config.ultra_saver_enabled);
    ultraSaverEl.checked = ultraSaver;
    softSleepEl.disabled = ultraSaver;
    hardUnloadEl.disabled = ultraSaver;
    ensureSelectOption(softSleepEl, config.soft_sleep_secs ?? 60, "s");
    ensureSelectOption(hardUnloadEl, config.hard_unload_secs ?? 600, "s");
    ensureSelectOption(startupBehaviorEl, config.startup_behavior || "new_tab", "");
    renderAdblock(adblock);
    renderDefaultBrowser(payload.is_default_browser);

    const origins = Object.keys(config.site_permissions || {});
    let ruleCount = 0;
    for (const origin of origins) {
      ruleCount += Object.keys(config.site_permissions[origin] || {}).length;
    }
    permissionsSummaryEl.textContent =
      ruleCount === 0
        ? "No saved site permission rules"
        : `${ruleCount} rule(s) across ${origins.length} site(s)`;
  }

  function collectInput() {
    return {
      default_search_engine: searchEngineEl.value,
      download_dir: downloadDirEl.value.trim(),
      download_threads: Number(downloadThreadsEl.value),
      soft_sleep_secs: Number(softSleepEl.value),
      hard_unload_secs: Number(hardUnloadEl.value),
      ultra_saver_enabled: ultraSaverEl.checked,
      adblock_enabled: adblockEnabledEl.checked,
      startup_behavior: startupBehaviorEl.value,
    };
  }

  async function saveAll() {
    setStatus("Saving...");
    try {
      const payload = await invoke("save_settings", { input: collectInput() });
      renderState(payload);
      setStatus("Saved", "saved");
    } catch (err) {
      setStatus(`Error: ${err}`, "error");
    }
  }

  async function loadInitial() {
    try {
      const payload = await invoke("get_settings_state");
      renderState(payload);
      setStatus("Loaded");
    } catch (err) {
      setStatus(`Failed to load: ${err}`, "error");
    }
  }

  searchEngineEl.addEventListener("change", saveAll);
  downloadThreadsEl.addEventListener("change", saveAll);
  softSleepEl.addEventListener("change", saveAll);
  hardUnloadEl.addEventListener("change", saveAll);
  ultraSaverEl.addEventListener("change", saveAll);
  adblockEnabledEl.addEventListener("change", saveAll);
  startupBehaviorEl.addEventListener("change", saveAll);

  btnSaveDir.addEventListener("click", saveAll);
  downloadDirEl.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      saveAll();
    }
  });

  btnUpdateFilters.addEventListener("click", async () => {
    btnUpdateFilters.disabled = true;
    btnUpdateFilters.textContent = "Updating...";
    setStatus("Downloading filter lists...");
    try {
      const status = await invoke("update_adblock_filters");
      renderAdblock(status);
      setStatus("Filter lists updated", "saved");
    } catch (err) {
      setStatus(`Filter update failed: ${err}`, "error");
    } finally {
      btnUpdateFilters.disabled = false;
      btnUpdateFilters.textContent = "Update Filter Lists";
    }
  });

  btnResetPermissions.addEventListener("click", async () => {
    btnResetPermissions.disabled = true;
    setStatus("Resetting permissions...");
    try {
      const payload = await invoke("reset_site_permissions");
      renderState(payload);
      setStatus("Permissions reset", "saved");
    } catch (err) {
      setStatus(`Reset failed: ${err}`, "error");
    } finally {
      btnResetPermissions.disabled = false;
    }
  });

  btnSetDefaultBrowser.addEventListener("click", async () => {
    btnSetDefaultBrowser.disabled = true;
    setStatus("Opening Windows Default apps...");
    try {
      const isDefault = await invoke("open_default_browser_settings");
      renderDefaultBrowser(isDefault);
      setStatus("Choose Luna -> Set default in Windows Settings", "saved");
    } catch (err) {
      setStatus(`Could not open Default apps: ${err}`, "error");
    } finally {
      btnSetDefaultBrowser.disabled = false;
    }
  });

  window.addEventListener("focus", () => {
    invoke("get_default_browser_status")
      .then((isDefault) => renderDefaultBrowser(isDefault))
      .catch(() => {});
  });

  btnCheckUpdates.addEventListener("click", async () => {
    btnCheckUpdates.disabled = true;
    btnInstallUpdate.hidden = true;
    availableUpdateVersion = null;
    updateNotesEl.hidden = true;
    updateStatusEl.textContent = "Checking for updates...";
    try {
      const result = await invoke("check_for_updates");
      if (result.available) {
        availableUpdateVersion = result.version;
        updateStatusEl.textContent = `Luna ${result.version} is available (installed: ${result.current_version}).`;
        if (result.notes) {
          updateNotesEl.textContent = result.notes;
          updateNotesEl.hidden = false;
        }
        btnInstallUpdate.hidden = false;
        btnInstallUpdate.textContent = `Install ${result.version}`;
      } else {
        updateStatusEl.textContent = `Luna ${result.current_version} is up to date.`;
      }
    } catch (err) {
      updateStatusEl.textContent = `Could not check for updates: ${err}`;
    } finally {
      btnCheckUpdates.disabled = false;
    }
  });

  btnInstallUpdate.addEventListener("click", async () => {
    if (!availableUpdateVersion) return;
    btnInstallUpdate.disabled = true;
    btnCheckUpdates.disabled = true;
    updateStatusEl.textContent = `Downloading Luna ${availableUpdateVersion}...`;
    try {
      await invoke("install_update", { expectedVersion: availableUpdateVersion });
      updateStatusEl.textContent = "Update installed. Restart Luna to finish.";
    } catch (err) {
      updateStatusEl.textContent = `Update failed: ${err}`;
    } finally {
      btnInstallUpdate.disabled = false;
      btnCheckUpdates.disabled = false;
    }
  });

  window.__TAURI__.event.listen("update-progress", ({ payload }) => {
    const { downloaded, total } = payload;
    if (total > 0) {
      updateStatusEl.textContent = `Downloading update: ${Math.min(100, Math.round(downloaded / total * 100))}%`;
    } else {
      updateStatusEl.textContent = `Downloading update: ${(downloaded / 1048576).toFixed(1)} MiB`;
    }
  });

  window.__TAURI__.event.listen("update-downloaded", () => {
    updateStatusEl.textContent = "Download verified. Installing update...";
  });

  loadInitial();
})();
