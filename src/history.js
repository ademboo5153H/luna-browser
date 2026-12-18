(() => {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;
  const search = document.getElementById("history-search");
  const list = document.getElementById("history-list");
  const count = document.getElementById("history-count");
  const status = document.getElementById("history-status");
  const clearButton = document.getElementById("clear-history");
  let entries = [];

  function showError(error) {
    status.textContent = String(error);
    status.hidden = false;
  }

  function render() {
    const query = search.value.trim().toLocaleLowerCase();
    const visible = entries.filter((entry) =>
      `${entry.title} ${entry.url}`.toLocaleLowerCase().includes(query)
    );
    count.textContent = `${visible.length} ${visible.length === 1 ? "visit" : "visits"}`;
    clearButton.disabled = entries.length === 0;
    list.textContent = "";

    if (visible.length === 0) {
      const empty = document.createElement("div");
      empty.className = "empty-state";
      empty.textContent = query ? "No visits match your search." : "No browsing history yet.";
      list.appendChild(empty);
      return;
    }

    let lastDay = "";
    for (const entry of visible) {
      const date = new Date(entry.visited_at_ms);
      const day = date.toLocaleDateString([], { weekday: "long", month: "long", day: "numeric", year: "numeric" });
      if (day !== lastDay) {
        const heading = document.createElement("h2");
        heading.className = "day-heading";
        heading.textContent = day;
        list.appendChild(heading);
        lastDay = day;
      }

      const row = document.createElement("div");
      row.className = "history-row";

      const time = document.createElement("time");
      time.className = "visit-time";
      time.dateTime = date.toISOString();
      time.textContent = date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

      const link = document.createElement("button");
      link.type = "button";
      link.className = "visit-link";
      link.title = entry.url;
      const title = document.createElement("span");
      title.className = "visit-title";
      title.dir = "auto";
      title.textContent = entry.title?.trim() || entry.url;
      const url = document.createElement("span");
      url.className = "visit-url";
      url.textContent = entry.url;
      url.hidden = title.textContent === entry.url;
      link.append(title, url);
      link.addEventListener("click", () => {
        invoke("navigate", { input: entry.url }).catch(showError);
      });

      const remove = document.createElement("button");
      remove.type = "button";
      remove.className = "remove-button";
      remove.textContent = "×";
      remove.title = "Remove visit";
      remove.setAttribute("aria-label", `Remove ${entry.title || entry.url} from history`);
      remove.addEventListener("click", async () => {
        try {
          entries = await invoke("remove_history_entry", { id: entry.id });
          render();
        } catch (error) {
          showError(error);
        }
      });

      row.append(time, link, remove);
      list.appendChild(row);
    }
  }

  async function refresh() {
    try {
      entries = await invoke("get_history");
      status.hidden = true;
      render();
    } catch (error) {
      showError(error);
    }
  }

  search.addEventListener("input", render);
  clearButton.addEventListener("click", async () => {
    if (!window.confirm("Clear saved visit entries? Website cookies and cached files will remain.")) return;
    try {
      entries = await invoke("clear_history");
      status.hidden = true;
      render();
    } catch (error) {
      showError(error);
    }
  });

  async function init() {
    await listen("history-changed", refresh);
    try {
      const state = await invoke("get_bookmarks_state");
      const theme =
        state.theme === "obsidian"
          ? "obsidian"
          : state.theme === "midnight"
          ? "midnight"
          : state.theme === "espresso"
          ? "espresso"
          : "horizon";
      document.documentElement.dataset.theme = theme;
      document.body.dataset.theme = theme;
    } catch (error) {
      showError(error);
    }
    await refresh();
  }

  init().catch(showError);
})();
