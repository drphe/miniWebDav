pub(crate) mod index;

use axum::{
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use index::{Counts, Index, Progress};
use serde::{Deserialize, Serialize};
use std::{
    fmt::Write,
    fs,
    path::{Path, PathBuf},
};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

const STYLE: &str = include_str!("library.css");
pub const SCRIPT_PATH: &str = "/.miniwebdav-library.js";
pub const ICON_PATH: &str = "/favicon.ico";
const THEME_CONTROLS: &str = r#"<div class="themes" role="group" aria-label="Giao diện">
<button type="button" data-theme-choice="light" aria-label="Sáng" title="Sáng" aria-pressed="false"><svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="4"/><path d="M12 2v3m0 14v3M2 12h3m14 0h3M5 5l2 2m10 10 2 2M5 19l2-2M17 7l2-2"/></svg></button>
<button type="button" data-theme-choice="dark" aria-label="Tối" title="Tối" aria-pressed="false"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M21 13A9 9 0 0 1 11 3a9 9 0 1 0 10 10Z"/></svg></button>
<button type="button" data-theme-choice="system" aria-label="Hệ thống" title="Hệ thống" aria-pressed="true"><svg viewBox="0 0 24 24" aria-hidden="true"><rect x="3" y="4" width="18" height="13" rx="2"/><path d="M12 17v4m-5 0h10"/></svg></button>
</div>"#;

pub fn icon() -> Response {
    (
        [
            (header::CONTENT_TYPE, "image/x-icon"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        include_bytes!("../assets/tranferit.ico").as_slice(),
    )
        .into_response()
}

const MAX_MATCHES: usize = 200;

#[derive(Default)]
pub struct Options {
    table: bool,
    query: String,
}

impl Options {
    pub fn parse(raw: &str) -> Self {
        let mut options = Self::default();
        for (key, value) in form_urlencoded::parse(raw.as_bytes()) {
            match key.as_ref() {
                "view" => options.table = value == "table",
                "q" => options.query = value.trim().chars().take(120).collect(),
                _ => {}
            }
        }
        options
    }
}

pub fn script() -> Response {
    (
        [
            (
                header::CONTENT_TYPE,
                "application/javascript; charset=utf-8",
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "private, no-store"),
        ],
        include_str!("library.js"),
    )
        .into_response()
}

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub(crate) fn segment(name: &str) -> String {
    let mut result = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            result.push(char::from(byte));
        } else {
            let _ = write!(result, "%{byte:02X}");
        }
    }
    result
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    path: PathBuf,
    name: String,
    folder: bool,
    size: u64,
    created: Option<i64>,
    modified: Option<i64>,
}

fn is_hidden(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;
        metadata.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0
    }
    #[cfg(not(windows))]
    {
        let _ = metadata;
        false
    }
}

fn normalize(text: &str) -> String {
    text.nfd()
        .filter(|ch| !is_combining_mark(*ch))
        .flat_map(char::to_lowercase)
        .map(|ch| if ch == 'đ' { 'd' } else { ch })
        .collect()
}

impl Entry {
    fn read(path: &Path, base: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?;
        if name.starts_with('.') {
            return None;
        }
        let meta = fs::symlink_metadata(path).ok()?;
        if is_hidden(&meta) || crate::server::is_link(&meta) || !(meta.is_dir() || meta.is_file()) {
            return None;
        }
        Some(Self {
            path: path.strip_prefix(base).ok()?.to_path_buf(),
            name: name.to_owned(),
            folder: meta.is_dir(),
            size: meta.len(),
            created: timestamp(meta.created()),
            modified: timestamp(meta.modified()),
        })
    }
}

fn timestamp(value: std::io::Result<std::time::SystemTime>) -> Option<i64> {
    value
        .ok()
        .map(|time| chrono::DateTime::<chrono::Utc>::from(time).timestamp())
}

fn date(value: Option<i64>) -> String {
    value
        .and_then(|time| chrono::DateTime::from_timestamp(time, 0))
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%d/%m/%Y %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "—".into())
}

pub fn render(
    path: &Path,
    base: &Path,
    share: &str,
    options: &Options,
    index: Option<&Index>,
) -> Response {
    render_internal(path, base, Path::new(""), share, None, options, index)
}

