mod cloudflare_limits;
pub(crate) mod local_tls;
mod share_links;
mod sync_upload;
mod traffic;

use cloudflare_limits::{Denial, Limits};
use traffic::Traffic;
pub use traffic::TrafficTotals;

use crate::config::{Config, Language, Share, ShareKind};
use crate::library::index::{Catalog, Index};
use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    extract::{ConnectInfo, Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use axum_server::{Handle, tls_rustls::RustlsConfig};
use base64::{Engine, engine::general_purpose::STANDARD};
use dav_server::{DavHandler, DavMethodSet, davpath::DavPath, localfs::LocalFs, memls::MemLs};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::runtime::Runtime;

#[derive(Clone, Default)]
pub struct Log(Arc<Mutex<LogState>>);

#[derive(Default)]
struct LogState {
    entries: VecDeque<String>,
    language: Language,
}

impl Log {
    pub fn add(&self, message: impl std::fmt::Display) {
        if let Ok(mut inner) = self.0.lock() {
            let entries = &mut inner.entries;
            if entries.len() >= 250 {
                entries.pop_front();
            }
            entries.push_back(format!(
                "{}   {message}",
                local_timestamp(chrono::Local::now().fixed_offset())
            ));
        }
    }

    pub fn entries(&self) -> Vec<String> {
        self.0
            .lock()
            .map(|inner| inner.entries.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn clear(&self) {
        if let Ok(mut inner) = self.0.lock() {
            inner.entries.clear();
        }
    }

    pub fn language(&self) -> Language {
        self.0
            .lock()
            .map(|inner| inner.language)
            .unwrap_or_default()
    }

    pub fn set_language(&self, language: Language) {
        if let Ok(mut inner) = self.0.lock() {
            inner.language = language;
        }
    }
}

#[derive(Clone)]
struct Mounted {
    base: PathBuf,
    prefix: String,
    dav: DavHandler,
    readonly: bool,
    kind: ShareKind,
    index: Option<Arc<Index>>,
    sync_writes: Arc<tokio::sync::Mutex<()>>,
}

struct Service {
    root: DavHandler,
    shares: Arc<SharedFolders>,
    credentials: Vec<u8>,
    log: Log,
    transfers: crate::transfer::Transfers,
    screens: crate::screen::Shares,
    local_authority: Option<local_tls::setup::PublicAuthority>,
    share_links: share_links::Store,
}

fn local_timestamp(time: chrono::DateTime<chrono::FixedOffset>) -> String {
    let offset = time.offset().local_minus_utc();
    let minutes = offset.unsigned_abs() / 60;
    let sign = if offset < 0 { '-' } else { '+' };
    let (hours, rest) = (minutes / 60, minutes % 60);
    let zone = if rest == 0 {
        format!("UTC{sign}{hours}")
    } else {
        format!("UTC{sign}{hours}:{rest:02}")
    };
    format!("{} {zone}", time.format("%H:%M:%S"))
}

struct SharedFolders {
    mounts: Mutex<BTreeMap<String, Mounted>>,
    root: tempfile::TempDir,
    indexes: Catalog,
}

const SYNC_DOCUMENTS: &str = "Document";
const SYNC_CAMERA: &str = "Camera Upload";

pub fn prepare_sync_folder(base: &Path) -> Result<()> {
    {
        let name = SYNC_DOCUMENTS;
        let path = base.join(name);
        match fs::create_dir(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let info = fs::symlink_metadata(&path)?;
                ensure!(
                    info.is_dir() && !is_link(&info),
                    "{} must be a regular folder",
                    path.display()
                );
            }
            Err(error) => return Err(error).with_context(|| path.display().to_string()),
        }
    }
    Ok(())
}

fn is_sync_root(share: &Mounted, path: &Path) -> bool {
    share.kind == ShareKind::Sync
        && path.parent() == Some(share.base.as_path())
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case(SYNC_DOCUMENTS))
}

impl SharedFolders {
    fn add(&self, folder: &Share, lang: Language) -> Result<String> {
        let name = folder.name.trim().to_ascii_lowercase();
        ensure!(
            !name.is_empty()
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c)),
            "{}",
            lang.text(
                "Tên chia sẻ chỉ dùng chữ cái ASCII, số, dấu gạch ngang và gạch dưới",
                "Share names can use ASCII letters, digits, hyphens, and underscores"
            )
        );
        let base = fs::canonicalize(&folder.path).with_context(|| {
            format!(
                "{} {}",
                lang.text("Không tìm thấy thư mục", "Could not find folder"),
                folder.path.display()
            )
        })?;
        ensure!(
            base.is_dir(),
            "{}",
            lang.text(
                "Đường dẫn chia sẻ phải là thư mục",
                "The share path must be a folder"
            )
        );

        let prefix = format!("/{name}");
        let mut builder = DavHandler::builder()
            .filesystem(LocalFs::new(&base, false, false, false))
            .strip_prefix(&prefix)
            .read_buf_size(128 * 1024)
            .hide_symlinks(true)
            .autoindex(true);
        if folder.is_readonly() {
            builder = builder.methods(DavMethodSet::WEBDAV_RO);
        } else {
            builder = builder.locksystem(MemLs::new());
        }
        let mut mounts = self.mounts.lock().unwrap();
        ensure!(
            !mounts.contains_key(&name),
            "{} {name}",
            lang.text("Tên chia sẻ bị trùng", "Duplicate share name")
        );
        if folder.kind == ShareKind::Sync {
            prepare_sync_folder(&base)?;
        }
        fs::create_dir(self.root.path().join(&name))?;
        mounts.insert(
            name.clone(),
            Mounted {
                base,
                prefix,
                dav: builder.build_handler(),
                readonly: folder.is_readonly(),
                kind: folder.kind,
                sync_writes: Arc::default(),
                index: (folder.kind == ShareKind::Document)
                    .then(|| self.indexes.ensure(&folder.path)),
            },
        );
        Ok(name)
    }

    fn remove(&self, name: &str) -> Result<()> {
        let mut mounts = self.mounts.lock().unwrap();
        let removed = fs::remove_dir(self.root.path().join(name));
        if let Err(error) = removed {
            if error.kind() != std::io::ErrorKind::NotFound {
                return Err(error.into());
            }
        }
        mounts.remove(name);
        Ok(())
    }
}

