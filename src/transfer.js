(() => {
    const byId = (id) => document.getElementById(id);
    const controls = [...document.querySelectorAll("[data-kind]")];
    const base = location.pathname.replace(/\/$/, "");
    const value = byId("value");
    const connection = new AbortController();
    let draft = "", noteTimer, noteSend = Promise.resolve(), pasteArmed = false;
    let clipboardRevision = 0, clipboardToCopy;
    let state, busy = false, expired = false, checking = false, revision = 0;
    let activeUpload, activeCheck;
    const lost = qrSession(byId("disconnect"), () => {
        expired = true;
        clearInterval(poll);
        clearTimeout(noteTimer);
        connection.abort();
        activeUpload?.abort();
        activeCheck?.abort();
        document.querySelector("main").hidden = true;
    });
    const unavailable = "Mất kết nối với máy tính.";

    function message(text, error = false) {
        byId("status").textContent = text;
        byId("status").toggleAttribute("data-error", error);
    }

    function endSession() {
        expired = true;
        lost.start("Phiên truyền tệp đã kết thúc hoặc mã QR đã hết hạn.");
    }

    async function request(path, method = "GET", body, signal = connection.signal) {
        let result;
        try {
            result = await fetch(base + path, { method, body, cache: "no-store", signal });
        } catch (error) {
            if (!expired) lost.start(unavailable);
            throw error;
        }
        if (result.status === 410) endSession();
        if (!result.ok) throw new Error(await result.text() || "Không thực hiện được thao tác.");
        return result;
    }

    function render(next) {
        const switched = state?.kind !== next.kind;
        const filesChanged = switched || JSON.stringify(state?.files) !== JSON.stringify(next.files);
        state = next;
        const folder = state.kind === "folder";
        const text = state.kind === "note";
        byId("direction").textContent = state.upload ? "Gửi sang máy tính" : "Nhận từ máy tính";
        controls.forEach((button) => button.setAttribute("aria-pressed", String(button.dataset.kind === state.kind)));
        byId("pick").hidden = text || !state.upload;
        byId("download").hidden = text || state.upload;
        byId("text").hidden = !text;
        byId("destination").textContent = state.destination ? "" : "Chọn thư mục lưu trên máy tính để nhận.";
        for (const id of ["file", "file-label"]) byId(id).hidden = folder;
        for (const id of ["folder", "folder-label", "folder-help"]) byId(id).hidden = !folder;
        byId("folder").disabled = busy || !state.destination;
        byId("file").disabled = busy || !state.destination;
        if (!state.upload && !text && filesChanged) {
            byId("waiting-file").hidden = state.files.length > 0;
            byId("files").replaceChildren(...state.files.map((file, index) => {
                const row = document.createElement("li");
                const name = document.createElement("span");
                const link = document.createElement("a");
                name.textContent = file.name;
                link.textContent = "Tải về";
                link.href = `${base}/${state.kind}/${index}`;
                link.download = file.name;
                row.append(name, link);
                return row;
            }));
        }
        value.readOnly = busy || !state.upload;
        if (text && !state.upload && value.value !== (state.text ?? "")) value.value = state.text ?? "";
        if (text && state.upload && switched) value.value = draft;
        value.placeholder = state.upload ? "Nhập ghi chú để gửi trực tiếp…" : "Đang chờ ghi chú…";
        byId("paste").hidden = !state.upload;
        byId("text-action").hidden = state.upload;
        byId("text-action").disabled = !state.text && !clipboardToCopy;
        if (text && !state.upload && state.clipboard_revision !== clipboardRevision && state.clipboard) {
            clipboardRevision = state.clipboard_revision;
            const content = state.clipboard;
            clipboardToCopy = content;
            byId("text-action").disabled = false;
            const manual = () => message("Đã nhận bảng nhớ tạm. Bấm Sao chép để lưu trên điện thoại.");
            if (navigator.clipboard?.writeText) {
                navigator.clipboard.writeText(content).then(() => {
                    if (clipboardRevision === state.clipboard_revision && clipboardToCopy === content) {
                        clipboardToCopy = undefined;
                    }
                    message("Đã chép vào bảng nhớ tạm.");
                }, manual);
            } else {
                manual();
            }
        }
    }

    async function refresh() {
        if (expired || checking) return;
        checking = true;
        const before = revision;
        const check = new AbortController();
        activeCheck = check;
        const timeout = setTimeout(() => check.abort(), 3500);
        try {
            const next = await (await request("/state", "GET", undefined, check.signal)).json();
            if (expired) return;
            lost.recover();
            if (before === revision && !busy) render(next);
        } catch {
            if (!expired) lost.start(unavailable);
        } finally {
            clearTimeout(timeout);
            activeCheck = undefined;
            checking = false;
        }
    }

    controls.forEach((button) => button.addEventListener("click", async () => {
        if (!state || busy || expired || state.kind === button.dataset.kind) return;
        busy = true;
        revision++;
        value.readOnly = true;
        pasteArmed = false;
        try {
            if (noteTimer !== undefined) {
                clearTimeout(noteTimer);
                noteTimer = undefined;
                await sendText("/note", draft);
            }
            await noteSend;
            await request("/kind", "PUT", button.dataset.kind);
            message("");
        } catch (error) {
            message(error.message, true);
        } finally {
            busy = false;
            await refresh();
        }
    }));

    function sendText(endpoint, content) {
        noteSend = noteSend.then(async () => {
            if (expired || state?.kind !== "note") return;
            try {
                await request(endpoint, "PUT", content);
                message(endpoint === "/clipboard" ? "Đã gửi bảng nhớ tạm." : "");
            } catch (error) {
                message(error.message, true);
            }
        });
        return noteSend;
    }

    function updateDraft() {
        if (value.readOnly || state?.kind !== "note") return;
        draft = value.value;
        clearTimeout(noteTimer);
        noteTimer = setTimeout(() => {
            noteTimer = undefined;
            sendText("/note", draft);
        }, 160);
    }

    value.addEventListener("input", (event) => {
        if (!event.isComposing) updateDraft();
    });
    value.addEventListener("compositionend", updateDraft);

    function sendClipboard(text) {
        pasteArmed = false;
        clearTimeout(noteTimer);
        noteTimer = undefined;
        draft = value.value = text;
        return sendText("/clipboard", text);
    }

    value.addEventListener("paste", (event) => {
        if (pasteArmed && !value.readOnly && state?.kind === "note") {
            const text = event.clipboardData?.getData("text/plain");
            if (text) {
                event.preventDefault();
                sendClipboard(text);
            }
        }
    });

    byId("paste").addEventListener("click", async () => {
        if (!state?.upload || state.kind !== "note" || expired || busy) return;
        const button = byId("paste");
        button.disabled = true;
        try {
            const pasted = await navigator.clipboard?.readText();
            if (pasted === undefined) throw new Error();
            if (!pasted) {
                message("Bảng nhớ tạm không có văn bản.", true);
                return;
            }
            if (!busy && state?.kind === "note") await sendClipboard(pasted);
        } catch {
            pasteArmed = true;
            value.focus();
            message("Dùng lệnh Dán của điện thoại trong ô ghi chú để gửi bảng nhớ tạm.");
        } finally {
            button.disabled = false;
        }
    });

    byId("text-action").addEventListener("click", async () => {
        const content = clipboardToCopy ?? state?.text;
        if (!state || state.upload || !content) return;
        try {
            if (navigator.clipboard?.writeText) {
                await navigator.clipboard.writeText(content);
            } else {
                const copy = (event) => {
                    event.clipboardData.setData("text/plain", content);
                    event.preventDefault();
                };
                document.addEventListener("copy", copy);
                try {
                    if (!document.execCommand("copy")) throw new Error();
                } finally {
                    document.removeEventListener("copy", copy);
                }
            }
            if (clipboardToCopy === content) clipboardToCopy = undefined;
            message("Đã chép vào bảng nhớ tạm.");
        } catch {
            value.value = content;
            value.focus();
            value.select();
            message("Hãy dùng lệnh Sao chép của điện thoại để lưu văn bản.");
        }
    });

    function upload(file, path, name, updateProgress) {
        return new Promise((resolve, reject) => {
            const xhr = new XMLHttpRequest();
            activeUpload = xhr;
            xhr.open("PUT", base + path);
            xhr.setRequestHeader("X-Transfer-Name", encodeURIComponent(name));
            xhr.upload.onprogress = (event) => {
                if (event.lengthComputable && event.total) updateProgress(event.loaded / event.total);
            };
            xhr.onload = () => {
                if (xhr.status === 410) endSession();
                if (xhr.status === 201) resolve();
                else reject(new Error(xhr.responseText || "Không gửi được tệp."));
            };
            xhr.onerror = () => {
                if (!expired) lost.start(unavailable);
                reject(new Error(unavailable));
            };
            xhr.onabort = () => reject(new Error("Phiên truyền tệp đã đóng."));
            xhr.onloadend = () => { if (activeUpload === xhr) activeUpload = undefined; };
            xhr.send(file);
        });
    }

    for (const id of ["file", "folder"]) {
        byId(id).addEventListener("change", async (event) => {
            const input = event.target;
            const files = [...input.files];
            if (!files.length || busy || expired) return;
            if (files.some((file) => file.size > 2 * 1024 ** 3)) {
                message("Mỗi tệp gửi tối đa 2 GB.", true);
                input.value = "";
                return;
            }
            busy = true;
            render(state);
            const folders = id === "folder";
            const progress = byId("progress");
            progress.hidden = false;
            progress.value = 0;
            let path = "";
            try {
                if (folders) {
                    const root = files[0].webkitRelativePath.split("/")[0];
                    const ticket = await (await request("/folder", "POST", root)).text();
                    path = "/folder/" + ticket;
                }
                for (const [index, file] of files.entries()) {
                    message(`Đang gửi ${file.name}…`);
                    const name = folders ? file.webkitRelativePath.split("/").slice(1).join("/") : file.name;
                    await upload(file, path, name, (part) => { progress.value = 100 * (index + part) / files.length; });
                }
                if (folders) await request(path, "POST");
                progress.value = 100;
                message(folders ? "Đã gửi thư mục." : "Đã gửi tệp.");
            } catch (error) {
                if (path) {
                    try { await request(path, "DELETE"); } catch { /* the session may already be gone */ }
                }
                message(error.message, true);
            } finally {
                input.value = "";
                busy = false;
                render(state);
                await refresh();
            }
        });
    }
    window.addEventListener("offline", () => { if (!expired) lost.start(unavailable); });
    refresh();
    const poll = setInterval(refresh, 450);
})();
