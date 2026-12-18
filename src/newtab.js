(() => {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;


  const heroSearchForm = document.getElementById("hero-search-form");
  const heroSearchInput = document.getElementById("hero-search-input");
  const engineSelect = document.getElementById("engine-select");

  const chipBookmarks = document.getElementById("chip-bookmarks");
  const chipHistory = document.getElementById("chip-history");
  const themeSelect = document.getElementById("theme-select");

  const sectionRecent = document.getElementById("section-recent");
  const sectionBookmarks = document.getElementById("section-bookmarks");

  const quickLinksGrid = document.getElementById("quick-links-grid");
  const recentGrid = document.getElementById("recent-grid");
  const btnViewAllHistory = document.getElementById("btn-view-all-history");
  const bookmarksGrid = document.getElementById("bookmarks-grid");
  const bookmarksCountEl = document.getElementById("bookmarks-count");

  const shortcutModal = document.getElementById("shortcut-modal");
  const modalTitle = document.getElementById("modal-title");
  const shortcutForm = document.getElementById("shortcut-form");
  const shortcutNameEl = document.getElementById("shortcut-name");
  const shortcutUrlEl = document.getElementById("shortcut-url");
  const modalErrorEl = document.getElementById("modal-error");
  const btnModalCancel = document.getElementById("btn-modal-cancel");

  let currentState = {
    bookmarks: [],
    quick_links: [],
    show_bookmarks_bar: true,
    theme: "horizon",
    default_search_engine: "google",
  };
  let editingQuickLinkId = null;
  let activeFilter = "history";

  function normalizeTheme(theme) {
    if (theme === "obsidian") return "obsidian";
    if (theme === "midnight") return "midnight";
    if (theme === "espresso") return "espresso";
    return "horizon";
  }

  function hostnameLabel(url) {
    try {
      return new URL(url).hostname.replace(/^www\./, "");
    } catch {
      return url;
    }
  }

  function relativeTime(ms) {
    if (!ms) return "Recently";
    const diffSec = Math.max(0, Math.floor((Date.now() - ms) / 1000));
    if (diffSec < 60) return "Just now";
    const mins = Math.floor(diffSec / 60);
    if (mins < 60) return `${mins}m ago`;
    const hrs = Math.floor(mins / 60);
    if (hrs < 24) return `${hrs}h ago`;
    return `${Math.floor(hrs / 24)}d ago`;
  }

  function openModal(item = null) {
    editingQuickLinkId = item ? item.id : null;
    modalTitle.textContent = item ? "Edit favorite" : "Add favorite";
    shortcutNameEl.value = item ? item.title : "";
    shortcutUrlEl.value = item ? item.url : "";
    modalErrorEl.hidden = true;
    shortcutModal.showModal();
  }

  function buildFavIconBox(favicon, title) {
    const iconWrap = document.createElement("span");
    iconWrap.className = "fav-icon-wrap";
    if (favicon) {
      const img = document.createElement("img");
      img.className = "fav-favicon";
      img.src = favicon;
      img.alt = "";
      img.onerror = () => {
        iconWrap.textContent = "";
        const mono = document.createElement("span");
        mono.className = "fav-mono";
        mono.textContent = (title || "?").trim().charAt(0).toUpperCase() || "?";
        iconWrap.appendChild(mono);
      };
      iconWrap.appendChild(img);
    } else {
      const mono = document.createElement("span");
      mono.className = "fav-mono";
      mono.textContent = (title || "?").trim().charAt(0).toUpperCase() || "?";
      iconWrap.appendChild(mono);
    }
    return iconWrap;
  }

  function renderQuickLinks(links) {
    quickLinksGrid.textContent = "";

    for (const item of links || []) {
      const card = document.createElement("div");
      card.className = "fav-card";
      card.title = `${item.title}\n${item.url}`;

      const actions = document.createElement("div");
      actions.className = "fav-actions";

      const editBtn = document.createElement("button");
      editBtn.className = "fav-mini-btn";
      editBtn.type = "button";
      editBtn.title = `Edit ${item.title}`;
      editBtn.setAttribute("aria-label", editBtn.title);
      editBtn.textContent = "✎";
      editBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        openModal(item);
      });

      const delBtn = document.createElement("button");
      delBtn.className = "fav-mini-btn";
      delBtn.type = "button";
      delBtn.title = `Remove ${item.title}`;
      delBtn.setAttribute("aria-label", delBtn.title);
      delBtn.textContent = "×";
      delBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        invoke("remove_quick_link", { id: item.id })
          .then((next) => applyState(next))
          .catch(() => {});
      });

      actions.append(editBtn, delBtn);
      card.appendChild(actions);

      const link = document.createElement("button");
      link.type = "button";
      link.className = "fav-link";
      link.appendChild(buildFavIconBox(item.favicon, item.title));
      const label = document.createElement("span");
      label.className = "fav-title";
      label.textContent = item.title || hostnameLabel(item.url);
      link.appendChild(label);

      link.addEventListener("click", () => {
        invoke("navigate", { input: item.url }).catch(() => {});
      });
      card.prepend(link);
      quickLinksGrid.appendChild(card);
    }

    const addCard = document.createElement("button");
    addCard.type = "button";
    addCard.className = "fav-card is-add-card";
    addCard.title = "Add favorite shortcut";
    const plus = document.createElement("span");
    plus.className = "fav-add-plus";
    plus.textContent = "+";
    const addLabel = document.createElement("span");
    addLabel.className = "fav-title";
    addLabel.textContent = "Add favorite";
    addCard.append(plus, addLabel);
    addCard.addEventListener("click", () => openModal(null));
    quickLinksGrid.appendChild(addCard);
  }

  function renderBookmarks(bookmarks) {
    bookmarksGrid.textContent = "";
    const list = bookmarks || [];
    bookmarksCountEl.textContent = list.length ? String(list.length) : "";

    if (list.length === 0) {
      const empty = document.createElement("div");
      empty.className = "empty-wide-card";
      empty.textContent =
        "No saved bookmarks yet — click ☆ in the address bar or press Ctrl+D on any website.";
      bookmarksGrid.appendChild(empty);
      return;
    }

    for (const bm of list) {
      const card = document.createElement("div");
      card.className = "fav-card";
      card.title = `${bm.title}\n${bm.url}`;

      const actions = document.createElement("div");
      actions.className = "fav-actions";
      const delBtn = document.createElement("button");
      delBtn.className = "fav-mini-btn";
      delBtn.type = "button";
      delBtn.title = `Remove bookmark ${bm.title}`;
      delBtn.setAttribute("aria-label", delBtn.title);
      delBtn.textContent = "×";
      delBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        invoke("remove_bookmark", { url: bm.url })
          .then((next) => applyState(next))
          .catch(() => {});
      });
      actions.appendChild(delBtn);
      card.appendChild(actions);

      const link = document.createElement("button");
      link.type = "button";
      link.className = "fav-link";
      link.appendChild(buildFavIconBox(bm.favicon, bm.title));
      const label = document.createElement("span");
      label.className = "fav-title";
      label.textContent = bm.title || hostnameLabel(bm.url);
      link.appendChild(label);

      link.addEventListener("click", () => {
        invoke("navigate", { input: bm.url }).catch(() => {});
      });
      card.prepend(link);
      bookmarksGrid.appendChild(card);
    }
  }

  function renderRecentHistory(entries) {
    recentGrid.textContent = "";
    const seen = new Set();
    const list = [];
    for (const entry of entries || []) {
      if (seen.has(entry.url)) continue;
      seen.add(entry.url);
      list.push(entry);
      if (list.length === 6) break;
    }
    if (list.length === 0) {
      const empty = document.createElement("div");
      empty.className = "empty-wide-card";
      empty.textContent = "Your recent web visits will appear here.";
      recentGrid.appendChild(empty);
      return;
    }

    for (const entry of list) {
      const card = document.createElement("button");
      card.type = "button";
      card.className = "recent-card";
      card.title = `${entry.title}\n${entry.url}`;

      let originFav = null;
      try {
        originFav = `${new URL(entry.url).origin}/favicon.ico`;
      } catch {
        originFav = null;
      }
      card.appendChild(buildFavIconBox(originFav, entry.title));

      const meta = document.createElement("div");
      meta.className = "recent-card-meta";
      const t = document.createElement("span");
      t.className = "recent-card-title";
      t.dir = "auto";
      const title = entry.title?.trim();
      t.textContent = title && title !== entry.url ? title : hostnameLabel(entry.url);
      const sub = document.createElement("span");
      sub.className = "recent-card-sub";
      sub.textContent = `${hostnameLabel(entry.url)} • ${relativeTime(entry.visited_at_ms)}`;
      meta.append(t, sub);

      card.appendChild(meta);
      card.addEventListener("click", () => {
        invoke("navigate", { input: entry.url }).catch(() => {});
      });
      recentGrid.appendChild(card);
    }
  }

  function applyFilter(next) {
    activeFilter = next;
    chipBookmarks.setAttribute("aria-pressed", String(next === "bookmarks"));
    chipHistory.setAttribute("aria-pressed", String(next === "history"));
    sectionRecent.hidden = next !== "history";
    sectionBookmarks.hidden = next !== "bookmarks";
  }

  function applyState(payload) {
    if (!payload) return;
    currentState = payload;
    const theme = normalizeTheme(payload.theme);
    document.documentElement.setAttribute("data-theme", theme);
    document.body.setAttribute("data-theme", theme);

    themeSelect.value = theme;

    if (engineSelect && payload.default_search_engine) {
      engineSelect.value = payload.default_search_engine;
    }

    renderQuickLinks(payload.quick_links);
    renderBookmarks(payload.bookmarks);
  }

  async function refreshRecentHistory() {
    try {
      renderRecentHistory(await invoke("get_history"));
    } catch {
      // Ignore if backend state is busy
    }
  }

  heroSearchForm.addEventListener("submit", (event) => {
    event.preventDefault();
    const query = heroSearchInput.value.trim();
    if (!query) return;
    invoke("navigate", { input: query }).catch(() => {});
  });

  engineSelect.addEventListener("change", () => {
    invoke("set_search_engine", { engine: engineSelect.value })
      .then((next) => applyState(next))
      .catch(() => {});
  });

  themeSelect.addEventListener("change", () => {
    invoke("set_browser_theme", { theme: themeSelect.value })
      .then(applyState)
      .catch(() => { themeSelect.value = normalizeTheme(currentState.theme); });
  });

  chipBookmarks.addEventListener("click", () => applyFilter("bookmarks"));
  chipHistory.addEventListener("click", () => {
    applyFilter("history");
    refreshRecentHistory();
  });

  btnViewAllHistory.addEventListener("click", () => invoke("open_history").catch(() => {}));

  btnModalCancel.addEventListener("click", () => shortcutModal.close());
  shortcutModal.addEventListener("click", (event) => {
    if (event.target !== shortcutModal) return;
    const { left, right, top, bottom } = shortcutModal.getBoundingClientRect();
    if (event.clientX < left || event.clientX > right || event.clientY < top || event.clientY > bottom) {
      shortcutModal.close();
    }
  });

  shortcutForm.addEventListener("submit", async (event) => {
    event.preventDefault();
    const title = shortcutNameEl.value.trim();
    const url = shortcutUrlEl.value.trim();
    modalErrorEl.hidden = true;

    try {
      const next = editingQuickLinkId
        ? await invoke("update_quick_link", { id: editingQuickLinkId, title, url })
        : await invoke("add_quick_link", { title, url });
      shortcutModal.close();
      applyState(next);
    } catch (err) {
      modalErrorEl.textContent = String(err);
      modalErrorEl.hidden = false;
    }
  });

  async function init() {
    applyFilter(activeFilter);

    await listen("bookmarks-changed", (event) => {
      applyState(event.payload);
    });
    await listen("history-changed", () => {
      refreshRecentHistory();
    });
    await listen("shell-state-changed", (event) => {
      if (event.payload && event.payload.theme) {
        currentState.theme = event.payload.theme;
        currentState.show_bookmarks_bar = event.payload.show_bookmarks_bar;
        applyState(currentState);
      }
    });

    try {
      const payload = await invoke("get_bookmarks_state");
      applyState(payload);
    } catch {
      // Ignore if state isn't ready yet
    }
    await refreshRecentHistory();
  }

  init();
})();
