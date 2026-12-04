// main.js
// Kiểm tra có đang chạy localhost không
const canManageLibrary = document.body.dataset.manage === 'true';

// Xử lý tự động theo theme hệ thống ngay từ khi load trang để tránh bị chớp sáng
function applySystemTheme(isDark) {
    const metaTheme = document.getElementById('themeColorMeta');
    // Thay đổi từ document.body thành document.documentElement
    if (isDark) {
        document.documentElement.classList.add('dark-mode');
        document.documentElement.classList.remove('light-mode');
        if (metaTheme) metaTheme.setAttribute('content', '#000000');
    } else {
        document.documentElement.classList.remove('dark-mode');
        document.documentElement.classList.add('light-mode');
        if (metaTheme) metaTheme.setAttribute('content', '#F2F2F7');
    }
}
// Hàm kiểm tra trình duyệt có hỗ trợ RegEx Lookbehind không (Dành cho Foliate-js trên iOS cũ)
function supportsLookbehind() {
    try {
        new RegExp('(?<=a)b'); // Thử biên dịch một cú pháp Lookbehind
        return true; // Hỗ trợ thì trả về true
    } catch (e) {
        return false; // Văng lỗi SyntaxError thì trả về false
    }
}
const darkModeQuery = window.matchMedia('(prefers-color-scheme: dark)');
applySystemTheme((typeof window.NativeShell !== 'undefined') || darkModeQuery.matches);

// Lắng nghe sự thay đổi nếu user đổi theme máy tính/điện thoại
darkModeQuery.addEventListener('change', (e) => {
    applySystemTheme(e.matches);
});

let currentPage = 1;
let currentLibrary = ''; // Chuỗi rỗng nghĩa là "Tất cả"
let librariesList = []; // Danh sách tên các tủ sách
let currentQuery = '';
let totalPages = 1;
let currentView = localStorage.getItem('bookView') || 'grid';
let currentSort = localStorage.getItem('bookSort') || 'newest';
let currentFolder = localStorage.getItem('currentFolder') || '';
let showCover = true;

let coverCache = {};
let loadedBooksMap = {};

// Biến cho infinite scroll
let isLoadingMore = false; // Đang tải thêm trang
let hasMorePages = true; // Còn trang để tải không

const svgFirst = `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><polygon points="11 19 2 12 11 5 11 19" /><polygon points="22 19 13 12 22 5 22 19" /></svg>`;
const svgPrev = `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><polygon points="19 20 9 12 19 4 19 20" /></svg>`;
const svgNext = `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><polygon points="5 4 15 12 5 20 5 4" /></svg>`;
const svgLast = `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><polygon points="13 19 22 12 13 5 13 19" /><polygon points="2 19 11 12 2 5 2 19" /></svg>`;

function formatFileSize(bytes) {
    if (!bytes) return 'Không rõ';
    const sizes = ['Bytes', 'KB', 'MB', 'GB'];
    const i = Math.floor(Math.log(bytes) / Math.log(1024));
    return parseFloat((bytes / Math.pow(1024, i)).toFixed(2)) + ' ' + sizes[i];
}

function getFileIcon(ext, size = 48) {
    const extLower = (ext || '').toLowerCase();
    if (extLower === 'pdf') {
        return `<svg width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" style="color: #e74c3c;"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" fill="#e74c3c" stroke="#e74c3c" opacity="0.2" /><polyline points="14 2 14 8 20 8" stroke="#e74c3c" fill="none" /><text x="8" y="17" font-size="7" fill="#e74c3c">PDF</text></svg>`;
    }
    if (extLower === 'epub') {
        return `<svg width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" style="color: #27ae60;"><path d="M4 19.5A2.5 2.5 0 0 1 6.5 17H20" fill="none" stroke="#27ae60" /><path d="M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2z" fill="#27ae60" stroke="#27ae60" opacity="0.2" /><text x="6" y="17" font-size="7" fill="#27ae60">EPUB</text></svg>`;
    }
    if (extLower === 'mobi' || extLower === 'azw3' || extLower === 'prc') {
        return `<svg width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" style="color: #8e44ad;"><path d="M4 19.5A2.5 2.5 0 0 1 6.5 17H20" fill="none" stroke="#8e44ad" /><path d="M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2z" fill="#8e44ad" stroke="#8e44ad" opacity="0.2" /><text x="4" y="16" font-size="6" fill="#8e44ad">MOBI</text></svg>`;
    }
    if (extLower === 'rar' || extLower === 'zip') {
        return `<svg width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" style="color: #f39c12;"><path d="M19 10V6a2 2 0 0 0-2-2H7a2 2 0 0 0-2 2v4" fill="none" stroke="#f39c12" /><rect x="3" y="10" width="18" height="12" rx="2" fill="#f39c12" stroke="#f39c12" opacity="0.2" /><text x="8" y="19" font-size="7" fill="#f39c12" stroke-width="1.5">ZIP</text></svg>`;
    }
    return `<svg width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" style="color: var(--primary);"><path d="M4 19.5A2.5 2.5 0 0 1 6.5 17H20" fill="none" /><path d="M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2z" fill="var(--primary)" opacity="0.15" /><line x1="8" y1="7" x2="16" y2="7" /><line x1="8" y1="11" x2="14" y2="11" /><line x1="8" y1="15" x2="12" y2="15" /></svg>`;
}

function escapeHtml(str) {
    if (!str) return '';
    return str.replace(/[&<>]/g, m => ({
        '&': '&amp;',
        '<': '&lt;',
        '>': '&gt;'
    } [m]));
}
// Lấy danh sách ID sách đã xem từ LocalStorage
function getViewedBooks() {
    try {
        return JSON.parse(localStorage.getItem('viewedBooks')) || [];
    } catch {
        return [];
    }
}

// Thêm một ID sách vào danh sách (đưa lên đầu, giới hạn 50 cuốn)
function addViewedBook(bookId) {
    let viewed = getViewedBooks();
    // Xóa id cũ nếu đã tồn tại để đẩy lên đầu danh sách (mới nhất)
    viewed = viewed.filter(id => id !== bookId);
    viewed.unshift(bookId);

    // Giữ lại tối đa 50 cuốn để tránh phình to dữ liệu và URI quá dài
    if (viewed.length > 50) viewed.pop();

    localStorage.setItem('viewedBooks', JSON.stringify(viewed));

    // Nếu đây là cuốn sách đầu tiên được xem, render lại thanh filter để hiện tab "Đã xem"
    if (viewed.length === 1) {
        renderLibraryFilters();
    }
}

function initSettings() {
    // Ép về mặc định nếu không có từ khóa
    if (currentSort === 'relevance' && !currentQuery) {
        currentSort = 'newest';
        localStorage.setItem('bookSort', 'newest');
    }

    document.querySelectorAll('select').forEach(select => {
        let relOpt = select.querySelector('option[value="relevance"]');

        // 🚀 THUẬT TOÁN XÓA SỔ HOẶC BƠM VÀO DOM
        if (!currentQuery) {
            // Nếu không có tìm kiếm, đảm bảo không có thẻ Độ chính xác nào tồn tại
            if (relOpt) relOpt.remove();
        } else {
            // Nếu có tìm kiếm (VD: load lại trang), tạo thẻ và nhét vào đầu tiên
            if (!relOpt) {
                let newOpt = document.createElement('option');
                newOpt.value = 'relevance';
                newOpt.text = 'Độ chính xác';
                select.insertBefore(newOpt, select.firstChild);
            }
        }

        select.value = currentSort;
    });

    updateViewButtons();
}

function updateViewButtons() {
    ['btnGrid', 'btnList', 'btnFolder'].forEach(id => document.getElementById(id)?.classList?.remove('active'));
    const filterContainer = document.getElementById('libraryFilters');

    if (currentView === 'grid') {
        document.getElementById('btnGrid')?.classList.add('active');
        if (filterContainer) filterContainer.style.display = 'flex';
    } else if (currentView === 'list') {
        document.getElementById('btnList')?.classList.add('active');
        if (filterContainer) filterContainer.style.display = 'flex';
    } else {
        // document.getElementById('btnFolder')?.classList.add('active');
        //if (filterContainer) filterContainer.style.display = 'none'; // Ẩn khi ở chế độ xem Folder
    }
}

function goHome() {
    closeModal();
    document.getElementById('searchInput').value = '';
    toggleRelevanceOption(false);
    document.querySelectorAll('select').forEach(sel => {
        if (sel.value === "relevance" || !sel.value) {
            sel.value = "newest";
        }
    });
    if (typeof currentSort !== 'undefined') currentSort = "newest";
    localStorage.setItem('bookSort', 'newest');
    currentQuery = '';
    currentLibrary = '';
    renderLibraryFilters();
    setView('grid');

}
// Kiểm tra và gán nếu chưa tồn tại
if (!window.Emby) window.Emby = {};
if (!window.Emby.Page) window.Emby.Page = {};
if (!window.Emby.Page.goHome) {
    window.Emby.Page.goHome = goHome;
}

function setView(view) {
    let changeView = document.querySelector(".changeView");

    // Đổi icon: Đang ở thư mục thì hiện icon Lưới, ngược lại hiện icon Thư mục
    changeView.innerHTML = view == "folder" ?
        `<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="7" height="7" /><rect x="14" y="3" width="7" height="7" /><rect x="14" y="14" width="7" height="7" /><rect x="3" y="14" width="7" height="7" /></svg>` :
        `<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"></path></svg>`;

    changeView.onclick = (e) => {
        if (e) e.stopPropagation(); // Đã bao gồm code chặn lỗi load lại trang
        setView(view == "folder" ? "grid" : "folder");
    }

    currentView = view;
    localStorage.setItem('bookView', view);
    updateViewButtons();
    renderLibraryFilters();
    currentPage = 1;
    reloadData();
}

function doSort() {
    currentSort = document.getElementById('sortSelect').value;
    localStorage.setItem('bookSort', currentSort);
    currentPage = 1;
    reloadData();
}