pub fn is_link(info: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if info.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    info.file_type().is_symlink()
}

fn checked_path(share: &Mounted, url: &str) -> Option<PathBuf> {
    let mut path = DavPath::new(url).ok()?;
    let relative = path.as_bytes().strip_prefix(share.prefix.as_bytes())?;
    if !(relative.is_empty() || relative.starts_with(b"/")) {
        return None;
    }
    #[cfg(windows)]
    {
        let relative = std::str::from_utf8(relative).ok()?;
        if relative.split('/').any(|name| {
            let stem = name
                .split('.')
                .next()
                .unwrap_or_default()
                .trim_end()
                .to_ascii_uppercase();
            name.ends_with(['.', ' '])
                || name.contains(['\\', ':', '<', '>', '|', '?', '*', '"'])
                || matches!(
                    stem.as_str(),
                    "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
                )
                || stem
                    .strip_prefix("COM")
                    .or_else(|| stem.strip_prefix("LPT"))
                    .is_some_and(|s| {
                        matches!(
                            s,
                            "0" | "1"
                                | "2"
                                | "3"
                                | "4"
                                | "5"
                                | "6"
                                | "7"
                                | "8"
                                | "9"
                                | "¹"
                                | "²"
                                | "³"
                        )
                    })
        }) {
            return None;
        }
    }
    path.set_prefix(&share.prefix).ok()?;
    let mut absolute = share.base.clone();
    for component in path.as_rel_ospath().components() {
        let Component::Normal(part) = component else {
            return None;
        };
        if share.kind == ShareKind::Sync
            && part.to_str().is_some_and(|part| {
                part.to_ascii_lowercase()
                    .starts_with(sync_upload::STAGING_PREFIX)
            })
        {
            return None;
        }
        absolute.push(part);
        match fs::symlink_metadata(&absolute) {
            Ok(info) if is_link(&info) => return None,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    Some(absolute)
}

fn tree_has_no_links(root: &Path) -> std::io::Result<bool> {
    let mut pending = vec![root.to_owned()];
    while let Some(path) = pending.pop() {
        let info = match fs::symlink_metadata(&path) {
            Ok(info) => info,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && path == root => continue,
            Err(e) => return Err(e),
        };
        if is_link(&info) {
            return Ok(false);
        }
        if info.is_dir() {
            for entry in fs::read_dir(path)? {
                pending.push(entry?.path());
            }
        }
    }
    Ok(true)
}

fn client_device(headers: &axum::http::HeaderMap) -> String {
    let agent = headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let platform = [
        ("ipad", "iPad"),
        ("iphone", "iPhone"),
        ("ipod", "iPod"),
        ("android", "Android"),
        ("windows", "Windows"),
        ("macintosh", "Mac"),
        ("cros", "ChromeOS"),
        ("linux", "Linux"),
    ]
    .iter()
    .find_map(|(key, label)| agent.contains(key).then_some(*label));
    let model = ["x-device-name", "sec-ch-ua-model"].iter().find_map(|key| {
        let raw = headers.get(*key)?.to_str().ok()?.trim_matches(['"', ' ']);
        let value: String = raw.chars().filter(|c| !c.is_control()).take(64).collect();
        (!value.trim().is_empty()).then_some(value)
    });
    match (platform, model) {
        (Some(platform), Some(model)) if !platform.eq_ignore_ascii_case(&model) => {
            format!("{platform} ({model}) ")
        }
        (Some(platform), _) => format!("{platform} "),
        (None, Some(model)) => format!("{model} "),
        (None, None) => String::new(),
    }
}

async fn serve(
    State(state): State<Arc<Service>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    logged_response(&state, peer.ip(), crate::screen::Scope::Lan, request).await
}

async fn serve_cloudflare(
    State((state, limits)): State<(Arc<Service>, Arc<Limits>)>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    let client = request
        .headers()
        .get("cf-connecting-ip")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<IpAddr>().ok())
        .unwrap_or_else(|| peer.ip());
    let permit = match limits.admit(client, Instant::now()) {
        Ok(permit) => permit,
        Err(denial) => {
            if denial == Denial::Report {
                let message = state.log.language().text(
                    "Đã chạm giới hạn thiết bị hoặc yêu cầu (429)",
                    "Device or request limit reached (429)",
                );
                state
                    .log
                    .add(format_args!("Cloudflare Tunnel · {client} · {message}"));
            }
            return (
                StatusCode::TOO_MANY_REQUESTS,
                [
                    (header::RETRY_AFTER, "1"),
                    (header::CACHE_CONTROL, "private, no-store"),
                ],
                "Cloudflare sharing is busy. Try again shortly.",
            )
                .into_response();
        }
    };
    let path = percent_encoding::percent_decode_str(request.uri().path()).decode_utf8_lossy();
    let is_screen = path.starts_with(crate::screen::PREFIX);
    let mut response =
        if path.starts_with(crate::transfer::PREFIX) || path == crate::transfer::SCRIPT {
            StatusCode::NOT_FOUND.into_response()
        } else {
            logged_response(&state, client, crate::screen::Scope::Internet, request).await
        };
    let response_has_ranges = response.headers().contains_key(header::ACCEPT_RANGES);
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static(if is_screen || response_has_ranges {
            "private, no-store, no-transform"
        } else {
            "private, no-store"
        }),
    );
    permit.hold_while_sending(response)
}

async fn logged_response(
    state: &Service,
    peer: IpAddr,
    scope: crate::screen::Scope,
    request: Request,
) -> Response {
    let device = client_device(request.headers());
    let method = request.method().clone();
    let path = request.uri().path();
    let uri = if path.starts_with(crate::transfer::PREFIX) {
        crate::transfer::PREFIX.to_owned()
    } else if path.starts_with(crate::screen::PREFIX) {
        crate::screen::PREFIX.to_owned()
    } else {
        path.to_owned()
    };
    let response = respond(state, scope, request).await;
    state.log.add(format_args!(
        "{device}{}   {method} {uri}   {}",
        peer,
        response.status().as_u16()
    ));
    response
}

