(() => {
    const themeChoices = Array.from(document.querySelectorAll("[data-theme-choice]"));
    const systemTheme = window.matchMedia("(prefers-color-scheme: dark)");
    let theme = "system";
    try {
        const saved = localStorage.getItem("tranferit-theme");
        if (saved === "light" || saved === "dark") theme = saved;
    } catch { /* Theme remains available for this page. */ }

    function applyTheme() {
        document.documentElement.dataset.theme = theme === "system" ? (systemTheme.matches ? "dark" : "light") : theme;
        for (const button of themeChoices) {
            button.setAttribute("aria-pressed", String(button.dataset.themeChoice === theme));
        }
    }

    for (const button of themeChoices) {
        button.addEventListener("click", () => {
            theme = button.dataset.themeChoice;
            try { localStorage.setItem("tranferit-theme", theme); } catch { /* Keep the current theme. */ }
            applyTheme();
        });
    }
    systemTheme.addEventListener("change", applyTheme);
    applyTheme();


    const form = document.querySelector(".search");
    if (!form) return;
    const input = document.querySelector("#library-query");
    const results = document.querySelector("#library-results");
    const status = document.querySelector("#search-status");
    const views = document.querySelector(".views");
    const folderPanel = document.querySelector("#folder-panel");
    const filePanel = document.querySelector("#file-panel");
    const overview = document.querySelector("#folder-overview");
    const closeSelection = document.querySelector("#clear-selection");
    const download = document.querySelector("#selected-download");
    const open = document.querySelector("#selected-open");
    const selectedShare = document.querySelector("#selected-share");
    const fileShareResult = document.querySelector("#file-share-result");
    const fileShareUrl = document.querySelector("#file-share-url");
    const fileShareCopy = document.querySelector("#file-share-copy");
    const fileShareStatus = document.querySelector("#file-share-status");
    const folderShare = document.querySelector("#folder-share");
    const toolbarShare = document.querySelector("#toolbar-share");
    const folderShareResult = document.querySelector("#folder-share-result");
    const folderShareUrl = document.querySelector("#folder-share-url");
    const folderShareCopy = document.querySelector("#folder-share-copy");
    const folderShareStatus = document.querySelector("#folder-share-status");
    const wide = window.matchMedia("(min-width: 900px)");
    const fields = Object.fromEntries(["name", "kind", "size", "created", "modified"]
        .map(field => [field, document.querySelector(`#selected-${field}`)]));
    let timer;
    let request;
    let selected;

    function clearSelection(returnFocus = false) {
        if (!selected) return;
        selected.removeAttribute("aria-current");
        if (fileShareResult) fileShareResult.hidden = true;
        if (fileShareStatus) { fileShareStatus.hidden = true; fileShareStatus.textContent = ""; }
        filePanel.hidden = true;
        folderPanel.hidden = false;
        if (returnFocus) selected.focus();
        selected = undefined;
    }

    results.addEventListener("click", event => {
        const file = event.target.closest("a[data-file]");
        if (!file || !wide.matches || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
        event.preventDefault();
        if (selected === file) {
            clearSelection();
            return;
        }
        clearSelection();
        selected = file;
        file.setAttribute("aria-current", "true");
        fields.name.textContent = file.dataset.file;
        for (const field of ["kind", "size", "created", "modified"]) fields[field].textContent = file.dataset[field];
        const url = new URL(file.href);
        url.searchParams.set("download", "1");
        download.href = url.href;
        open.href = file.href;
        open.hidden = file.dataset.kind !== "PDF";
        folderPanel.hidden = true;
        filePanel.hidden = false;
    });
    closeSelection.addEventListener("click", () => clearSelection(true));

    async function createShareLink(targetPath, resultBox, urlInput, statusEl, trigger) {
        if (!targetPath || !resultBox || !urlInput || !statusEl) return;
        if (trigger) trigger.disabled = true;
        statusEl.hidden = false;
        statusEl.textContent = "Đang tạo liên kết…";
        try {
            const response = await fetch("/.tranferit-share-link/", {
                method: "POST",
                headers: { "Content-Type": "application/json" },
                body: JSON.stringify({ path: targetPath })
            });
            if (!response.ok) throw new Error("Unable to create share link");
            const data = await response.json();
            urlInput.value = data.url;
            resultBox.hidden = false;
            statusEl.hidden = true;
            statusEl.textContent = "";
        } catch {
            statusEl.hidden = false;
            statusEl.textContent = "Không tạo được liên kết chia sẻ.";
        } finally {
            if (trigger) trigger.disabled = false;
        }
    }

    async function copyShareUrl(urlInput, statusEl) {
        if (!urlInput || !urlInput.value) return;
        try {
            if (navigator.clipboard?.writeText) {
                await navigator.clipboard.writeText(urlInput.value);
            } else {
                urlInput.select();
                document.execCommand("copy");
            }
            if (statusEl) {
                statusEl.hidden = false;
                statusEl.textContent = "Đã sao chép liên kết.";
            }
        } catch {
            urlInput.select();
            if (statusEl) {
                statusEl.hidden = false;
                statusEl.textContent = "Hãy sao chép thủ công liên kết ở trên.";
            }
        }
    }

    folderShare?.addEventListener("click", () => {
        createShareLink(folderShare.dataset.sharePath, folderShareResult, folderShareUrl, folderShareStatus, folderShare);
    });
    toolbarShare?.addEventListener("click", () => {
        createShareLink(toolbarShare.dataset.sharePath, folderShareResult, folderShareUrl, folderShareStatus, toolbarShare);
    });
    selectedShare?.addEventListener("click", () => {
        if (!selected) return;
        const targetPath = new URL(selected.href).pathname;
        createShareLink(targetPath, fileShareResult, fileShareUrl, fileShareStatus, selectedShare);
    });
    folderShareCopy?.addEventListener("click", () => copyShareUrl(folderShareUrl, folderShareStatus));
    fileShareCopy?.addEventListener("click", () => copyShareUrl(fileShareUrl, fileShareStatus));

    document.addEventListener("keydown", event => {
        if (event.key === "Escape" && selected) {
            event.preventDefault();
            clearSelection(true);
        }
    });
    wide.addEventListener("change", () => { if (!wide.matches) clearSelection(); });

    async function search(quiet = false) {
        const active = new AbortController();
        request = active;
        const url = new URL(form.action);
        const query = input.value.trim();
        const view = form.elements.namedItem("view");
        if (view) url.searchParams.set("view", view.value);
        if (query) url.searchParams.set("q", query);
        if (!quiet) status.textContent = query ? "Đang tìm…" : "Đang tải thư mục…";
        try {
            const response = await fetch(url, { signal: active.signal });
            if (!response.ok) throw new Error("Unable to search");
            const page = new DOMParser().parseFromString(await response.text(), "text/html");
            const next = page.querySelector("#library-results");
            const nextStatus = page.querySelector("#search-status");
            const nextViews = page.querySelector(".views");
            const nextOverview = page.querySelector("#folder-overview");
            if (!next || !nextStatus || !nextViews || !nextOverview) throw new Error("Missing results");
            if (active.signal.aborted) return;
            clearSelection();
            results.replaceChildren(...next.childNodes);
            views.replaceChildren(...nextViews.childNodes);
            overview.replaceChildren(...nextOverview.childNodes);
            status.textContent = nextStatus.textContent;
            history.replaceState(null, "", url);
            if (nextStatus.hasAttribute("data-index-pending")) timer = setTimeout(() => search(true), 1500);
        } catch (error) {
            if (!active.signal.aborted) status.textContent = "Không tải được kết quả. Hãy thử lại.";
        }
    }

    function schedule(delay) {
        clearTimeout(timer);
        request?.abort();
        timer = setTimeout(search, delay);
    }

    form.addEventListener("submit", event => {
        event.preventDefault();
        schedule(0);
    });
    input.addEventListener("input", event => {
        if (!event.isComposing) schedule(180);
    });
    input.addEventListener("compositionend", () => schedule(180));
    if (status.hasAttribute("data-index-pending")) timer = setTimeout(() => search(true), 1500);
})();