function navigateFolder(path) {
    currentFolder = path;
    localStorage.setItem('currentFolder', path);
    document.getElementById('searchInput').value = '';
    currentQuery = '';
    currentPage = 1;
    if (currentView !== 'folder') setView('folder');
    else reloadData();
}

function doSearch() {
    currentQuery = document.getElementById('searchInput').value;
    currentPage = 1;
    reloadData();
}

function closeUploadMultiModal() {
    if (document.getElementById('uploadProgressCloseBtn').style.display !== 'none') {
        document.getElementById('uploadMultiModal').style.display = 'none';
    }
}


async function handleUpload(event) {

    const MAX_SIZE = MAX_SIZE_FILES * 1024 * 1024;

    const files = event.target.files;
    if (!files || files.length === 0) return;

    if (files.length > MAX_FILES) {
        alert(`⚠️ Chỉ được phép tải lên tối đa ${MAX_FILES} file cùng lúc!`);
        event.target.value = '';
        return;
    }

    let validFiles = [];
    for (let i = 0; i < files.length; i++) {
        if (files[i].size > MAX_SIZE) {
            alert(`⚠️ File "${files[i].name}" vượt quá giới hạn ${MAX_SIZE_FILES}MB !`);
            event.target.value = '';
            return;
        }
        validFiles.push(files[i]);
    }

    let progressHtml = '<div style="display: flex; flex-direction: column; gap: 16px; text-align: left;">';
    validFiles.forEach((f, idx) => {
        progressHtml += `
        <div id="file-item-${idx}" style="background: var(--bg); padding: 14px; border-radius: 12px; border: 1px solid var(--border);">
            <div style="font-weight: 600; font-size: 14px; margin-bottom: 8px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; color: var(--text);" title="${escapeHtml(f.name)}">
                ${escapeHtml(f.name)}
            </div>
            <div style="background: var(--border); border-radius: 8px; height: 12px; overflow: hidden; margin-bottom: 8px;">
                <div id="file-bar-${idx}" style="width: 0%; height: 100%; background: var(--primary); transition: width 0.2s linear;"></div>
            </div>
            <div style="display: flex; justify-content: space-between; font-size: 13px; flex-wrap: wrap; gap: 4px;">
                <span id="file-status-${idx}" style="color: #8E8E93; font-weight: 600;">Đang chờ...</span>
                <span id="file-detail-${idx}" style="color: #8E8E93;">0 / ${(f.size / (1024 * 1024)).toFixed(1)} MB</span>
            </div>
        </div>`;
    });
    progressHtml += '</div>';

    document.getElementById('uploadProgressList').innerHTML = progressHtml;
    document.getElementById('uploadProgressTitle').innerText = "🚀 Đang xử lý tải lên...";
    document.getElementById('uploadProgressCloseBtn').style.display = 'none';
    document.getElementById('uploadActionContainer').style.display = 'none';
    document.getElementById('uploadMultiModal').style.display = 'flex';

    for (let i = 0; i < validFiles.length; i++) {
        await uploadSingleFile(validFiles[i], i);
    }

    document.getElementById('uploadProgressTitle').innerText = "✅ Hoàn tất toàn bộ tệp!";
    document.getElementById('uploadProgressCloseBtn').style.display = 'block';
    document.getElementById('uploadActionContainer').style.display = 'flex';

    reloadData();
    event.target.value = '';
}

function uploadSingleFile(file, idx) {
    return new Promise((resolve) => {
        const formData = new FormData();
        formData.append('file', file);

        const xhr = new XMLHttpRequest();
        xhr.open('POST', '/api/upload_single', true);

        xhr.upload.onprogress = function(e) {
            if (e.lengthComputable) {
                const percent = (e.loaded / e.total) * 100;
                document.getElementById(`file-bar-${idx}`).style.width = percent + '%';

                if (percent < 100) {
                    document.getElementById(`file-status-${idx}`).innerHTML = `⬆️ Đang tải lên ${Math.round(percent)}%`;
                    document.getElementById(`file-status-${idx}`).style.color = 'var(--primary)';
                } else {
                    document.getElementById(`file-status-${idx}`).innerHTML = `⏳ Đang ghi sách vào thư viện...`;
                    document.getElementById(`file-status-${idx}`).style.color = '#f39c12';
                }

                const loadedMB = (e.loaded / (1024 * 1024)).toFixed(1);
                const totalMB = (e.total / (1024 * 1024)).toFixed(1);
                document.getElementById(`file-detail-${idx}`).innerText = `${loadedMB} / ${totalMB} MB`;
            }
        };

        xhr.onload = function() {
            if (xhr.status === 200) {
                try {
                    const data = JSON.parse(xhr.responseText);
                    const statusEl = document.getElementById(`file-status-${idx}`);
                    const barEl = document.getElementById(`file-bar-${idx}`);
                    const detailEl = document.getElementById(`file-detail-${idx}`);

                    if (data.success) {
                        if (data.status === 'duplicate') {
                            statusEl.innerHTML = `⚠️ ${data.message}`;
                            statusEl.style.color = '#f39c12';
                            barEl.style.background = '#f39c12';
                        } else {
                            // Upload thành công - Lấy book_id từ response
                            const bookId = data.book_id;
                            const folder = data.folder || '';

                            statusEl.innerHTML = `
                        ✅ Đã tải lên 
                        <a href="/editor/${bookId}" target="_blank" style="display: inline-flex; align-items: center; margin-left: 8px; padding: 2px 8px; background: var(--primary); color: white; border-radius: 6px; text-decoration: none; font-size: 12px; font-weight: 600; gap: 4px;">
                            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" style="display: inline-block;">
                                <path d="M11 4H4a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7"/>
                                <path d="M18.5 2.5a2.121 2.121 0 0 1 3 3L12 15l-4 1 1-4 9.5-9.5z"/>
                            </svg>
                            Sửa
                        </a>
                    `;
                            statusEl.style.color = '#27ae60';
                            barEl.style.background = '#27ae60';
                            barEl.style.width = '100%';
                        }
                    } else {
                        if (data.status === 'busy') {
                            statusEl.innerHTML = `⏳ Tạm dừng: ${data.message}`;
                            statusEl.style.color = '#f39c12';
                            barEl.style.background = '#f39c12';
                            alert(`⚠️ Lệnh tải lên bị hoãn: ${data.message}`);
                        } else {
                            statusEl.innerHTML = `❌ ${data.message}`;
                            statusEl.style.color = '#e74c3c';
                            barEl.style.background = '#e74c3c';
                        }
                    }
                } catch (e) {
                    document.getElementById(`file-status-${idx}`).innerHTML = `❌ Lỗi phản hồi Server`;
                    document.getElementById(`file-status-${idx}`).style.color = '#e74c3c';
                    document.getElementById(`file-bar-${idx}`).style.background = '#e74c3c';
                }
            } else {
                let message = `Lỗi máy chủ (${xhr.status})`;
                try { message = JSON.parse(xhr.responseText).message || message; } catch {}
                document.getElementById(`file-status-${idx}`).textContent = message;
                document.getElementById(`file-status-${idx}`).style.color = '#e74c3c';
                document.getElementById(`file-bar-${idx}`).style.background = '#e74c3c';
            }
            resolve();
        };

        xhr.onerror = function() {
            document.getElementById(`file-status-${idx}`).innerHTML = `❌ Lỗi Mạng`;
            document.getElementById(`file-status-${idx}`).style.color = '#e74c3c';
            document.getElementById(`file-bar-${idx}`).style.background = '#e74c3c';
            resolve();
        };

        xhr.send(formData);
    });
}

function renderBookItem(book, mode) {
    const iconSize = mode === 'grid' ? 48 : 32;
    let iconSvg = getFileIcon(book.ext, iconSize);

    // CHẶN MENU CHUỘT PHẢI CỦA THẺ ẢNH BẰNG event.preventDefault()
    let coverHtml = (showCover && book.has_cover) ?
        `<img src="/cover/${book.id}" decoding="async" loading="lazy" oncontextmenu="event.preventDefault(); return false;">` :
        `<div style="display: flex; align-items: center; justify-content: center; width: 100%; height: 100%;">${iconSvg}</div>`;
    let displayName = book.name.replace(/\.[^/.]+$/, "").replace(/_/g, " ");

    if (mode === 'grid') {
        return `
        <div class="book-card index-intro-style" data-id="${book.id}" onclick="openBookModal('${book.id}')" oncontextmenu="openContextMenu(event, '${book.id}'); return false;">
            <span class="format-label format-${book.ext.toLowerCase()}">${book.ext.toUpperCase()}</span>
            <div class="book-cover">${coverHtml}</div>
            <div class="title-overlay">
                <h3 title="${escapeHtml(displayName)}">${escapeHtml(displayName)}</h3>
            </div>
        </div>`;
    } else {
        return `
        <div class="book-list-item" data-id="${book.id}" onclick="openBookModal('${book.id}')" oncontextmenu="openContextMenu(event, '${book.id}'); return false;">
            <div class="book-list-cover">${coverHtml}</div>
            <div class="book-list-info">
                <div class="book-list-title" title="${escapeHtml(displayName)}">${escapeHtml(displayName)}</div>
                <div class="book-list-meta">${book.ext.toUpperCase()} ${book.folder && currentView !== 'folder' ? '| ' + escapeHtml(book.folder) : ''}</div>
            </div>
        </div>`;
    }
}

function renderFolderItem(folderName, folderPath) {
    return `
    <div class="folder-item" onclick="navigateFolder(this.dataset.path)" data-path="${escapeHtml(folderPath)}">
        <div class="folder-icon">📁</div>
        <div class="book-list-info">
            <div class="book-list-title">${escapeHtml(folderName)}</div>
        </div>
    </div>`;
}