async fn respond(state: &Service, scope: crate::screen::Scope, request: Request) -> Response {
    let path = request.uri().path();
    if matches!(path, local_tls::setup::PAGE | local_tls::setup::CERT) {
        if scope == crate::screen::Scope::Lan
            && matches!(request.method().as_str(), "GET" | "HEAD")
            && let Some(authority) = &state.local_authority
        {
            return if path == local_tls::setup::PAGE {
                authority.page()
            } else {
                authority.download()
            };
        }
        return StatusCode::NOT_FOUND.into_response();
    }
    if path.starts_with(crate::screen::PREFIX) || path == crate::screen::SCRIPT {
        return state.screens.respond(request.method(), path, scope);
    }
    if request.uri().path().starts_with("/.") {
        if request.uri().path().starts_with(crate::transfer::PREFIX)
            || request.uri().path() == crate::transfer::SCRIPT
        {
            return state
                .transfers
                .respond(request, &state.log)
                .await
                .unwrap_or_else(|| StatusCode::NOT_FOUND.into_response());
        }
    }
    if request.uri().path() == crate::library::ICON_PATH
        && matches!(request.method().as_str(), "GET" | "HEAD")
    {
        return crate::library::icon();
    }
    if request.uri().path() == crate::library::SCRIPT_PATH
        && matches!(request.method().as_str(), "GET" | "HEAD")
    {
        return crate::library::script();
    }
    if let Some(rest) = path.strip_prefix("/share/").map(str::to_owned) {
        return handle_public_share(state, &rest, request).await;
    }
    let authenticated = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("basic"))
        .and_then(|(_, token)| STANDARD.decode(token).ok())
        .is_some_and(|decoded| bool::from(decoded.ct_eq(&state.credentials)));
    if !authenticated {
        return (
            StatusCode::UNAUTHORIZED,
            [(
                header::WWW_AUTHENTICATE,
                "Basic realm=\"MiniWebDAV\", charset=\"UTF-8\"",
            )],
        )
            .into_response();
    }
    let url = request.uri().path();
    if url == "/.tranferit-shares/" && request.method() == "GET" {
        #[derive(serde::Serialize)]
        struct ShareInfo<'a> {
            name: &'a str,
            kind: ShareKind,
            writable: bool,
        }
        let mounts = state.shares.mounts.lock().unwrap();
        let folders: Vec<_> = mounts
            .iter()
            .map(|(name, share)| ShareInfo {
                name,
                kind: share.kind,
                writable: !share.readonly,
            })
            .collect();
        return (
            [(header::CACHE_CONTROL, "private, no-store")],
            axum::Json(folders),
        )
            .into_response();
    }
    if url == "/.tranferit-share-link/" {
        return handle_create_share_link(state, scope, request).await;
    }
    if url == "/.tranferit-sync/" {
        if request.method() != "GET" {
            return (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "GET")]).into_response();
        }
        let folders: Vec<String> = state
            .shares
            .mounts
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, share)| share.kind == ShareKind::Sync)
            .map(|(name, _)| name.clone())
            .collect();
        return (
            [(header::CACHE_CONTROL, "private, no-store")],
            axum::Json(folders),
        )
            .into_response();
    }
    if url == "/" && request.method() == "GET" {
        let table = request
            .uri()
            .query()
            .is_some_and(|query| query.split('&').any(|item| item == "view=table"));
        return crate::library::landing(
            state
                .shares
                .mounts
                .lock()
                .unwrap()
                .iter()
                .map(|(name, share)| (name.as_str(), share.kind, share.readonly)),
            table,
            (scope == crate::screen::Scope::Lan && state.local_authority.is_some())
                .then_some(local_tls::setup::PAGE),
        );
    }
    if url == "/" || (url == "*" && request.method() == "OPTIONS") {
        return state.root.handle(request).await.into_response();
    }
    let name = url
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or_default();
    let mounted = state.shares.mounts.lock().unwrap().get(name).cloned();
    let Some(share) = mounted else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(source) = checked_path(&share, url) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let method = request.method().as_str();
    if (source == share.base || is_sync_root(&share, &source))
        && !matches!(method, "GET" | "HEAD" | "OPTIONS" | "PROPFIND")
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    if share.kind == ShareKind::Sync && method == "PUT" {
        return sync_upload::put(&share, source, request)
            .await
            .into_response();
    }
    let _sync_write = if share.kind == ShareKind::Sync
        && !matches!(method, "GET" | "HEAD" | "OPTIONS" | "PROPFIND")
    {
        Some(share.sync_writes.lock().await)
    } else {
        None
    };
    let document = share.kind == ShareKind::Document && matches!(method, "GET" | "HEAD");
    if document && method == "GET" && source.is_dir() {
        let options = crate::library::Options::parse(request.uri().query().unwrap_or_default());
        let base = share.base.clone();
        let name = name.to_owned();
        let index = share.index.clone();
        return tokio::task::spawn_blocking(move || {
            crate::library::render(&source, &base, &name, &options, index.as_deref())
        })
        .await
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }

    if !share.readonly && matches!(method, "COPY" | "MOVE" | "DELETE") {
        let destination = if let Some(destination) = request.headers().get("destination") {
            let path = destination
                .to_str()
                .ok()
                .and_then(|raw| raw.parse::<axum::http::Uri>().ok())
                .and_then(|dest| {
                    let same_host = dest.authority().is_none_or(|authority| {
                        request
                            .headers()
                            .get(header::HOST)
                            .and_then(|h| h.to_str().ok())
                            .is_some_and(|host| host.eq_ignore_ascii_case(authority.as_str()))
                    });
                    same_host
                        .then(|| checked_path(&share, dest.path()))
                        .flatten()
                });
            let Some(path) = path.filter(|path| *path != share.base && !is_sync_root(&share, path))
            else {
                return StatusCode::FORBIDDEN.into_response();
            };
            Some(path)
        } else {
            None
        };
        let allowed = tokio::task::spawn_blocking(move || {
            tree_has_no_links(&source).unwrap_or(false)
                && destination.is_none_or(|path| tree_has_no_links(&path).unwrap_or(false))
        })
        .await
        .unwrap_or(false);
        if !allowed {
            return StatusCode::FORBIDDEN.into_response();
        }
        return share.dav.handle(request).await.into_response();
    }
    let force_download = document
        && request.uri().query().is_some_and(|raw| {
            form_urlencoded::parse(raw.as_bytes())
                .any(|(key, value)| key == "download" && value == "1")
        });
    let attachment = document
        && source.is_file()
        && (force_download
            || !source
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf")));
    let mut response = share.dav.handle(request).await.into_response();
    if document && response.status().is_success() {
        response
            .headers_mut()
            .insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
        if attachment {
            response
                .headers_mut()
                .insert(header::CONTENT_DISPOSITION, "attachment".parse().unwrap());
        }
    }
    response
}