pub fn render_shared(
    path: &Path,
    base: &Path,
    shared_root_rel: &Path,
    share_name: &str,
    token: &str,
    options: &Options,
    index: Option<&Index>,
) -> Response {
    render_internal(
        path,
        base,
        shared_root_rel,
        share_name,
        Some(token),
        options,
        index,
    )
}

pub fn shared_not_found() -> Response {
    let html = format!(
        r#"<!doctype html><html lang="vi"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1"><title>Liên kết không khả dụng · TranferIt</title>
<link rel="icon" href="{ICON_PATH}"><style>{STYLE}</style><script src="{SCRIPT_PATH}" defer></script></head>
<body><header><span class="brand"><img src="{ICON_PATH}" alt="" width="26" height="26">TranferIt</span>{THEME_CONTROLS}</header><main>
<section class="empty"><h1>Liên kết chia sẻ không tồn tại hoặc đã hết hạn</h1><p style="margin-top:8px">Liên kết này đã hết hiệu lực sau khi máy chủ được làm mới hoặc tệp không còn tồn tại.</p></section>
</main></body></html>"#
    );
    (
        StatusCode::NOT_FOUND,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; img-src 'self'; script-src 'self'; base-uri 'none'; frame-ancestors 'none'"),
            (header::CACHE_CONTROL, "private, no-store"),
        ],
        html,
    )
        .into_response()
}