function renderPagination(pages, pageNum, funcName) {
    if (pages <= 1) {
        document.getElementById('paginationContainer').innerHTML = '';
        return;
    }

    let html = `
    <div class="pagination-controls">
                <button id="btnGrid" onclick="setView('grid');" title="Lưới" class="active">
                    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                        <rect x="3" y="3" width="7" height="7" />
                        <rect x="14" y="3" width="7" height="7" />
                        <rect x="14" y="14" width="7" height="7" />
                        <rect x="3" y="14" width="7" height="7" />
                    </svg>
                </button>
                <button id="btnList" onclick="setView('list')" title="Danh sách">
                    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                        <line x1="8" y1="6" x2="21" y2="6" />
                        <line x1="8" y1="12" x2="21" y2="12" />
                        <line x1="8" y1="18" x2="21" y2="18" />
                        <line x1="3" y1="6" x2="3.01" y2="6" />
                        <line x1="3" y1="12" x2="3.01" y2="12" />
                        <line x1="3" y1="18" x2="3.01" y2="18" />
                    </svg>
                </button>
        <button onclick="${funcName}(1)" ${pageNum === 1 ? 'disabled' : ''} title="Trang đầu">${svgFirst}</button>
        <button onclick="${funcName}(${pageNum - 1})" ${pageNum === 1 ? 'disabled' : ''} title="Trang trước">${svgPrev}</button>
        <span>${pageNum} / ${pages}</span>
        <button onclick="${funcName}(${pageNum + 1})" ${pageNum === pages ? 'disabled' : ''} title="Trang sau">${svgNext}</button>
        <button onclick="${funcName}(${pages})" ${pageNum === pages ? 'disabled' : ''} title="Trang cuối">${svgLast}</button>
    </div>`;
    document.getElementById('paginationContainer').innerHTML = html;
}

function buildBreadcrumb(path) {
    let html = `<div class="breadcrumb"><a onclick="navigateFolder('')">Thư mục gốc</a>`;
    if (path) {
        let parts = path.split('/');
        let acc = '';
        parts.forEach(p => {
            acc += (acc === '' ? p : '/' + p);
            html += ` <span>&gt; </span> <a onclick="navigateFolder(this.dataset.path)" data-path="${escapeHtml(acc)}">${escapeHtml(p)}</a>`;
        });
    }
    html += `</div>`;
    return html;
}
//=============== giao tiếp với jellyfin qua NativeShell=========//
function onDownloadClick(book_id) {
    if (book_id) {
        const book = loadedBooksMap[book_id];
        if (book) {
            const cleanTitle = book.name.replace(/\.[^/.]+$/, "").replace(/_/g, " ");
            const apiKeyStr = typeof api_key !== 'undefined' ? api_key : '';
            const downloadUrl = `${window.location.origin}/Items/${book.id}/Download?api_key=${apiKeyStr}`;
            book.Id = book.id, book.Name = cleanTitle, book.Type = "Book", book.ServerId = serverId, book.CanDownload = true, book.Path = book.path;
            if (window.NativeShell) {
                downloadFiles([{
                    url: downloadUrl,
                    item: book,
                    itemId: book.Id,
                    serverId: book.ServerId, // Tên ServerId tương ứng với Backend của bạn
                    title: cleanTitle,
                    filename: cleanTitle // book.name đã chứa sẵn tên + đuôi file
                }]);
            } else {
                safeDownloadAction(downloadUrl)
            }

        }
    }
}

function downloadFiles(items) {
    if (window.NativeShell?.downloadFiles) {
        window.NativeShell.downloadFiles(items);
        return true;
    }
    if (window.NativeShell?.downloadFile) {
        items.forEach(item => {
            window.NativeShell.downloadFile(item);
        });
        return true;
    }
    return false;
}

// ==================== MODAL WITH BODY SCROLL LOCK ====================
function openBookModal(bookId) {
    addViewedBook(bookId);
    let book = loadedBooksMap[bookId];
    if (!book) return;

    let iconSvg = getFileIcon(book.ext, 48);
    let coverHtml = (showCover && book.has_cover) ?
        `<img src="/cover/${book.id}">` :
        `<div style="display: flex; align-items: center; justify-content: center; width: 100%; height: 100%;background: linear-gradient(135deg, #a8edea 0%, #fed6e3 100%);;">${iconSvg}</div>`;

    document.getElementById('modalCover').innerHTML = coverHtml;
    document.getElementById('modalTitle').innerText = book.name.replace(/\.[^/.]+$/, "").replace(/_/g, " ");

    const setField = (id, label, value) => {
        const el = document.getElementById(id);
        if (value && value !== '0' && value !== 0) {
            el.innerHTML = `<b>${label}:</b> <span title="${escapeHtml(String(value))}">${escapeHtml(String(value))}</span>`;
            el.style.display = 'block';
        } else {
            el.style.display = 'none';
        }
    };

    document.getElementById('modalFormat').innerHTML = `<b>Định dạng:</b> ${book.ext.toUpperCase()}`;
    document.getElementById('modalSize').innerHTML = `<b>Kích thước:</b> ${formatFileSize(book.size_bytes)}`;
    document.getElementById('modalFolder').innerHTML = `<b>Thư mục:</b> ${book.folder ? escapeHtml(book.folder) : 'Gốc'}`;
    document.getElementById('modalTime').innerHTML = `<b>Ngày sửa:</b> ${book.date_str ? book.date_str.split(' ')[0] : 'Không rõ'}`;

    setField('modalAuthor', 'Tác giả', book.author);
    setField('modalPublisher', 'NXB', book.publisher);
    setField('modalPublishDate', 'Ngày XB', book.publish_date);
    setField('modalPages', 'Số trang', book.page_count);
    setField('modalDownloads', 'Lượt tải', book.download_count);
    setField('modalCategory', 'Thể loại', book.category);
    setField('modalKeyword', 'Từ khóa', book.keyword);

    function decodeHtmlEntities(encodedString) {
        const textarea = document.createElement('textarea');
        textarea.innerHTML = encodedString;
        return textarea.value;
    }

    const descContainer = document.getElementById('modalDescContainer');
    const descText = document.getElementById('modalDescription');

    if (book.description && book.description.trim() !== '') {
        descText.textContent = decodeHtmlEntities(book.description).replace(/<[^>]*>/g, '').trim();
        descContainer.style.display = 'flex';
    } else {
        descContainer.style.display = 'none';
    }

    const btnModalDownload = document.getElementById('modalDownloadBtn');

    // Gán sự kiện click
    btnModalDownload.onclick = (e) => {
        e.preventDefault(); // Chặn hành vi mặc định
        onDownloadClick(bookId)
    }
    let btnOpenFolder = document.getElementById('modalOpenFolderBtn');

    btnOpenFolder.onclick = () => {
        closeModal();
        navigateFolder(book.folder || '');
    };

    const readBtn = document.getElementById('modalReadBtn');
    const folderBtn = document.getElementById('modalOpenFolderBtn');
    const listenBtn = document.getElementById('listenTTSBtn');
    const unzipBtn = document.getElementById('modalUnzipBtn');
    const extLower = (book.ext || '').toLowerCase();
    if (USE_TTS && extLower === 'epub' && supportsLookbehind()) {
        listenBtn.style.display = 'flex';
        folderBtn.style.display = 'none';
        listenBtn.onclick = async (e) => {
            const hasConnection = await ensureServerConnection();
            if (hasConnection) {
                await safeOpenAction(`/listen/${book.id}`, 3, e);
            }
        };
    } else {
        listenBtn.style.display = 'none';
        folderBtn.style.display = 'flex';
    }
    // 1. Xử lý nút Đọc sách
    if (extLower === 'epub' || extLower === 'pdf') {
        // PDF và EPUB dùng lõi khác -> Luôn hiện nút
        readBtn.style.display = 'flex';
        readBtn.onclick = async (e) => {
            const hasConnection = await ensureServerConnection();
            if (hasConnection) {
                await safeOpenAction(`/read/${book.id}`, 3, e);
            }
        };
    } else if (extLower === 'mobi' || extLower === 'azw3' || extLower === 'prc') {
        // Định dạng Kindle dùng Foliate-js -> Kiểm tra RegEx
        if (supportsLookbehind()) {
            readBtn.style.display = 'flex';
            readBtn.onclick = async (e) => {
                const hasConnection = await ensureServerConnection();
                if (hasConnection) {
                    await safeOpenAction(`/read/${book.id}`, 3, e);
                }
            };
        } else {
            readBtn.style.display = 'none';
            console.warn("Trình duyệt không hỗ trợ Lookbehind RegEx. Đã ẩn nút đọc sách định dạng này.");
        }
    } else {
        readBtn.style.display = 'none';
    }

    // 2. Xử lý nút Xem file nén (Unzip)
    if (extLower === 'zip' || extLower === 'cbz') {
        if (unzipBtn) {
            unzipBtn.style.display = 'flex';
            unzipBtn.onclick = async (e) => {
                await safeOpenAction(`/unzip/${book.id}`, 3, e);
            };
        }
    } else {
        if (unzipBtn) {
            unzipBtn.style.display = 'none';
        }
    }

    isModalCollapsed = false; // Reset lại biến logic theo dõi ẩn/hiện nút về trạng thái ban đầu

    // === XỬ LÝ RIÊNG CHO MOBILE ===
    if (window.innerWidth <= 768) {
        document.querySelector('#condensedHeader .condensed-cover').innerHTML = '';
        document.querySelector('#condensedHeader .condensed-actions').innerHTML = '';

        const originalImg = document.querySelector('.modal-left img') || document.querySelector('.modal-left svg');
        if (originalImg) {
            document.querySelector('#condensedHeader .condensed-cover').appendChild(originalImg.cloneNode(true));
        }

        const originalActions = document.querySelector('.modal-actions');
        const condensedActions = document.querySelector('#condensedHeader .condensed-actions');

        if (originalActions && condensedActions) {
            Array.from(originalActions.children).forEach(btn => {
                if (window.getComputedStyle(btn).display !== 'none') {
                    const clonedBtn = btn.cloneNode(true);
                    clonedBtn.removeAttribute('id');
                    clonedBtn.onclick = btn.onclick;
                    if (btn.href) clonedBtn.href = btn.href;
                    condensedActions.appendChild(clonedBtn);
                }
            });
        }

        initSwipeToClose();
        initCondensingHeaderScroll();
    }

    // === 1. HIỂN THỊ MODAL LÊN TRƯỚC ===
    const mModal = document.getElementById('bookModal');
    mModal.style.display = 'flex';
    document.body.classList.add('modal-open');
    document.documentElement.classList.add('modal-open');

    // === 2. SAU KHI HIỂN THỊ, MỚI THỰC HIỆN RESET TRẠNG THÁI ===
    const mBody = document.getElementById('modalBody');
    if (mBody) {
        mBody.scrollTop = 0; // Trình duyệt giờ mới nhận lệnh cuộn
        mBody.style.paddingBottom = "40px"; // Trả lại padding gốc
    }

    mModal.classList.remove('is-scrolled'); // Mở khóa thanh header
    isModalCollapsed = false; // Reset logic bù trừ
}