async fn handle_create_share_link(
    state: &Service,
    scope: crate::screen::Scope,
    request: Request,
) -> Response {
    if request.method() != "POST" {
        return (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "POST")]).into_response();
    }
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .unwrap_or("localhost")
        .to_owned();
    let proto = request
        .headers()
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .filter(|value| matches!(*value, "http" | "https"))
        .map(str::to_owned)
        .unwrap_or_else(|| {
            if scope == crate::screen::Scope::Internet || state.local_authority.is_some() {
                "https".to_owned()
            } else {
                "http".to_owned()
            }
        });
    #[derive(serde::Deserialize)]
    struct ShareLinkRequest {
        path: String,
    }
    #[derive(serde::Serialize)]
    struct ShareLinkResponse {
        token: String,
        kind: &'static str,
        path: String,
        url: String,
    }
    let Ok(bytes) = axum::body::to_bytes(request.into_body(), 16 * 1024).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(payload) = serde_json::from_slice::<ShareLinkRequest>(&bytes) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let target_url = if payload.path.starts_with('/') {
        payload.path
    } else {
        format!("/{}", payload.path)
    };
    let name = target_url
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or_default()
        .to_owned();
    let name = percent_encoding::percent_decode_str(&name)
        .decode_utf8_lossy()
        .into_owned();
    let Some(share) = state.shares.mounts.lock().unwrap().get(&name).cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(source) = checked_path(&share, &target_url) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let Ok(meta) = fs::symlink_metadata(&source) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if is_link(&meta) || !(meta.is_dir() || meta.is_file()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(rel_path) = source.strip_prefix(&share.base).map(Path::to_path_buf) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let is_dir = meta.is_dir();
    let Ok(token) = state.share_links.get_or_create(name, rel_path, is_dir) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let kind = if is_dir { "folder" } else { "file" };
    let share_path = format!("/share/{kind}/{token}");
    let url = format!("{proto}://{host}{share_path}");
    (
        [(header::CACHE_CONTROL, "private, no-store")],
        axum::Json(ShareLinkResponse {
            token,
            kind,
            path: share_path,
            url,
        }),
    )
        .into_response()
}

async fn handle_public_share(state: &Service, rest: &str, mut request: Request) -> Response {
    if !matches!(request.method().as_str(), "GET" | "HEAD") {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            [(header::ALLOW, "GET, HEAD")],
        )
            .into_response();
    }
    let query = request.uri().query().map(str::to_owned);
    let force_download = query.as_deref().is_some_and(|raw| {
        form_urlencoded::parse(raw.as_bytes())
            .any(|(key, value)| key == "download" && value == "1")
    });
    if let Some(token) = rest.strip_prefix("file/") {
        if token.is_empty() || token.contains('/') {
            return crate::library::shared_not_found();
        }
        let Some(entry) = state.share_links.lookup(token) else {
            return crate::library::shared_not_found();
        };
        if entry.is_dir {
            return crate::library::shared_not_found();
        }
        let Some(share) = state
            .shares
            .mounts
            .lock()
            .unwrap()
            .get(&entry.share_name)
            .cloned()
        else {
            return crate::library::shared_not_found();
        };
        let mut internal_url = format!("/{}", crate::library::segment(&entry.share_name));
        for component in entry.rel_path.iter() {
            internal_url.push('/');
            internal_url.push_str(&crate::library::segment(&component.to_string_lossy()));
        }
        let Some(source) = checked_path(&share, &internal_url) else {
            return crate::library::shared_not_found();
        };
        if !fs::symlink_metadata(&source).is_ok_and(|meta| meta.is_file() && !is_link(&meta)) {
            return crate::library::shared_not_found();
        }
        let new_uri_str = match query.as_deref() {
            Some(q) => format!("{internal_url}?{q}"),
            None => internal_url,
        };
        let Ok(new_uri) = new_uri_str.parse::<axum::http::Uri>() else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        *request.uri_mut() = new_uri;
        let mut response = share.dav.handle(request).await.into_response();
        if response.status().is_success() {
            response
                .headers_mut()
                .insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
            if force_download {
                response
                    .headers_mut()
                    .insert(header::CONTENT_DISPOSITION, "attachment".parse().unwrap());
            }
        }
        return response;
    }
    if let Some(folder_rest) = rest.strip_prefix("folder/") {
        let (token, subpath) = match folder_rest.split_once('/') {
            Some((token, subpath)) => (token, subpath),
            None => (folder_rest, ""),
        };
        if token.is_empty() {
            return crate::library::shared_not_found();
        }
        let Some(entry) = state.share_links.lookup(token) else {
            return crate::library::shared_not_found();
        };
        if !entry.is_dir {
            return crate::library::shared_not_found();
        }
        let Some(share) = state
            .shares
            .mounts
            .lock()
            .unwrap()
            .get(&entry.share_name)
            .cloned()
        else {
            return crate::library::shared_not_found();
        };
        let mut internal_url = format!("/{}", crate::library::segment(&entry.share_name));
        for component in entry.rel_path.iter() {
            internal_url.push('/');
            internal_url.push_str(&crate::library::segment(&component.to_string_lossy()));
        }
        if !subpath.is_empty() {
            internal_url.push('/');
            internal_url.push_str(subpath);
        }
        let Some(source) = checked_path(&share, &internal_url) else {
            return StatusCode::FORBIDDEN.into_response();
        };
        let shared_root = if entry.rel_path.as_os_str().is_empty() {
            share.base.clone()
        } else {
            share.base.join(&entry.rel_path)
        };
        if source.strip_prefix(&shared_root).is_err() {
            return StatusCode::FORBIDDEN.into_response();
        }
        let Ok(meta) = fs::symlink_metadata(&source) else {
            return crate::library::shared_not_found();
        };
        if is_link(&meta) || !(meta.is_dir() || meta.is_file()) {
            return StatusCode::FORBIDDEN.into_response();
        }
        if meta.is_dir() {
            if request.method() == "HEAD" {
                return (
                    StatusCode::OK,
                    [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                )
                    .into_response();
            }
            let options = crate::library::Options::parse(query.as_deref().unwrap_or_default());
            let base = share.base.clone();
            let rel_path = entry.rel_path;
            let share_name = entry.share_name;
            let token_owned = token.to_owned();
            let index = share.index.clone();
            return tokio::task::spawn_blocking(move || {
                crate::library::render_shared(
                    &source,
                    &base,
                    &rel_path,
                    &share_name,
                    &token_owned,
                    &options,
                    index.as_deref(),
                )
            })
            .await
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }
        let new_uri_str = match query.as_deref() {
            Some(q) => format!("{internal_url}?{q}"),
            None => internal_url,
        };
        let Ok(new_uri) = new_uri_str.parse::<axum::http::Uri>() else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        *request.uri_mut() = new_uri;
        let mut response = share.dav.handle(request).await.into_response();
        if response.status().is_success() {
            response
                .headers_mut()
                .insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
            if force_download {
                response
                    .headers_mut()
                    .insert(header::CONTENT_DISPOSITION, "attachment".parse().unwrap());
            }
        }
        return response;
    }
    crate::library::shared_not_found()
}