fn render_internal(
    path: &Path,
    base: &Path,
    shared_root_rel: &Path,
    share: &str,
    shared_token: Option<&str>,
    options: &Options,
    index: Option<&Index>,
) -> Response {
    let table = options.table;
    let normalized = normalize(&options.query);
    let terms: Vec<&str> = normalized.split_whitespace().collect();
    let searching = !terms.is_empty();
    let shared_base = if shared_root_rel.as_os_str().is_empty() {
        base.to_path_buf()
    } else {
        base.join(shared_root_rel)
    };
    let Ok(relative) = path.strip_prefix(&shared_base) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let Ok(index_relative) = path.strip_prefix(base) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let Ok(metadata) = fs::metadata(path) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let (snapshot, progress) = if searching {
        index.map_or((None, Progress::Idle), |index| index.lookup(base))
    } else {
        (None, Progress::Idle)
    };
    let (mut entries, limited, counts) = if searching {
        match &snapshot {
            Some(snapshot) => {
                let (entries, limited) = snapshot.search(index_relative, &terms);
                (entries, limited, Some(snapshot.counts(index_relative)))
            }
            None => (Vec::new(), false, None),
        }
    } else {
        let Ok(directory) = fs::read_dir(path) else {
            return StatusCode::FORBIDDEN.into_response();
        };
        let mut counts = Counts::default();
        let mut entries = Vec::new();
        for item in directory.flatten() {
            if let Some(entry) = Entry::read(&item.path(), base) {
                counts.add(entry.folder);
                entries.push(entry);
            }
        }
        (entries, false, Some(counts))
    };
    entries.sort_by_cached_key(|entry| (!entry.folder, entry.name.to_lowercase()));
    let view_query = if table { "?view=table" } else { "" };
    let (mut url, mut crumbs, mut title) = if let Some(token) = shared_token {
        let root_url = format!("/share/folder/{token}/");
        let root_label = shared_root_rel
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or(share)
            .to_owned();
        let escaped_root = escape(&root_label);
        let root_crumbs = format!("<a href=\"{root_url}{view_query}\">{escaped_root}</a>");
        (root_url, root_crumbs, root_label)
    } else {
        let root_url = format!("/{share}/");
        let root_crumbs =
            format!("<a href=\"/\">Chia sẻ</a><span>/</span><a href=\"{root_url}\">{share}</a>");
        (root_url, root_crumbs, share.to_owned())
    };
    for part in relative.iter() {
        let part = part.to_string_lossy();
        let _ = write!(url, "{}/", segment(&part));
        let label = escape(&part);
        let _ = write!(
            crumbs,
            "<span>/</span><a href=\"{url}{view_query}\">{label}</a>"
        );
        title = part.into_owned();
    }
    let title = escape(&title);
    let grid_selected = if table { "" } else { " aria-current=\"page\"" };
    let table_selected = if table { " aria-current=\"page\"" } else { "" };
    let total = entries.len();
    let query = escape(&options.query);
    let (grid_url, table_url) = if searching {
        let encoded = segment(&options.query);
        (
            format!("{url}?q={encoded}"),
            format!("{url}?view=table&amp;q={encoded}"),
        )
    } else {
        (url.clone(), format!("{url}?view=table"))
    };
    let table_field = if table {
        r#"<input type="hidden" name="view" value="table">"#
    } else {
        ""
    };
    let needs_index = searching && snapshot.is_none();
    let (pending, unavailable) = match progress {
        Progress::Working { paused: false, .. } => {
            (true, "Đang lập chỉ mục. Kết quả sẽ tự hiện khi sẵn sàng.")
        }
        Progress::Working { paused: true, .. } => (false, "Chỉ mục đang tạm dừng."),
        Progress::Failed(_) => (
            false,
            "Chưa thể lập chỉ mục. Thử cập nhật trong ứng dụng TranferIt.",
        ),
        _ => (false, "Chưa có chỉ mục tìm kiếm."),
    };
    let pending_attr = if pending { " data-index-pending" } else { "" };
    let count = if needs_index {
        unavailable.to_owned()
    } else if limited {
        format!("{total} kết quả đã tìm thấy. Hãy nhập cụ thể hơn để thu hẹp tìm kiếm.")
    } else if searching {
        format!("{total} kết quả")
    } else {
        format!("{total} mục")
    };
    let overview = counts.map_or_else(
        || ("—".to_owned(), "—".to_owned()),
        |counts| (counts.files.to_string(), counts.folders.to_string()),
    );
    let (file_count, folder_count) = overview;
    let folder_created = date(timestamp(metadata.created()));
    let folder_modified = date(timestamp(metadata.modified()));
    let can_share = shared_token.is_none();
    let brand_html = if can_share {
        format!(r#"<a class="brand" href="/"><img src="{ICON_PATH}" alt="" width="26" height="26">TranferIt</a>"#)
    } else {
        format!(r#"<span class="brand"><img src="{ICON_PATH}" alt="" width="26" height="26">TranferIt</span>"#)
    };
    let toolbar_share = if can_share {
        format!(r#"<button id="toolbar-share" type="button" class="share-btn toolbar-share" data-share-path="{url}">Chia sẻ</button>"#)
    } else {
        String::new()
    };
    let folder_share_block = if can_share {
        format!(
            r#"<div class="folder-share-wrap"><button id="folder-share" type="button" class="share-btn" data-share-path="{url}">Chia sẻ thư mục</button>
<div id="folder-share-result" class="share-result" hidden><input id="folder-share-url" type="text" readonly aria-label="Đường dẫn chia sẻ"><button id="folder-share-copy" type="button">Sao chép</button></div>
<p id="folder-share-status" class="share-status" aria-live="polite" hidden></p></div>"#
        )
    } else {
        String::new()
    };
    let file_share_button = if can_share {
        r#"<button id="selected-share" type="button" class="share-btn">Chia sẻ</button>"#
    } else {
        ""
    };
    let file_share_block = if can_share {
        r#"<div id="file-share-result" class="share-result" hidden><input id="file-share-url" type="text" readonly aria-label="Đường dẫn chia sẻ"><button id="file-share-copy" type="button">Sao chép</button></div>
<p id="file-share-status" class="share-status" aria-live="polite" hidden></p>"#
    } else {
        ""
    };
    let mut html = format!(
        r#"<!doctype html><html lang="vi"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1"><title>{title} · TranferIt</title>
<link rel="icon" href="{ICON_PATH}"><style>{STYLE}</style><script src="{SCRIPT_PATH}" defer></script></head>
<body><header>{brand_html}<span>Thư viện tài liệu</span>{THEME_CONTROLS}</header><main class="library-page">
<nav aria-label="Vị trí">{crumbs}</nav><section class="toolbar"><h1>{title}</h1>
<div class="toolbar-actions">{toolbar_share}<div class="views" aria-label="Chế độ hiển thị"><a href="{grid_url}"{grid_selected}>Lưới</a>
<a href="{table_url}"{table_selected}>Bảng</a></div></div></section>
<div class="library-layout">
<aside class="library-details" aria-label="Thông tin">
<section id="folder-panel" class="detail-card">
<h2>Thông tin thư mục</h2>
<form class="search" action="{url}" role="search">{table_field}
<label for="library-query">Tìm trong thư mục này</label>
<input id="library-query" type="search" name="q" value="{query}" maxlength="120" autocomplete="off" placeholder="Tên tệp hoặc thư mục con">
</form>
<dl id="folder-overview" class="detail-properties">
<div><dt>Tệp trực tiếp</dt><dd>{file_count}</dd></div>
<div><dt>Thư mục con trực tiếp</dt><dd>{folder_count}</dd></div>
<div><dt>Ngày tạo</dt><dd>{folder_created}</dd></div>
<div><dt>Cập nhật</dt><dd>{folder_modified}</dd></div>
</dl>
{folder_share_block}
</section>
<section id="file-panel" class="detail-card" hidden>
<div class="detail-heading"><h2>Thông tin tệp</h2><button id="clear-selection" type="button" aria-label="Bỏ chọn tệp" title="Bỏ chọn tệp">×</button></div>
<p id="selected-name"></p>
<dl class="detail-properties">
<div><dt>Loại</dt><dd id="selected-kind"></dd></div>
<div><dt>Kích thước</dt><dd id="selected-size"></dd></div>
<div><dt>Ngày tạo</dt><dd id="selected-created"></dd></div>
<div><dt>Cập nhật</dt><dd id="selected-modified"></dd></div>
</dl>
<div class="detail-actions"><a id="selected-download" download>Tải xuống</a><a id="selected-open" hidden>Mở PDF</a>{file_share_button}</div>
{file_share_block}
</section>
</aside>
<section aria-label="Tài liệu"><p id="search-status" aria-live="polite"{pending_attr}>{count}</p><div id="library-results">"#
    );
    if entries.is_empty() {
        if !needs_index {
            html.push_str(if searching {
                "<p class=\"empty\">Không tìm thấy mục phù hợp.</p>"
            } else {
                "<p class=\"empty\">Thư mục này chưa có tài liệu.</p>"
            });
        }
    } else {
        if table {
            html.push_str("<div class=\"table-wrap\"><table><thead><tr><th>Tên</th><th>Loại</th><th>Kích thước</th></tr></thead><tbody>");
        } else {
            html.push_str("<ul class=\"grid\">");
        }
        for entry in entries {
            let entry_rel = if shared_root_rel.as_os_str().is_empty() {
                entry.path.as_path()
            } else {
                let Ok(rel) = entry.path.strip_prefix(shared_root_rel) else {
                    continue;
                };
                rel
            };
            let mut href = if let Some(token) = shared_token {
                format!("/share/folder/{token}/")
            } else {
                format!("/{share}/")
            };
            for (index, component) in entry_rel.iter().enumerate() {
                if index > 0 {
                    href.push('/');
                }
                href.push_str(&segment(&component.to_string_lossy()));
            }
            if entry.folder {
                href.push('/');
                href.push_str(view_query);
            }
            let location = searching
                .then(|| entry.path.strip_prefix(index_relative).ok()?.parent())
                .flatten()
                .filter(|parent| !parent.as_os_str().is_empty())
                .map(|parent| {
                    let folder = parent
                        .iter()
                        .map(|name| name.to_string_lossy())
                        .collect::<Vec<_>>()
                        .join(" / ");
                    format!(
                        "<small class=\"result-location\">{}</small>",
                        escape(&folder)
                    )
                })
                .unwrap_or_default();
            let kind = if entry.folder {
                "Thư mục".to_owned()
            } else {
                Path::new(&entry.name)
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .filter(|ext| !ext.is_empty())
                    .map(|ext| ext.to_ascii_uppercase())
                    .unwrap_or_else(|| "Tệp".to_owned())
            };
            let name = escape(&entry.name);
            let kind = escape(&kind);
            let size = if entry.folder {
                "—".to_owned()
            } else {
                format_size(entry.size)
            };
            let selection = if entry.folder {
                String::new()
            } else {
                let created = date(entry.created);
                let modified = date(entry.modified);
                format!(
                    r#" data-file="{name}" data-kind="{kind}" data-size="{size}" data-created="{created}" data-modified="{modified}""#
                )
            };
            if table {
                let _ = write!(
                    html,
                    "<tr><td><a href=\"{href}\"{selection}>{name}</a>{location}</td><td>{kind}</td><td>{size}</td></tr>"
                );
            } else {
                let icon = if entry.folder {
                    "<span class=\"shelf-icon folder-icon\" aria-hidden=\"true\"></span>".to_owned()
                } else {
                    format!("<span class=\"shelf-icon book-icon\"><span>{kind}</span></span>")
                };
                let detail = if entry.folder { &kind } else { &size };
                let _ = write!(
                    html,
                    "<li><a href=\"{href}\"{selection}><span class=\"shelf\">{icon}</span><strong>{name}</strong><small>{detail}</small>{location}</a></li>"
                );
            }
        }
        html.push_str(if table {
            "</tbody></table></div>"
        } else {
            "</ul>"
        });
    }
    html.push_str("</div></section></div></main></body></html>");
    ([
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; img-src 'self'; script-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'"),
        (header::CACHE_CONTROL, "private, no-store"),
    ], html).into_response()
}

pub fn format_size(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = KIB * 1024;
    const GIB: u64 = MIB * 1024;
    if bytes >= GIB {
        format!("{:.1} GB", bytes as f64 / GIB as f64)
    } else if bytes >= MIB {
        format!("{:.1} MB", bytes as f64 / MIB as f64)
    } else if bytes >= KIB {
        format!("{:.1} KB", bytes as f64 / KIB as f64)
    } else {
        format!("{bytes} B")
    }
}

pub fn landing<'a>(
    shares: impl ExactSizeIterator<Item = (&'a str, crate::config::ShareKind, bool)>,
    table: bool,
    trust_page: Option<&str>,
) -> Response {
    use crate::config::ShareKind;
    let total = shares.len();
    let grid_current = if table { "" } else { " aria-current=\"page\"" };
    let table_current = if table { " aria-current=\"page\"" } else { "" };
    let trust = trust_page.map(|href| format!(
        r#"<a class="trust-link" href="{href}" aria-label="Cài chứng chỉ HTTPS" title="Cài chứng chỉ HTTPS"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 3 5 6v6c0 4 3.2 7 7 9 3.8-2 7-5 7-9V6l-7-3z"/><path d="m9 12 2 2 4-4"/></svg></a>"#
    )).unwrap_or_default();
    let mut html = format!(
        r#"<!doctype html><html lang="vi"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1"><title>TranferIt · Thư mục chia sẻ</title>
<link rel="icon" href="{ICON_PATH}"><style>{STYLE}</style><script src="{SCRIPT_PATH}" defer></script></head>
<body><header><a class="brand" href="/"><img src="{ICON_PATH}" alt="" width="26" height="26">TranferIt</a>{THEME_CONTROLS}{trust}</header><main>
<section class="toolbar"><div><h1>Thư mục chia sẻ</h1><p>{total} thư mục</p></div>
<div class="views" aria-label="Chế độ hiển thị"><a href="/"{grid_current}>Lưới</a>
<a href="/?view=table"{table_current}>Bảng</a></div></section>"#
    );
    if total == 0 {
        html.push_str("<p class=\"empty\">Chưa có thư mục được chia sẻ.</p>");
    } else {
        if table {
            html.push_str("<div class=\"table-wrap\"><table><thead><tr><th>Thư mục</th><th>Loại</th><th>Quyền</th></tr></thead><tbody>");
        } else {
            html.push_str("<ul class=\"share-grid\">");
        }
        for (name, kind, readonly) in shares {
            let href = format!("/{}/", segment(name));
            let name = escape(name);
            let kind = match kind {
                ShareKind::Media => "Media",
                ShareKind::Document => "Thư viện tài liệu",
                ShareKind::Sync => "Sync",
            };
            let access = if readonly {
                "Chỉ đọc"
            } else {
                "Đọc và ghi"
            };
            if table {
                let _ = write!(
                    html,
                    "<tr><td><a href=\"{href}\">{name}</a></td><td>{kind}</td><td>{access}</td></tr>"
                );
            } else {
                let _ = write!(
                    html,
                    "<li><a href=\"{href}\"><span class=\"folder-icon share-icon\" aria-hidden=\"true\"></span><strong>{name}</strong><small>{kind} · {access}</small></a></li>"
                );
            }
        }
        html.push_str(if table {
            "</tbody></table></div>"
        } else {
            "</ul>"
        });
    }
    html.push_str("</main></body></html>");
    ([
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; img-src 'self'; script-src 'self'; base-uri 'none'; frame-ancestors 'none'"),
        (header::CACHE_CONTROL, "private, no-store"),
    ], html).into_response()
}