function initSwipeToClose() {
    const bookModalContent = document.querySelector('#bookModal .modal-content');
    if (!bookModalContent) return;

    if (bookModalContent.dataset.swipeInitialized) return;
    bookModalContent.dataset.swipeInitialized = "true";

    let touchStartX = 0;
    let touchStartY = 0;
    let isSwiping = false;
    let isVerticalScroll = false;

    bookModalContent.addEventListener('touchstart', (e) => {
        if (window.innerWidth > 768) return;
        touchStartX = e.touches[0].clientX;
        touchStartY = e.touches[0].clientY;
        isSwiping = false;
        isVerticalScroll = false;
        bookModalContent.style.transition = 'none';
    }, {
        passive: true
    });

    bookModalContent.addEventListener('touchmove', (e) => {
        if (window.innerWidth > 768) return;
        const touchCurrentX = e.touches[0].clientX;
        const touchCurrentY = e.touches[0].clientY;
        const diffX = touchCurrentX - touchStartX;
        const diffY = touchCurrentY - touchStartY;

        if (!isSwiping && !isVerticalScroll) {
            if (Math.abs(diffY) > Math.abs(diffX)) {
                isVerticalScroll = true;
            } else if (diffX > 0) {
                isSwiping = true;
            }
        }

        if (isSwiping && diffX > 0) {
            bookModalContent.style.transform = `translateX(${diffX}px)`;
        }
    }, {
        passive: true
    });

    bookModalContent.addEventListener('touchend', (e) => {
        if (window.innerWidth > 768 || isVerticalScroll) return;
        const touchEndX = e.changedTouches[0].clientX;
        const diffX = touchEndX - touchStartX;

        bookModalContent.style.transition = 'transform 0.2s ease-out';

        if (isSwiping && (diffX > window.innerWidth / 3 || diffX > 80)) {
            if (typeof closeModal === 'function') {
                closeModal();
            }
        } else {
            bookModalContent.style.transform = 'translateX(0)';
        }
        isSwiping = false;
    }, {
        passive: true
    });
}

function closeModal() {
    const modalContent = document.querySelector('#bookModal .modal-content');
    if (!modalContent) return;

    modalContent.style.transform = 'translateX(100%)';

    setTimeout(() => {
        document.getElementById('bookModal').style.display = 'none';
        modalContent.style.transform = '';
        document.body.classList.remove('modal-open');
        document.documentElement.classList.remove('modal-open');
    }, 300);
}

// Swipe lock fallback
const bookModalContentFallback = document.querySelector('#bookModal .modal-content');
if (bookModalContentFallback && !bookModalContentFallback.dataset.swipeInitialized) {
    initSwipeToClose();
}

function isMobileView() {
    return window.innerWidth <= 768;
}

function shouldUseInfiniteScroll() {
    return isMobileView();
}

function resetInfiniteScroll() {
    isLoadingMore = false;
    hasMorePages = true;
    currentPage = 1;
    window.removeEventListener('scroll', handleScrollLoadMore);
    if (shouldUseInfiniteScroll()) {
        window.addEventListener('scroll', handleScrollLoadMore);
    }
}

function initCondensingHeaderScroll() {
    const modalBody = document.getElementById('modalBody');
    const modal = document.getElementById('bookModal');
    const descContainer = document.getElementById('modalDescContainer');

    if (!modalBody || !modal || !descContainer) return;
    modalBody.removeEventListener('scroll', handleModalBodyScroll);
    modalBody.addEventListener('scroll', handleModalBodyScroll, {
        passive: true
    });
}

let isModalCollapsed = false; // Biến theo dõi trạng thái đóng/mở

function handleModalBodyScroll() {
    if (window.innerWidth > 768) return;
    const modalBody = document.getElementById('modalBody');
    const modal = document.getElementById('bookModal');

    let currentScroll = modalBody.scrollTop;

    // Khắc phục hiệu ứng kéo dội ngược (bounce) thường gặp trên Safari/iOS
    if (currentScroll < 0) currentScroll = 0;

    if (!isModalCollapsed && currentScroll > 250) {
        modal.classList.add('is-scrolled');
        modalBody.style.paddingBottom = "250px";
        isModalCollapsed = true;
    } else if (isModalCollapsed && currentScroll <= 50) {
        modal.classList.remove('is-scrolled');
        modalBody.style.paddingBottom = "40px";
        isModalCollapsed = false;
    }
}

async function loadMoreBooks() {
    if (isLoadingMore) return;
    if (!hasMorePages) return;

    isLoadingMore = true;
    const nextPage = currentPage + 1;
    let loadingIndicator = document.getElementById('infiniteScrollLoader');

    if (!loadingIndicator) {
        const resultsDiv = document.getElementById('results');
        const indicator = document.createElement('div');
        indicator.id = 'infiniteScrollLoader';
        indicator.className = 'infinite-scroll-loader';
        indicator.style.cssText = 'text-align: center; padding: 20px; color: var(--primary); font-size: 14px;';
        indicator.innerHTML = '⏳ Đang tải thêm sách...';
        resultsDiv.appendChild(indicator);
        loadingIndicator = indicator;
    } else {
        loadingIndicator.style.display = 'block';
    }
    // Kiểm tra kết nối
    const hasConnection = await ensureServerConnection();
    if (!hasConnection) {
        if (!isOffline) showOfflineOverlay();
        showToast('⚠️ Không thể tải sách: Mất kết nối Server', 'warning');
        return;
    }
    try {
        let apiUrl = `/api/books?page=${nextPage}&q=${encodeURIComponent(currentQuery)}&sort=${currentSort}`;
        let fetchOptions = {
            method: 'GET'
        }; // Mặc định là GET

        if (currentLibrary === '__VIEWED__') {
            // Nếu ở tab Đã xem -> Đổi sang POST và nhét mảng ID vào Body
            fetchOptions = {
                method: 'POST',
                headers: {
                    'Content-Type': 'application/json'
                },
                body: JSON.stringify({
                    ids: getViewedBooks()
                })
            };
        } else {
            // Nếu ở tab bình thường -> Dán thư mục vào URL như cũ
            apiUrl += `&lib=${encodeURIComponent(currentLibrary)}`;
        }
        const res = await fetch(apiUrl, fetchOptions);
        const data = await res.json();
        // --- CƠ CHẾ DỌN RÁC LOCALSTORAGE ---
        if (data.valid_ids && currentLibrary === '__VIEWED__') {
            // Ghi đè lại localStorage bằng những ID thực sự còn sống trên Server
            localStorage.setItem('viewedBooks', JSON.stringify(data.valid_ids));

            // Xử lý triệt để: Nếu sách trong danh sách đã xem đã bị xóa SẠCH
            if (data.valid_ids.length === 0) {
                currentLibrary = ''; // Reset về Tủ sách gốc
                renderLibraryFilters(); // Ẩn tab "Đã xem" đi
                loadBooksView(1); // Tải lại trang
                return; // Dừng tiến trình hiện tại
            }
        }
        // --- KẾT THÚC CƠ CHẾ DỌN RÁC ---
        if (data.books && data.books.length > 0) {
            for (const book of data.books ?? []) loadedBooksMap[book.id] = book;

            const container = document.querySelector(currentView === 'grid' ? '.books-grid' : '.books-list');
            if (container) {
                let newHtml = '';
                data.books.forEach(b => {
                    newHtml += renderBookItem(b, currentView);
                });
                container.insertAdjacentHTML('beforeend', newHtml);
            }

            currentPage = nextPage;
            hasMorePages = nextPage < data.total_pages;
        } else {
            hasMorePages = false;
        }
    } catch (e) {
        console.error('Load more books error:', e);
    } finally {
        isLoadingMore = false;
        if (loadingIndicator) loadingIndicator.style.display = 'none';
        if (!hasMorePages) {
            const loader = document.getElementById('infiniteScrollLoader');
            if (loader) loader.remove();
        }
    }
}