struct Mdns {
    daemon: mdns_sd::ServiceDaemon,
    service: String,
}

impl Mdns {
    fn info(hostname: &str, port: u16, https: bool) -> Result<mdns_sd::ServiceInfo> {
        let kind = if https {
            "_webdavs._tcp.local."
        } else {
            "_webdav._tcp.local."
        };
        let instance = hostname.strip_suffix(".local").unwrap_or(hostname);
        Ok(mdns_sd::ServiceInfo::new(
            kind,
            instance,
            &format!("{hostname}."),
            "",
            port,
            &[("path", "/")][..],
        )?
        .enable_addr_auto())
    }

    fn register(
        hostname: &str,
        port: u16,
        https: bool,
        runtime: &Runtime,
        log: Log,
    ) -> Result<Self> {
        let info = Self::info(hostname, port, https)?;
        let registration = Self {
            daemon: mdns_sd::ServiceDaemon::new()?,
            service: info.get_fullname().to_owned(),
        };
        registration
            .daemon
            .disable_interface(mdns_sd::IfKind::IPv6)?;
        registration
            .daemon
            .disable_interface(mdns_sd::IfKind::LoopbackV4)?;
        registration.daemon.set_ip_check_interval(5)?;
        let events = registration.daemon.monitor()?;
        registration.daemon.register(info)?;
        runtime.spawn(async move {
            while let Ok(event) = events.recv_async().await {
                match event {
                    mdns_sd::DaemonEvent::NameChange(change) => log.add(format_args!(
                        "mDNS · {} {} → {} ({})",
                        log.language().text("Trùng tên", "Name conflict"),
                        change.original,
                        change.new_name,
                        change.intf_name
                    )),
                    mdns_sd::DaemonEvent::Error(error) => log.add(format_args!("mDNS: {error}")),
                    _ => {}
                }
            }
        });
        Ok(registration)
    }
}

impl Drop for Mdns {
    fn drop(&mut self) {
        let _ = self.daemon.unregister(&self.service);
        let _ = self.daemon.shutdown();
    }
}