async function loadMoreFolders() {
    if (isLoadingMore) return;
    if (!hasMorePages) return;

    isLoadingMore = true;
    const nextPage = currentPage + 1;
    let loadingIndicator = document.getElementById('infiniteScrollLoader');

    if (!loadingIndicator) {
        const resultsDiv = document.getElementById('results');
        const indicator = document.createElement('div');
        indicator.id = 'infiniteScrollLoader';
        indicator.className = 'infinite-scroll-loader';
        indicator.style.cssText = 'text-align: center; padding: 20px; color: var(--primary); font-size: 14px;';
        indicator.innerHTML = '⏳ Đang tải thêm...';
        resultsDiv.appendChild(indicator);
        loadingIndicator = indicator;
    } else {
        loadingIndicator.style.display = 'block';
    }
    // Kiểm tra kết nối
    const hasConnection = await ensureServerConnection();
    if (!hasConnection) {
        if (!isOffline) showOfflineOverlay();
        showToast('⚠️ Không thể tải sách: Mất kết nối Server', 'warning');
        return;
    }
    try {
        const res = await fetch(`/api/folders?path=${encodeURIComponent(currentFolder)}&q=${encodeURIComponent(currentQuery)}&sort=${currentSort}&page=${nextPage}`);
        const data = await res.json();
        let hasNewContent = false;

        if (data.folders && data.folders.length > 0) {
            const container = document.querySelector('.books-list');
            if (container) {
                let newHtml = '';
                data.folders.forEach(f => {
                    let fName = currentQuery ? f : f.split('/').pop();
                    newHtml += renderFolderItem(fName, f);
                });
                container.insertAdjacentHTML('beforeend', newHtml);
                hasNewContent = true;
            }
        }

        if (data.books && data.books.length > 0) {
            for (const book of data.books ?? []) loadedBooksMap[book.id] = book;
            const container = document.querySelector('.books-list');
            if (container) {
                let newHtml = '';
                data.books.forEach(b => {
                    newHtml += renderBookItem(b, 'list');
                });
                container.insertAdjacentHTML('beforeend', newHtml);
                hasNewContent = true;
            }
        }

        if (hasNewContent) {
            currentPage = nextPage;
            hasMorePages = nextPage < data.total_pages;
        } else {
            hasMorePages = false;
        }
    } catch (e) {
        console.error('Load more folders error:', e);
    } finally {
        isLoadingMore = false;
        if (loadingIndicator) loadingIndicator.style.display = 'none';
        if (!hasMorePages) {
            const loader = document.getElementById('infiniteScrollLoader');
            if (loader) loader.remove();
        }
    }
}

function handleScrollLoadMore() {
    if (!shouldUseInfiniteScroll()) return;
    if (isLoadingMore) return;
    if (!hasMorePages) return;

    const scrollTop = window.scrollY;
    const windowHeight = window.innerHeight;
    const documentHeight = document.documentElement.scrollHeight;

    if (scrollTop + windowHeight >= documentHeight - 1200) {
        if (currentView === 'folder') {
            loadMoreFolders();
        } else {
            loadMoreBooks();
        }
    }
}

async function fetchLibraries() {
    try {
        const res = await fetch('/api/library/list');
        if (res.ok) {
            const data = await res.json();
            if (data.libraries) {
                librariesList = data.libraries.map(lib => lib.name);
                renderLibraryFilters();
            }
        }
    } catch (e) {
        console.error("Lỗi lấy danh sách tủ sách:", e);
    }
}

function renderLibraryFilters() {
    const container = document.getElementById('libraryFilters');
    if (!container) return;

    let html = `<button class="filter-pill ${currentLibrary === '' ? 'active' : ''}" onclick="selectLibrary('')">Tất cả</button>`;

    // Thêm tab Đã xem nếu có lịch sử
    const viewedBooks = getViewedBooks();
    if (viewedBooks.length > 0) {
        const isActive = currentLibrary === '__VIEWED__' ? 'active' : '';
        html += `<button class="filter-pill ${isActive}" onclick="selectLibrary('__VIEWED__')">Đã xem</button>`;
    }

    librariesList.forEach(lib => {
        const isActive = currentLibrary === lib ? 'active' : '';
        html += `<button class="filter-pill ${isActive}" onclick="selectLibrary(this.dataset.name)" data-name="${escapeHtml(lib)}">${escapeHtml(lib)}</button>`;
    });
    container.innerHTML = html;
}

function selectLibrary(libName) {
    if (currentLibrary === libName) return;
    currentLibrary = libName;
    renderLibraryFilters();
    currentPage = 1;
    reloadData();
}

async function loadBooksView(page) {
    const hasConnection = await ensureServerConnection();
    if (!hasConnection) {
        if (!isOffline) showOfflineOverlay();
        showToast('⚠️ Không thể tải dữ liệu: Mất kết nối Server', 'warning');
        return;
    }
    if (shouldUseInfiniteScroll() && page === 1) {
        resetInfiniteScroll();
        currentPage = 1;
        hasMorePages = true;
        isLoadingMore = false;
    }

    currentPage = page;
    const resultsDiv = document.getElementById('results');
    const dataLoader = document.getElementById('dataLoadingOverlay');
    resultsDiv.style.pointerEvents = 'none';
    if (dataLoader) dataLoader.classList.add('show');

    try {
        let apiUrl = `/api/books?page=${page}&q=${encodeURIComponent(currentQuery)}&sort=${currentSort}`;
        let fetchOptions = {
            method: 'GET'
        }; // Mặc định là GET

        if (currentLibrary === '__VIEWED__') {
            // Nếu ở tab Đã xem -> Đổi sang POST và nhét mảng ID vào Body
            fetchOptions = {
                method: 'POST',
                headers: {
                    'Content-Type': 'application/json'
                },
                body: JSON.stringify({
                    ids: getViewedBooks()
                })
            };
        } else {
            // Nếu ở tab bình thường -> Dán thư mục vào URL như cũ
            apiUrl += `&lib=${encodeURIComponent(currentLibrary)}`;
        }
        const res = await fetch(apiUrl, fetchOptions);
        const data = await res.json();

        // --- CƠ CHẾ DỌN RÁC LOCALSTORAGE ---
        if (data.valid_ids && currentLibrary === '__VIEWED__') {
            // Ghi đè lại localStorage bằng những ID thực sự còn sống trên Server
            localStorage.setItem('viewedBooks', JSON.stringify(data.valid_ids));

            // Xử lý triệt để: Nếu sách trong danh sách đã xem đã bị xóa SẠCH
            if (data.valid_ids.length === 0) {
                currentLibrary = ''; // Reset về Tủ sách gốc
                renderLibraryFilters(); // Ẩn tab "Đã xem" đi
                loadBooksView(1); // Tải lại trang
                return; // Dừng tiến trình hiện tại
            }
        }
        // --- KẾT THÚC CƠ CHẾ DỌN RÁC ---
        totalPages = data.total_pages;

        for (const book of data.books ?? []) loadedBooksMap[book.id] = book;

        let html = '';
        if (data.books.length === 0) {
            html = '<div class="info">📭 Không tìm thấy sách</div>';
        } else {
            html += `<div class="${currentView === 'grid' ? 'books-grid' : 'books-list'}">`;
            data.books.forEach(b => {
                html += renderBookItem(b, currentView);
            });
            html += '</div>';
        }

        document.getElementById('results').innerHTML = html;
        document.getElementById('results').classList.remove('folder-view-fixed');

        if (!isLoadingMore && currentPage === 1) {
            window.scrollTo({
                top: 0,
                behavior: 'smooth'
            });
        }

        if (shouldUseInfiniteScroll()) {
            document.getElementById('paginationContainer').innerHTML = '';
            hasMorePages = page < totalPages;
        } else {
            renderPagination(totalPages, currentPage, 'loadBooksView');
        }
    } catch (e) {
        console.error(e);
        // Nếu lỗi do mất kết nối, hiển thị offline
        if (e.message.includes('Failed to fetch') || e.message.includes('NetworkError')) {
            showOfflineOverlay();
            showToast('⚠️ Mất kết nối Server, vui lòng kiểm tra lại.', 'error');
        }
        document.getElementById('results').innerHTML = '<div class="info">❌ Lỗi tải dữ liệu</div>';
    } finally {
        resultsDiv.style.pointerEvents = 'auto';
        if (dataLoader) dataLoader.classList.remove('show');
    }
}

async function loadFolderView(page) {
    const hasConnection = await ensureServerConnection();
    if (!hasConnection) {
        if (!isOffline) showOfflineOverlay();
        showToast('⚠️ Không thể tải dữ liệu: Mất kết nối Server', 'warning');
        return;
    }
    if (shouldUseInfiniteScroll() && page === 1) {
        resetInfiniteScroll();
        currentPage = 1;
        hasMorePages = true;
        isLoadingMore = false;
    }

    currentPage = page;
    const resultsDiv = document.getElementById('results');
    const dataLoader = document.getElementById('dataLoadingOverlay');

    resultsDiv.style.pointerEvents = 'none';
    if (dataLoader) dataLoader.classList.add('show');

    try {
        const res = await fetch(`/api/folders?path=${encodeURIComponent(currentFolder)}&q=${encodeURIComponent(currentQuery)}&sort=${currentSort}&page=${page}`);
        const data = await res.json();
        totalPages = data.total_pages;

        for (const book of data.books ?? []) loadedBooksMap[book.id] = book;
        const containerFilter = document.getElementById('libraryFilters');
        containerFilter.style.display = "block";
        containerFilter.innerHTML = buildBreadcrumb(currentFolder);

        //let html = buildBreadcrumb(currentFolder);
        let html = '<div class="books-list">';

        if (data.folders && data.folders.length > 0) {
            data.folders.forEach(f => {
                let fName = currentQuery ? f : f.split('/').pop();
                html += renderFolderItem(fName, f);
            });
        }

        if (data.books.length === 0 && (!data.folders || data.folders.length === 0)) {
            html += '<div class="info">📭 Thư mục trống</div>';
        } else {
            data.books.forEach(b => {
                html += renderBookItem(b, 'list');
            });
        }

        document.getElementById('results').innerHTML = html;

        if (currentView === 'folder') {
            document.getElementById('results').classList.add('folder-view-fixed');
        } else {
            document.getElementById('results').classList.remove('folder-view-fixed');
        }

        if (!isLoadingMore && currentPage === 1) {
            window.scrollTo({
                top: 0,
                behavior: 'smooth'
            });
        }

        if (shouldUseInfiniteScroll()) {
            document.getElementById('paginationContainer').innerHTML = '';
            hasMorePages = page < totalPages;
        } else {
            renderPagination(totalPages, currentPage, 'loadFolderView');
        }
    } catch (e) {
        console.error(e);
        if (e.message.includes('Failed to fetch') || e.message.includes('NetworkError')) {
            showOfflineOverlay();
            showToast('⚠️ Mất kết nối Server, vui lòng kiểm tra lại.', 'error');
        }
        document.getElementById('results').innerHTML = '<div class="info">❌ Lỗi tải dữ liệu</div>';
    } finally {
        resultsDiv.style.pointerEvents = 'auto';
        if (dataLoader) dataLoader.classList.remove('show');
    }
}

async function reloadData() {
    resetInfiniteScroll();
    if (currentView === 'folder') await loadFolderView(1);
    else await loadBooksView(1);
}

function toggleMobileMenu() {
    const menu = document.getElementById('mobileTools');
    if (menu) menu.classList.toggle('show');
}

['click', 'touchstart'].forEach(function(eventType) {
    document.addEventListener(eventType, function(e) {
        const menu = document.getElementById('mobileTools');

        // Chỉ xử lý nếu menu đang mở
        if (menu && menu.classList.contains('show')) {
            // Kiểm tra xem vị trí bấm chuột CÓ NẰM NGOÀI menu và CÓ NẰM NGOÀI các nút mobile-menu-btn không
            const isOutsideMenu = !menu.contains(e.target);
            const isOutsideBtn = !e.target.closest('.mobile-menu-btn');

            if (isOutsideMenu && isOutsideBtn) {
                menu.classList.remove('show');
            }
        }
    }, {
        passive: true
    });
});

let resizeTimer;
let lastWindowWidth = window.innerWidth;

window.addEventListener('resize', function() {
    if (window.innerWidth === lastWindowWidth) {
        return;
    }
    lastWindowWidth = window.innerWidth;
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(() => {
        reloadData();
    }, 250);
});

async function initApp() {
    initSettings();
    await fetchLibraries();
    const loadingOverlay = document.getElementById('globalLoadingOverlay');

    try {
        await reloadData();
    } catch (err) {
        console.error("Initial load error", err);
    } finally {
        if (loadingOverlay) {
            loadingOverlay.classList.add('hide');
            setTimeout(() => {
                loadingOverlay.style.display = 'none';
            }, 400);
        }
    }
}
// ==================== NÚT BACK TO TOP ====================
const scrollToTopBtn = document.getElementById('scrollToTopBtn');

window.addEventListener('scroll', () => {
    // 1. Chỉ kích hoạt trên màn hình điện thoại (<= 768px)
    // 2. Hiển thị khi người dùng đã cuộn xuống hơn 400px
    if (window.innerWidth <= 768 && window.scrollY > 400) {
        scrollToTopBtn.classList.add('show');
    } else {
        scrollToTopBtn.classList.remove('show');
    }
}, {
    passive: true
}); // Dùng passive để tối ưu hiệu năng cuộn trên mobile

function scrollToTop() {
    window.scrollTo({
        top: 0,
        behavior: 'smooth'
    });
}
window.onload = () => {
    initApp();
}
// ==================== SMART SEARCH KEYBOARD BINDINGS ====================

document.addEventListener('keydown', function(event) {
    const searchInput = document.getElementById('searchInput');
    const searchContainer = document.querySelector('.search-container');
    const mobileMenu = document.getElementById('mobileTools');

    if (!searchInput) return;

    // --- 1. KHI NHẤN ESC ---
    if (event.key === 'Escape') {
        searchInput.value = ''; // Xóa chữ
        searchInput.blur(); // Bỏ nháy chuột

        // Reset lại danh sách sách về trạng thái ban đầu
        if (typeof onSearchInputClear === 'function') onSearchInputClear();

        // Ẩn thanh menu trên mobile
        if (mobileMenu && mobileMenu.classList.contains('show')) {
            mobileMenu.classList.remove('show');
        }

        // Ép ẩn luôn ô tìm kiếm
        if (searchContainer) {
            searchContainer.style.display = 'none';
        }
        return;
    }

    // --- 2. KHI GÕ PHÍM BẤT KỲ ---
    if (event.ctrlKey || event.altKey || event.metaKey) return;

    // Chỉ nhận diện các phím ký tự (chữ, số, ký hiệu)
    if (event.key.length === 1) {
        const activeTag = document.activeElement ? document.activeElement.tagName.toLowerCase() : '';

        // Đảm bảo không cướp cò nếu bạn đang gõ ở một form nhập liệu khác (nếu có)
        if (activeTag !== 'input' && activeTag !== 'textarea') {

            // Bật thanh menu trên mobile lên
            if (mobileMenu && !mobileMenu.classList.contains('show')) {
                mobileMenu.classList.add('show');
            }

            // Ép hiển thị lại ô tìm kiếm
            if (searchContainer) {
                // Thường .search-container dùng display flex, nếu layout của bạn bị lệch thì đổi thành 'block'
                searchContainer.style.display = 'flex';
            }

            // Focus chuột vào để ký tự tự động rơi vào ô
            searchInput.focus();
        }
    }
});

// ==================== PHÍM TẮT CHUYỂN TRANG BẰNG MŨI TÊN ====================
document.addEventListener('keydown', function(event) {
    // Bỏ qua nếu đang gõ chữ vào ô tìm kiếm (tránh lỗi đang ấn qua lại để sửa chữ thì bị chuyển trang)
    const activeTag = document.activeElement ? document.activeElement.tagName.toLowerCase() : '';
    if (activeTag === 'input' || activeTag === 'textarea') return;

    // Bỏ qua nếu đang mở Popup đọc thông tin sách
    if (document.body.classList.contains('modal-open')) return;

    // Xử lý mũi tên Phải -> Trang sau
    if (event.key === 'ArrowRight') {
        if (typeof currentPage !== 'undefined' && typeof totalPages !== 'undefined' && currentPage < totalPages) {
            if (currentView === 'folder') {
                loadFolderView(currentPage + 1);
            } else {
                loadBooksView(currentPage + 1);
            }
        }
    }
    // Xử lý mũi tên Trái -> Trang trước
    else if (event.key === 'ArrowLeft') {
        if (typeof currentPage !== 'undefined' && currentPage > 1) {
            if (currentView === 'folder') {
                loadFolderView(currentPage - 1);
            } else {
                loadBooksView(currentPage - 1);
            }
        }
    }
});

// ==================== CUSTOM CONTEXT MENU LỌC THEO SÁCH ====================
let currentContextBookId = null;

// Khai báo hàm ra Window để gọi trực tiếp từ thẻ HTML
window.openContextMenu = function(e, bookId) {
    // 1. CHẶN ĐỨNG MENU MẶC ĐỊNH NGAY LẬP TỨC
    e.preventDefault();
    e.stopPropagation();

    currentContextBookId = bookId;
    let book = loadedBooksMap[bookId];
    if (!book) return false;

    const menu = document.getElementById('customContextMenu');
    if (!menu) return false;

    const extLower = (book.ext || '').toLowerCase();

    // Khai báo các nút bấm
    const ctxListen = document.getElementById('ctxListen');
    const ctxUnzip = document.getElementById('ctxUnzip');
    const ctxFolder = document.getElementById('ctxFolder');
    const ctxRead = document.getElementById('ctxRead');
    const ctxDelete = document.getElementById('ctxDelete'); // Nút xóa mới
    const btnEdit = document.getElementById('ctxEdit');
    const isTtsEnabled = typeof USE_TTS !== 'undefined' ? USE_TTS : false;

    // --- LOGIC HIỂN THỊ CÁC NÚT GIỐNG POPUP ---

    // 1. Nghe sách (TTS) & Thư mục
    if (isTtsEnabled && extLower === 'epub' && supportsLookbehind()) {
        if (ctxListen) ctxListen.style.display = 'flex';
        if (ctxFolder) ctxFolder.style.display = 'none';
    } else {
        if (ctxListen) ctxListen.style.display = 'none';
        if (ctxFolder) ctxFolder.style.display = 'flex';
    }

    // 2. Xem tệp nén
    if (extLower === 'zip' || extLower === 'cbz') {
        if (ctxUnzip) ctxUnzip.style.display = 'flex';
    } else {
        if (ctxUnzip) ctxUnzip.style.display = 'none';
    }

    // 3. Đọc sách (Ebook/PDF)
    if (ctxRead) {
        if (extLower === 'epub' || extLower === 'pdf') {
            ctxRead.style.display = 'flex';
        } else if (extLower === 'mobi' || extLower === 'azw3' || extLower === 'prc') {
            if (typeof supportsLookbehind === 'function' && supportsLookbehind()) {
                ctxRead.style.display = 'flex';
            } else {
                ctxRead.style.display = 'none';
            }
        } else {
            ctxRead.style.display = 'none';
        }
    }

    // 4. Nút Xóa (CHỈ HIỂN THỊ KHI Ở LOCALHOST)
    if (btnEdit) {
        if (canManageLibrary) {
            btnEdit.style.display = 'flex';
        } else {
            btnEdit.style.display = 'none';
        }
    }
    if (ctxDelete) {
        if (canManageLibrary) {
            ctxDelete.style.display = 'flex';
            // Lưu định dạng để dùng khi xóa
            ctxDelete.dataset.ext = extLower;
        } else {
            ctxDelete.style.display = 'none';
        }
    }
    if (ctxFolder) ctxFolder.dataset.folder = book.folder || '';

    // Hiển thị menu để lấy kích thước
    menu.classList.add('show');

    // Cố định tọa độ
    let x = e.clientX;
    let y = e.clientY;
    const menuWidth = menu.offsetWidth || 200;
    const menuHeight = menu.offsetHeight || 280;

    if (x + menuWidth > window.innerWidth) x = window.innerWidth - menuWidth - 10;
    if (y + menuHeight > window.innerHeight) y = window.innerHeight - menuHeight - 10;

    menu.style.left = x + 'px';
    menu.style.top = y + 'px';

    return false; // Ép trình duyệt huỷ chuỗi sự kiện
};

function hideContextMenu() {
    const menu = document.getElementById('customContextMenu');
    if (menu && menu.classList.contains('show')) {
        menu.classList.remove('show');
    }
}

// Ẩn menu khi tương tác chỗ khác
document.addEventListener('click', hideContextMenu);
window.addEventListener('scroll', hideContextMenu, {
    passive: true
});
document.getElementById('modalBody')?.addEventListener('scroll', hideContextMenu, {
    passive: true
});