pub struct Server {
    pub addr: SocketAddr,
    handle: Handle<SocketAddr>,
    _mdns: Option<Mdns>,
    shares: Arc<SharedFolders>,
    share_slots: Vec<Option<String>>,
    log: Log,
    service: Arc<Service>,
    pub finished: mpsc::Receiver<Result<()>>,
    pub transfers: crate::transfer::Transfers,
    pub screens: crate::screen::Shares,
    traffic: Traffic,
    certificate_setup: Option<local_tls::setup::Listener>,
    certificate_ips: Option<Vec<Ipv4Addr>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Server {
    pub fn start(
        config: &Config,
        runtime: &Runtime,
        log: Log,
        received: Option<mpsc::Sender<PathBuf>>,
        indexes: Catalog,
    ) -> Result<Self> {
        let lang = config.language;
        log.set_language(lang);
        let hostname = config.hostname()?;
        let port = config.port.trim().parse::<u16>().context(lang.text(
            "Cổng phải là số từ 1 đến 65535",
            "The port must be a number from 1 to 65535",
        ))?;
        ensure!(
            port != 0,
            "{}",
            lang.text(
                "Cổng phải nằm trong khoảng 1–65535",
                "The port must be between 1 and 65535"
            )
        );
        ensure!(
            !config.user.trim().is_empty()
                && !config.user.contains(':')
                && !config.password.is_empty(),
            "{}",
            lang.text(
                "Nhập tên đăng nhập (không có dấu :) và mật khẩu",
                "Enter a username without a colon and a password"
            )
        );
        let shares = Arc::new(SharedFolders {
            root: tempfile::tempdir()?,
            mounts: Mutex::default(),
            indexes,
        });
        let share_slots = config
            .folders
            .iter()
            .map(|folder| {
                if folder.paused {
                    return None;
                }
                match shares.add(folder, lang) {
                    Ok(name) => Some(name),
                    Err(error) => {
                        log.add(format_args!(
                            "{} {} ({}): {error:#}",
                            lang.text("Bỏ qua thư mục chia sẻ", "Skipped shared folder"),
                            folder.name,
                            folder.path.display(),
                        ));
                        None
                    }
                }
            })
            .collect();
        let certificate_ips = config
            .https
            .then(|| if config.lan { lan_ipv4s() } else { Vec::new() });
        let (tls, local_authority) = if let Some(ips) = &certificate_ips {
            let _ = rustls::crypto::ring::default_provider().install_default();
            let (cert, key, authority) =
                local_tls::issue(ips, hostname.as_deref()).context(lang.text(
                    "Không tạo được chứng chỉ mã hóa cục bộ",
                    "Could not create a local encryption certificate",
                ))?;
            let tls = runtime
                .block_on(RustlsConfig::from_pem(cert, key))
                .context(lang.text(
                    "Không tải được chứng chỉ mã hóa cục bộ",
                    "Could not load the local encryption certificate",
                ))?;
            (Some(tls), Some(authority))
        } else {
            (None, None)
        };
        let ip = if config.lan {
            Ipv4Addr::UNSPECIFIED
        } else {
            Ipv4Addr::LOCALHOST
        };
        let listener = TcpListener::bind((ip, port)).context(lang.text(
            "Không thể mở cổng đã chọn",
            "Could not open the selected port",
        ))?;
        let addr = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let mdns = hostname.as_deref().and_then(|name| {
            match Mdns::register(name, port, config.https, runtime, log.clone()) {
                Ok(mdns) => Some(mdns),
                Err(error) => {
                    log.add(format_args!(
                        "mDNS · {}: {error:#}",
                        lang.text(
                            "Không đăng ký được tên .local. Hãy dùng địa chỉ IP",
                            "Could not register the .local hostname. Use the IP address",
                        )
                    ));
                    None
                }
            }
        });
        let root = DavHandler::builder()
            .filesystem(LocalFs::new(shares.root.path(), false, false, false))
            .autoindex(true)
            .methods(DavMethodSet::WEBDAV_RO)
            .build_handler();
        let certificate_setup = local_authority.as_ref().and_then(|authority| {
            let setup_port = port.checked_add(1).unwrap_or(port - 1);
            match local_tls::setup::Listener::start(ip, setup_port, authority.clone(), runtime) {
                Ok(setup) => Some(setup),
                Err(error) => {
                    let message = lang.text(
                        "Không mở được trang cài chứng chỉ",
                        "Could not start the certificate setup page",
                    );
                    log.add(format_args!("{message}: {error}"));
                    None
                }
            }
        });
        let transfers = crate::transfer::Transfers::new(received);
        let screens = crate::screen::Shares::default();
        let state = Arc::new(Service {
            transfers: transfers.clone(),
            screens: screens.clone(),
            root,
            shares: shares.clone(),
            log: log.clone(),
            credentials: format!("{}:{}", config.user, config.password).into_bytes(),
            local_authority,
            share_links: share_links::Store::default(),
        });
        let router = Router::new().fallback(serve).with_state(state.clone());
        let handle = Handle::new();
        let server_handle = handle.clone();
        let traffic = Traffic::default();
        let acceptor = traffic.clone();
        let (sender, finished) = mpsc::channel();
        runtime.spawn(async move {
            let result = async {
                if let Some(tls) = tls {
                    axum_server::from_tcp_rustls(listener, tls)?
                        .map(|tls| tls.acceptor(acceptor))
                        .handle(server_handle)
                        .serve(router.into_make_service_with_connect_info::<SocketAddr>())
                        .await?;
                } else {
                    axum_server::from_tcp(listener)?
                        .acceptor(acceptor)
                        .handle(server_handle)
                        .serve(router.into_make_service_with_connect_info::<SocketAddr>())
                        .await?;
                }
                Ok(())
            }
            .await;
            let _ = sender.send(result);
        });
        log.add(format_args!(
            "{} {addr}",
            lang.text("Máy chủ đang lắng nghe tại", "Server listening at")
        ));
        Ok(Self {
            addr,
            handle,
            _mdns: mdns,
            shares,
            share_slots,
            log,
            service: state,
            finished,
            transfers,
            screens,
            traffic,
            certificate_setup,
            certificate_ips,
        })
    }

    pub fn lan_ipv4(&self) -> Result<Ipv4Addr> {
        let lang = self.log.language();
        let mut addresses = lan_ipv4s().into_iter().peekable();
        anyhow::ensure!(
            addresses.peek().is_some(),
            "{}",
            lang.text(
                "Không tìm thấy địa chỉ IPv4 trong mạng LAN.",
                "No LAN IPv4 address is available.",
            )
        );
        addresses
            .find(|ip| {
                self.certificate_ips
                    .as_ref()
                    .is_none_or(|ips| ips.contains(ip))
            })
            .context(lang.text(
                "IP mạng LAN đã đổi. Hãy làm mới máy chủ để cập nhật chứng chỉ HTTPS.",
                "The LAN IP changed. Restart the server to update its HTTPS certificate.",
            ))
    }

    pub fn cloudflare_origin(
        &self,
        runtime: &Runtime,
        port: u16,
        devices: u16,
    ) -> Result<CloudflareOrigin> {
        let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        let addr = socket.local_addr()?;
        socket.set_nonblocking(true)?;
        let limits = Limits::new(devices);
        let router = Router::new()
            .fallback(serve_cloudflare)
            .with_state((self.service.clone(), limits.clone()));
        let handle = Handle::new();
        let server_handle = handle.clone();
        let acceptor = self.traffic.clone();
        let log = self.log.clone();
        let server = {
            let _entered = runtime.enter();
            axum_server::from_tcp(socket)?
        };
        runtime.spawn(async move {
            if let Err(error) = server
                .acceptor(acceptor)
                .handle(server_handle)
                .serve(router.into_make_service_with_connect_info::<SocketAddr>())
                .await
            {
                log.add(format_args!("Cloudflare Tunnel · {error}"));
            }
        });
        Ok(CloudflareOrigin {
            addr,
            handle,
            limits,
        })
    }

    pub fn traffic_totals(&self) -> TrafficTotals {
        self.traffic.totals()
    }

    pub fn certificate_setup(&self) -> Option<(Option<u16>, &str)> {
        let authority = self.service.local_authority.as_ref()?;
        Some((
            self.certificate_setup
                .as_ref()
                .map(|setup| setup.addr.port()),
            authority.fingerprint(),
        ))
    }

    #[cfg(windows)]
    pub fn trust_local_https(&self) -> Result<()> {
        self.service
            .local_authority
            .as_ref()
            .context("Local HTTPS is not running")?
            .trust_on_windows()
    }

    pub fn share_active(&self, index: usize) -> bool {
        self.share_slots.get(index).is_some_and(Option::is_some)
    }

    pub fn add_share(&mut self, folder: &Share, lang: Language) -> Result<()> {
        let name = self.shares.add(folder, lang)?;
        self.log.add(format_args!(
            "{} /{name}",
            lang.text("Đã chia sẻ", "Shared")
        ));
        self.share_slots.push(Some(name));
        Ok(())
    }

    pub fn set_share_paused(
        &mut self,
        index: usize,
        folder: &Share,
        paused: bool,
        lang: Language,
    ) -> Result<()> {
        let slot = &mut self.share_slots[index];
        if paused {
            if let Some(name) = slot {
                self.shares.remove(name)?;
            }
            *slot = None;
        } else if slot.is_none() {
            *slot = Some(self.shares.add(folder, lang)?);
        }
        Ok(())
    }

    pub fn remove_share(&mut self, index: usize, lang: Language) -> Result<()> {
        if let Some(name) = &self.share_slots[index] {
            self.shares.remove(name)?;
            self.log.add(format_args!(
                "{} /{name}",
                lang.text("Đã bỏ chia sẻ", "Unshared")
            ));
        }
        self.share_slots.remove(index);
        Ok(())
    }

    pub fn stop(&self) {
        if let Some(setup) = &self.certificate_setup {
            setup.stop();
        }
        self.transfers.revoke();
        self.screens.stop(None);
        self.handle.graceful_shutdown(Some(Duration::from_secs(2)));
    }
}

pub struct CloudflareOrigin {
    pub addr: SocketAddr,
    handle: Handle<SocketAddr>,
    limits: Arc<Limits>,
}

impl CloudflareOrigin {
    pub fn set_device_limit(&self, devices: u16) {
        self.limits.set_devices(devices);
    }
}

impl Drop for CloudflareOrigin {
    fn drop(&mut self) {
        self.handle.shutdown();
    }
}

pub fn local_ip() -> Option<Ipv4Addr> {
    lan_ipv4s().into_iter().next()
}

fn lan_ipv4s() -> Vec<Ipv4Addr> {
    let preferred = route_ipv4();
    let Ok(interfaces) = if_addrs::get_if_addrs() else {
        return preferred.into_iter().collect();
    };
    let mut addresses: Vec<_> = interfaces
        .into_iter()
        .filter(|iface| iface.is_oper_up() && !iface.is_p2p())
        .filter_map(|iface| match iface.ip() {
            IpAddr::V4(ip) if usable_ipv4(ip) => Some(ip),
            _ => None,
        })
        .collect();
    addresses.sort_unstable_by_key(|ip| (!ip.is_private(), Some(*ip) != preferred, *ip));
    addresses.dedup();
    addresses
}

fn usable_ipv4(ip: Ipv4Addr) -> bool {
    !ip.is_unspecified() && !ip.is_loopback() && !ip.is_link_local() && !ip.is_multicast()
}

fn route_ipv4() -> Option<Ipv4Addr> {
    let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if usable_ipv4(ip) => Some(ip),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn skips_missing_shares_and_updates_http_routes_while_running() -> Result<()> {
        let runtime = Runtime::new()?;
        let fixture = tempfile::tempdir()?;
        let shared = Share {
            name: "documents".into(),
            path: fixture.path().into(),
            kind: ShareKind::Document,
            ..Share::default()
        };
        let duplicate = Share {
            name: "later".into(),
            path: fixture.path().join("missing"),
            ..shared.clone()
        };
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        drop(listener);
        let config = Config {
            port: port.to_string(),
            user: "admin".into(),
            password: "test".into(),
            folders: vec![
                duplicate,
                shared.clone(),
                Share {
                    name: "archived".into(),
                    paused: true,
                    ..shared.clone()
                },
            ],
            ..Config::default()
        };
        let log = Log::default();
        let mut server = Server::start(&config, &runtime, log.clone(), None, Default::default())?;
        let addr = server.addr;
        let request = move |path: &str| -> Result<String> {
            let mut stream = std::net::TcpStream::connect(addr)?;
            stream.set_read_timeout(Some(Duration::from_secs(5)))?;
            write!(
                stream,
                "GET {path} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Basic YWRtaW46dGVzdA==\r\nUser-Agent: iPhone\r\nX-Device-Name: TestPhone\r\nConnection: close\r\n\r\n"
            )?;
            let mut result = String::new();
            stream.read_to_string(&mut result)?;
            Ok(result)
        };

        assert!(!server.share_active(0));
        assert!(server.share_active(1));
        assert!(!server.share_active(2));
        assert!(request("/later/")?.starts_with("HTTP/1.1 404"));
        assert!(request("/archived/")?.starts_with("HTTP/1.1 404"));
        assert!(request("/documents/")?.contains("Thư viện tài liệu"));
        assert!(request("/documents/")?.contains("· TranferIt</title>"));
        assert!(request("/")?.contains("<title>TranferIt ·"));

        let origin = server.cloudflare_origin(&runtime, 0, config.cloudflare_device_limit())?;
        let read_public = || {
            runtime.block_on(async {
                Ok::<_, anyhow::Error>(
                    reqwest::Client::builder()
                        .no_proxy()
                        .timeout(Duration::from_secs(3))
                        .build()?
                        .get(format!("http://{}/documents/", origin.addr))
                        .basic_auth("admin", Some("test"))
                        .send()
                        .await?
                        .status(),
                )
            })
        };
        assert_eq!(read_public()?, StatusCode::OK);
        server.set_share_paused(1, &shared, true, Language::English)?;
        assert!(!server.share_active(1));
        assert!(!request("/")?.contains("/documents/"));
        assert!(request("/documents/")?.starts_with("HTTP/1.1 404"));
        assert_eq!(read_public()?, StatusCode::NOT_FOUND);
        server.set_share_paused(1, &shared, false, Language::English)?;
        assert!(server.share_active(1));
        assert!(request("/documents/")?.starts_with("HTTP/1.1 200"));
        assert_eq!(read_public()?, StatusCode::OK);

        let later = Share {
            name: "later".into(),
            ..shared
        };
        server.add_share(&later, Language::English)?;
        server.remove_share(0, Language::English)?;
        assert!(request("/later/")?.starts_with("HTTP/1.1 200"));
        server.remove_share(2, Language::English)?;
        assert!(request("/later/")?.starts_with("HTTP/1.1 404"));
        assert!(fixture.path().is_dir());

        let entries = log.entries().join("\n");
        assert!(entries.contains("Bỏ qua thư mục chia sẻ later"));
        assert!(!entries.contains("Bỏ qua thư mục chia sẻ archived"));
        assert!(entries.contains("iPhone (TestPhone) 127.0.0.1   GET /later/   200"));
        Ok(())
    }

    #[test]
    fn cloudflare_origin_preserves_authentication_ranges_and_public_read_only_access() -> Result<()>
    {
        let runtime = Runtime::new()?;
        let files = tempfile::tempdir()?;
        let audio: Vec<u8> = (0..384 * 1024).map(|offset| (offset % 251) as u8).collect();
        fs::write(files.path().join("test audio.wav"), &audio)?;
        let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = socket.local_addr()?.port().to_string();
        drop(socket);
        let config = Config {
            port,
            user: "guest".into(),
            password: "test".into(),
            folders: vec![
                Share {
                    name: "media".into(),
                    path: files.path().into(),
                    readonly: true,
                    ..Share::default()
                },
                Share {
                    name: "sync".into(),
                    path: files.path().into(),
                    kind: ShareKind::Sync,
                    ..Share::default()
                },
            ],
            ..Config::default()
        };
        let server = Server::start(&config, &runtime, Log::default(), None, Default::default())?;
        let origin = server.cloudflare_origin(&runtime, 0, config.cloudflare_device_limit())?;
        assert!(origin.addr.ip().is_loopback());
        runtime.block_on(async {
            let client = reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(3))
                .build()?;
            let url = format!("http://{}/media/test%20audio.wav", origin.addr);
            assert_eq!(client.get(&url).send().await?.status(), 401);
            let response = client
                .get(&url)
                .basic_auth("guest", Some("test"))
                .header(header::RANGE, "bytes=0-1")
                .send()
                .await?;
            assert_eq!(response.status(), 206);
            assert_eq!(
                response.headers()[header::CONTENT_RANGE],
                format!("bytes 0-1/{}", audio.len())
            );
            assert_eq!(
                response.headers()[header::CACHE_CONTROL],
                "private, no-store, no-transform"
            );
            assert_eq!(response.bytes().await?.as_ref(), &audio[..2]);
            let response = client
                .get(&url)
                .basic_auth("guest", Some("test"))
                .header(header::RANGE, "bytes=2-")
                .send()
                .await?;
            assert_eq!(response.status(), 206);
            assert_eq!(response.headers()[header::ACCEPT_RANGES], "bytes");
            assert_eq!(
                response.headers()[header::CONTENT_LENGTH],
                (audio.len() - 2).to_string()
            );
            assert_eq!(response.bytes().await?.as_ref(), &audio[2..]);
            assert_eq!(
                client
                    .put(&url)
                    .basic_auth("guest", Some("test"))
                    .body("bad")
                    .send()
                    .await?
                    .status(),
                405
            );
            for path in ["/.transfer/token", "/%2etransfer/token", "/.transfer.js"] {
                assert_eq!(
                    client
                        .get(format!("http://{}{path}", origin.addr))
                        .send()
                        .await?
                        .status(),
                    404
                );
            }
            let sync_list = format!("http://{}/.tranferit-sync/", origin.addr);
            let upload = format!("http://{}/sync/Document/new.txt", origin.addr);
            let credentials =
                |request: reqwest::RequestBuilder| request.basic_auth("guest", Some("test"));
            assert_eq!(client.get(&sync_list).send().await?.status(), 401);
            assert_eq!(
                credentials(client.get(sync_list))
                    .send()
                    .await?
                    .text()
                    .await?,
                "[\"sync\"]"
            );
            assert_eq!(client.put(&upload).body("abc").send().await?.status(), 401);
            assert_eq!(
                credentials(client.put(&upload))
                    .body("abc")
                    .send()
                    .await?
                    .status(),
                201
            );
            assert_eq!(
                credentials(client.delete(upload)).send().await?.status(),
                405
            );
            assert_eq!(
                credentials(client.put(&url))
                    .body("bad")
                    .send()
                    .await?
                    .status(),
                405
            );
            let camera = format!("http://{}/sync/Camera%20Upload/", origin.addr);
            let mkcol = reqwest::Method::from_bytes(b"MKCOL")?;
            assert_eq!(
                credentials(client.request(mkcol, camera))
                    .send()
                    .await?
                    .status(),
                201
            );
            assert_eq!(fs::read(files.path().join("test audio.wav"))?, audio);
            Ok(())
        })
    }

    #[test]
    fn formats_local_clock_and_fractional_utc_offsets() -> Result<()> {
        let local = chrono::DateTime::parse_from_rfc3339("2026-10-01T21:02:02+07:00")?;
        assert_eq!(local_timestamp(local), "21:02:02 UTC+7");
        let local = chrono::DateTime::parse_from_rfc3339("2026-10-01T15:31:12-03:30")?;
        assert_eq!(local_timestamp(local), "15:31:12 UTC-3:30");
        Ok(())
    }
}