// Gắn sự kiện cho các nút bấm trong Menu
document.addEventListener('DOMContentLoaded', () => {
    // Chặn thêm một lớp nữa trên body đối với ảnh
    document.body.addEventListener('contextmenu', function(e) {
        if (e.target.tagName === 'IMG' && e.target.closest('.book-card, .book-list-item')) {
            e.preventDefault();
        }
    });

    setTimeout(() => {
        const btnListen = document.getElementById('ctxListen');
        const btnUnzip = document.getElementById('ctxUnzip');
        const btnFolder = document.getElementById('ctxFolder');
        const btnDownload = document.getElementById('ctxDownload');
        const btnEdit = document.getElementById('ctxEdit');
        const btnRead = document.getElementById('ctxRead');
        const btnDelete = document.getElementById('ctxDelete'); // Nút xóa

        if (btnListen) btnListen.onclick = async (e) => {
            if (currentContextBookId) await safeOpenAction(`/listen/${currentContextBookId}`, 3, e); // Cập nhật
            hideContextMenu();
        };
        if (btnUnzip) btnUnzip.onclick = async (e) => {
            if (currentContextBookId) await safeOpenAction(`/unzip/${currentContextBookId}`, 3, e); // Cập nhật
            hideContextMenu();
        };
        if (btnFolder) btnFolder.onclick = () => {
            if (currentContextBookId) navigateFolder(e.currentTarget.dataset.folder || '');
            hideContextMenu();
        };
        if (btnDownload) btnDownload.onclick = () => {
            if (currentContextBookId) onDownloadClick(currentContextBookId);
            hideContextMenu();
        };

        if (btnEdit) btnEdit.onclick = () => {
            if (currentContextBookId) window.open(`/editor/${currentContextBookId}`, '_blank'); // Chỉnh sửa Metadata không cần check tài nguyên gắt gao
            hideContextMenu();
        };
        if (btnRead) {
            btnRead.onclick = async (e) => {
                if (currentContextBookId) await safeOpenAction(`/read/${currentContextBookId}`, 3, e); // Cập nhật
                hideContextMenu();
            };
        }
        // Sự kiện cho nút Xóa
        if (btnDelete) {
            btnDelete.onclick = () => {
                if (currentContextBookId) {
                    deleteBookFromContext(currentContextBookId);
                }
                hideContextMenu();
            };
        }
    }, 500);
});


// ==================== HÀM XÓA SÁCH (CHỈ DÙNG LOCALHOST) ====================
async function deleteBookFromContext(bookId) {
    if (!canManageLibrary) {
        showToast('⚠️ Chức năng chỉ khả dụng trên localhost!', 'warning');
        return;
    }

    const book = loadedBooksMap[bookId];
    if (!book) {
        showToast('Không tìm thấy thông tin sách!', 'error');
        return;
    }

    const ext = (book.ext || '').toLowerCase();
    const fileName = book.name || '';

    // Tạo confirm dialog
    const confirmed = await showConfirmDialog(
        `⚠️ CẢNH BÁO: XÓA SÁCH VĨNH VIỄN\n\n` +
        `📚 Tên: ${fileName}\n` +
        `📁 Định dạng: ${ext.toUpperCase()}\n\n` +
        `Hành động này sẽ xóa cả tệp vật lý trên server.\n` +
        `Vui lòng nhập đúng định dạng "${ext.toUpperCase()}" để xác nhận:`,
        ext.toUpperCase()
    );

    if (!confirmed) return;

    toggleLoading(true);
    try {
        const res = await fetch('/api/delete/' + bookId, {
            method: 'POST',
            headers: {
                'Content-Type': 'application/json'
            }
        });

        const data = await res.json();
        console.log('Delete response:', data);

        if (data.success) {
            showToast(data.message, 'success');

            // === XÓA KHỎI DOM MÀ KHÔNG CẦN RELOAD ===
            // 1. Xóa khỏi cache
            delete loadedBooksMap[bookId];
            delete coverCache[bookId];

            // 2. Xóa khỏi danh sách đã xem (nếu có)
            let viewed = getViewedBooks();
            viewed = viewed.filter(id => id !== bookId);
            localStorage.setItem('viewedBooks', JSON.stringify(viewed));

            // 3. Xóa element khỏi DOM
            // Tìm và xóa trong grid view
            const gridItem = document.querySelector(`.book-card[data-id="${bookId}"]`);
            if (gridItem) {
                gridItem.style.transition = 'all 0.3s ease';
                gridItem.style.transform = 'scale(0.8)';
                gridItem.style.opacity = '0';
                setTimeout(() => {
                    gridItem.remove();
                    // Kiểm tra nếu không còn sách nào thì hiển thị thông báo
                    const remainingItems = document.querySelectorAll('.book-card, .book-list-item');
                    if (remainingItems.length === 0) {
                        const resultsDiv = document.getElementById('results');
                        if (resultsDiv) {
                            resultsDiv.innerHTML = '<div class="info">📭 Không tìm thấy sách</div>';
                        }
                    }
                }, 300);
                return;
            }

            // Tìm và xóa trong list view
            const listItem = document.querySelector(`.book-list-item[data-id="${bookId}"]`);
            if (listItem) {
                listItem.style.transition = 'all 0.3s ease';
                listItem.style.transform = 'translateX(-20px)';
                listItem.style.opacity = '0';
                setTimeout(() => {
                    listItem.remove();
                    const remainingItems = document.querySelectorAll('.book-card, .book-list-item');
                    if (remainingItems.length === 0) {
                        const resultsDiv = document.getElementById('results');
                        if (resultsDiv) {
                            resultsDiv.innerHTML = '<div class="info">📭 Không tìm thấy sách</div>';
                        }
                    }
                }, 300);
                return;
            }

            // Nếu không tìm thấy element thì reload để đồng bộ
            setTimeout(() => {
                reloadData();
            }, 500);

        } else {
            showToast((data.message || '❌ Không thể xóa sách!'), 'error');
        }
    } catch (err) {
        console.error('Delete error:', err);
        showToast("❌ Lỗi kết nối server: " + err.message, "error");
    } finally {
        toggleLoading(false);
    }
}

// ==================== CUSTOM CONFIRM DIALOG ====================
function showConfirmDialog(message, expectedText) {
    return new Promise((resolve) => {
        console.log('showConfirmDialog called, expectedText:', expectedText); // Debug

        // Tạo overlay
        const overlay = document.createElement('div');
        overlay.id = 'customConfirmOverlay';
        overlay.style.cssText = `
            position: fixed;
            top: 0;
            left: 0;
            width: 100%;
            height: 100%;
            background: rgba(0, 0, 0, 0.7);
            backdrop-filter: blur(8px);
            -webkit-backdrop-filter: blur(8px);
            z-index: 999999;
            display: flex;
            align-items: center;
            justify-content: center;
            animation: fadeIn 0.3s ease;
        `;

        // Tạo dialog box
        const dialog = document.createElement('div');
        dialog.style.cssText = `
            background: var(--card-bg, #1C1C1E);
            padding: 32px 28px;
            border-radius: 20px;
            max-width: 460px;
            width: 92%;
            border: 1px solid var(--border, #38383A);
            box-shadow: 0 30px 80px rgba(0,0,0,0.6);
            animation: scaleIn 0.3s cubic-bezier(0.175, 0.885, 0.32, 1.275);
            max-height: 90vh;
            overflow-y: auto;
        `;

        dialog.innerHTML = `
            <div style="color: var(--text, #F2F2F7); font-size: 15px; line-height: 1.7; white-space: pre-line; margin-bottom: 24px; font-weight: 500; word-break: break-word;">
                ${message}
            </div>
            <div style="margin-bottom: 20px;">
                <input type="text" id="confirmInput" 
                    style="
                        width: 100%;
                        padding: 12px 16px;
                        border: 2px solid var(--border, #38383A);
                        border-radius: 12px;
                        background: var(--input-bg, #2C2C2E);
                        color: var(--text, #F2F2F7);
                        font-size: 16px;
                        outline: none;
                        transition: border-color 0.3s, box-shadow 0.3s;
                        font-family: inherit;
                        box-sizing: border-box;
                    "
                    placeholder="Nhập định dạng tệp (ví dụ: epub, pdf)..."
                    autofocus autocomplete=off
                >
                <div style="font-size: 12px; color: var(--text-muted, #8E8E93); margin-top: 6px;">
                    ⚠️ Nhập <strong style="color: var(--danger, #FF3B30);">${expectedText.toUpperCase()}</strong> để xác nhận xóa
                </div>
            </div>
            <div style="display: flex; gap: 12px;">
                <button id="confirmCancel" 
                    style="
                        flex: 1;
                        padding: 12px;
                        border-radius: 12px;
                        border: 1px solid var(--border, #38383A);
                        background: transparent;
                        color: var(--text, #F2F2F7);
                        font-size: 15px;
                        font-weight: 600;
                        cursor: pointer;
                        transition: background 0.2s;
                        font-family: inherit;
                    "
                    onmouseover="this.style.background='rgba(255,255,255,0.05)'"
                    onmouseout="this.style.background='transparent'"
                >Hủy</button>
                <button id="confirmOk" 
                    style="
                        flex: 1;
                        padding: 12px;
                        border-radius: 12px;
                        border: none;
                        background: #FF3B30;
                        color: #fff;
                        font-size: 15px;
                        font-weight: 600;
                        cursor: pointer;
                        transition: opacity 0.3s, transform 0.2s;
                        font-family: inherit;
                        opacity: 0.4;
                        pointer-events: none;
                    "
                >Xóa vĩnh viễn</button>
            </div>
        `;

        overlay.appendChild(dialog);
        document.body.appendChild(overlay);

        // Thêm CSS animation nếu chưa có
        if (!document.getElementById('confirm-animations')) {
            const style = document.createElement('style');
            style.id = 'confirm-animations';
            style.textContent = `
                @keyframes fadeIn {
                    from { opacity: 0; }
                    to { opacity: 1; }
                }
                @keyframes scaleIn {
                    from { opacity: 0; transform: scale(0.9) translateY(20px); }
                    to { opacity: 1; transform: scale(1) translateY(0); }
                }
                @keyframes shake {
                    0%, 100% { transform: translateX(0); }
                    25% { transform: translateX(-8px); }
                    75% { transform: translateX(8px); }
                }
            `;
            document.head.appendChild(style);
        }

        // Lấy elements
        const input = document.getElementById('confirmInput');
        const okBtn = document.getElementById('confirmOk');
        const cancelBtn = document.getElementById('confirmCancel');

        // Focus vào input
        setTimeout(() => {
            input.focus();
            input.select();
        }, 100);

        // Hàm kiểm tra input
        function validateInput() {
            const val = input.value.trim().toLowerCase();
            const expected = expectedText.toLowerCase();
            const isValid = val === expected;

            if (isValid) {
                okBtn.style.opacity = '1';
                okBtn.style.pointerEvents = 'auto';
                okBtn.style.transform = 'scale(1.02)';
            } else {
                okBtn.style.opacity = '0.4';
                okBtn.style.pointerEvents = 'none';
                okBtn.style.transform = 'scale(1)';
            }
            return isValid;
        }

        // Sự kiện input
        input.addEventListener('input', validateInput);

        // Sự kiện keydown
        input.addEventListener('keydown', function(e) {
            if (e.key === 'Enter') {
                e.preventDefault();
                if (validateInput()) {
                    okBtn.click();
                } else {
                    // Lắc input nếu sai
                    input.style.animation = 'shake 0.4s ease';
                    setTimeout(() => {
                        input.style.animation = '';
                    }, 400);
                    // Highlight border đỏ
                    input.style.borderColor = '#FF3B30';
                    setTimeout(() => {
                        input.style.borderColor = 'var(--border, #38383A)';
                    }, 600);
                }
            }
            if (e.key === 'Escape') {
                cancelBtn.click();
            }
        });

        // Sự kiện click OK
        okBtn.onclick = function() {
            if (validateInput()) {
                closeDialog(true);
            }
        };

        // Sự kiện click Cancel
        cancelBtn.onclick = function() {
            closeDialog(false);
        };

        // Click outside để đóng
        overlay.addEventListener('click', function(e) {
            if (e.target === overlay) {
                closeDialog(false);
            }
        });

        // Hàm đóng dialog
        function closeDialog(result) {
            overlay.style.animation = 'fadeOut 0.2s ease';
            dialog.style.animation = 'scaleOut 0.2s ease';
            setTimeout(() => {
                overlay.remove();
                resolve(result);
            }, 250);
        }

        // Thêm animation fadeOut nếu chưa có
        if (!document.getElementById('confirm-animations-out')) {
            const style = document.createElement('style');
            style.id = 'confirm-animations-out';
            style.textContent = `
                @keyframes fadeOut {
                    from { opacity: 1; }
                    to { opacity: 0; }
                }
                @keyframes scaleOut {
                    from { opacity: 1; transform: scale(1); }
                    to { opacity: 0; transform: scale(0.95) translateY(10px); }
                }
            `;
            document.head.appendChild(style);
        }
    });
}

// ==================== TOAST NOTIFICATION (SIMPLE FIX) ====================
function showToast(message, type = 'info') {
    // Xóa toast cũ nếu có
    const oldToast = document.querySelector('.toast-message');
    if (oldToast) {
        oldToast.remove();
    }

    let container = document.getElementById('toast-container');
    if (!container) {
        container = document.createElement('div');
        container.id = 'toast-container';
        container.style.cssText = `
            position: fixed;
            top: 20px;
            left: 50%;
            transform: translateX(-50%);
            z-index: 100000;
            display: flex;
            flex-direction: column;
            gap: 10px;
            pointer-events: none;
            max-width: 90%;
            width: 100%;
            align-items: center;
        `;
        document.body.appendChild(container);
    }

    const toast = document.createElement('div');
    toast.className = 'toast-message';

    const colors = {
        success: '#34C759',
        error: '#FF3B30',
        warning: '#FF9500',
        info: '#007AFF'
    };

    const bgColor = getComputedStyle(document.documentElement).getPropertyValue('--card-bg').trim() || '#1C1C1E';
    const textColor = getComputedStyle(document.documentElement).getPropertyValue('--text').trim() || '#F2F2F7';

    toast.style.cssText = `
        background: ${bgColor};
        color: ${textColor};
        padding: 12px 20px;
        border-radius: 10px;
        box-shadow: 0 4px 20px rgba(0,0,0,0.25);
        font-size: 14px;
        font-weight: 500;
        display: flex;
        align-items: center;
        gap: 10px;
        pointer-events: auto;
        border-left: 4px solid ${colors[type] || colors.info};
        max-width: 100%;
        word-break: break-word;
        animation: toastSlideDown 0.4s cubic-bezier(0.175, 0.885, 0.32, 1.275) forwards;
    `;

    toast.innerHTML = `${message}`;

    container.appendChild(toast);

    // Xóa toast sau 4 giây bằng setTimeout
    setTimeout(() => {
        if (toast.parentNode) {
            toast.style.animation = 'toastFadeOut 0.3s forwards';
            setTimeout(() => {
                if (toast.parentNode) {
                    toast.remove();
                    const container = document.getElementById('toast-container');
                    if (container && container.children.length === 0) {
                        container.remove();
                    }
                }
            }, 350);
        }
    }, 4000);

    // Click để đóng nhanh
    toast.addEventListener('click', () => {
        if (toast.parentNode) {
            toast.style.animation = 'toastFadeOut 0.2s forwards';
            setTimeout(() => {
                if (toast.parentNode) {
                    toast.remove();
                    const container = document.getElementById('toast-container');
                    if (container && container.children.length === 0) {
                        container.remove();
                    }
                }
            }, 250);
        }
    });
}
// ==================== LOADING OVERLAY ====================
function toggleLoading(isLoading) {
    let loader = document.getElementById('globalLoader');
    if (!loader) {
        loader = document.createElement('div');
        loader.id = 'globalLoader';
        loader.style.cssText = `
            display: none;pointer-events: none;
            position: fixed;
            top: 0;
            left: 0;
            width: 100%;
            height: 100%;
            background: rgba(0,0,0,0.5);
            backdrop-filter: blur(4px);
            z-index: 999999;
            align-items: center;
            justify-content: center;
            color: white;
            font-weight: bold;
            font-size: 16px;
            flex-direction: column;
            gap: 12px;
        `;
        loader.innerHTML = `
            <svg width="40" height="40" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" style="animation: spin 1s linear infinite;">
                <line x1="12" y1="2" x2="12" y2="6"/>
                <line x1="12" y1="18" x2="12" y2="22"/>
                <line x1="4.93" y1="4.93" x2="7.76" y2="7.76"/>
                <line x1="16.24" y1="16.24" x2="19.07" y2="19.07"/>
                <line x1="2" y1="12" x2="6" y2="12"/>
                <line x1="18" y1="12" x2="22" y2="12"/>
                <line x1="4.93" y1="19.07" x2="7.76" y2="16.24"/>
                <line x1="16.24" y1="4.93" x2="19.07" y2="7.76"/>
            </svg>
            <span>Đang xử lý...</span>
        `;
        document.body.appendChild(loader);
        loader.addEventListener('click', function(e) {
            e.preventDefault(); // Ngăn hành động mặc định (như link mở)
            e.stopPropagation(); // Ngăn sự kiện nổi bọt lên phần tử cha
            return false;
        });
        // Thêm keyframe animation nếu chưa có
        if (!document.getElementById('loader-style')) {
            const style = document.createElement('style');
            style.id = 'loader-style';
            style.textContent = `
                @keyframes spin {
                    100% { transform: rotate(360deg); }
                }
                @keyframes toastSlideDown {
                    from { opacity: 0; transform: translateY(-50px); }
                    to { opacity: 1; transform: translateY(0); }
                }
                @keyframes toastFadeOut {
                    from { opacity: 1; transform: translateY(0); }
                    to { opacity: 0; transform: translateY(-20px); }
                }
            `;
            document.head.appendChild(style);
        }
    }
    loader.style.display = isLoading ? 'flex' : 'none';
}

async function safeOpenAction(url, taskLevel = 1, event = null) {
    toggleLoading(true);
    if (event) {
        event.preventDefault();
        event.stopPropagation();
    }
    // Lấy nút đang được click
    const btn = event?.currentTarget || event?.target;
    if (btn) {
        btn.disabled = true;
        btn.style.opacity = '0.5';
        btn.style.pointerEvents = 'none';

        // Tự động bật lại sau 3 giây
        setTimeout(() => {
            btn.disabled = false;
            btn.style.opacity = '';
            btn.style.pointerEvents = '';
        }, 1000);
    }
    try {
        // Chỉ gọi API siêu nhẹ để hỏi tình trạng Server
        const res = await fetch(`/api/check_ready?level=${taskLevel}`);

        if (res.status === 503) {
            showToast('⚠️ Hệ thống đang bận hoặc quá tải. Vui lòng đợi vài giây!', 'warning');
            return;
        }
        if (!res.ok) {
            showToast(`❌ Không thể kết nối (Lỗi ${res.status})`, 'error');
            return;
        }

        window.open(url, '_blank');
    } catch (error) {
        showToast('❌ Lỗi kết nối đến Server!', 'error');
    } finally {
        toggleLoading(false);
    }
}

async function safeDownloadAction(url) {
    toggleLoading(true);
    try {
        const res = await fetch('/api/check_ready?level=3');
        if (res.status === 503) {
            showToast('⚠️ Hệ thống đang quá tải. Vui lòng đợi vài giây!', 'warning');
            return;
        }
        window.location.href = url;
    } catch (error) {
        showToast('❌ Lỗi kết nối đến Server!', 'error');
    } finally {
        toggleLoading(false);
    }
}