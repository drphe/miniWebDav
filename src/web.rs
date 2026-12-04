use crate::{
    State,
    catalog::{self, ListQuery, Metadata, Record},
    metadata,
};
use anyhow::{Context, Result};
use axum::{
    Extension, Form, Json, Router,
    body::{Body, Bytes},
    extract::{ConnectInfo, DefaultBodyLimit, Multipart, Path, Query, Request, State as AppState},
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{delete, get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{BufReader, Read},
    net::SocketAddr,
    path::{Path as FsPath, PathBuf},
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::io::AsyncWriteExt;
use tokio_stream::{StreamExt, wrappers::ReceiverStream};
use tower_http::services::{ServeDir, ServeFile};
use zip::ZipArchive;

const MAX_UPLOAD: u64 = 500 * 1024 * 1024;

type Http<T> = std::result::Result<T, Error>;
pub struct Error(StatusCode, String);

impl Error {
    fn bad(message: impl Into<String>) -> Self {
        Self(StatusCode::BAD_REQUEST, message.into())
    }
    fn missing() -> Self {
        Self(StatusCode::NOT_FOUND, "Không tìm thấy sách hoặc tệp".into())
    }
    fn busy() -> Self {
        Self(
            StatusCode::SERVICE_UNAVAILABLE,
            "Máy chủ đang bận. Vui lòng thử lại.".into(),
        )
    }
}
impl From<anyhow::Error> for Error {
    fn from(err: anyhow::Error) -> Self {
        eprintln!("Lỗi yêu cầu: {err:#}");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Máy chủ không thể xử lý yêu cầu này.".into(),
        )
    }
}
impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Self {
        anyhow::Error::from(err).into()
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = if self.0 == StatusCode::SERVICE_UNAVAILABLE {
            "busy"
        } else {
            "error"
        };
        (
            self.0,
            Json(json!({"success":false,"status":status,"message":self.1})),
        )
            .into_response()
    }
}

pub struct Templates {
    index: String,
    login: String,
    pdf: String,
    epub: String,
    kindle: String,
    editor: String,
    unzip: String,
    manage: String,
}
impl Templates {
    pub fn load(web: &FsPath) -> Result<Self> {
        let read = |name: &str| {
            let file = web.join("pages").join(name);
            std::fs::read_to_string(&file)
                .with_context(|| format!("Không đọc được {}", file.display()))
        };
        Ok(Self {
            index: read("index.html")?,
            login: read("login.html")?,
            pdf: read("pdf_viewer.html")?,
            epub: read("epub_viewer.html")?,
            kindle: read("kindle_viewer.html")?,
            editor: read("editor.html")?,
            unzip: read("unzip.html")?,
            manage: read("manage.html")?,
        })
    }
}

pub fn router(state: Arc<State>, web: &FsPath) -> Router {
    let mut router = Router::new()
        .route("/", get(home))
        .route("/set-password", post(login))
        .route("/manifest.json", get(manifest))
        .route("/system/info/public", get(system_info))
        .route("/api/check_ready", get(ready))
        .route("/api/books", get(books).post(viewed))
        .route("/api/folders", get(folders))
        .route("/cover/{id}", get(cover))
        .route("/read/{id}", get(read_book))
        .route("/download/{id}", get(download))
        .route("/Items/{id}/Download", get(download))
        .route("/api/book/{id}/download", get(download))
        .route("/listen/{id}", get(listen))
        .route("/unzip/{id}", get(unzip))
        .route("/read_archive/{id}", get(read_archive))
        .route("/api/archive/{id}/list", get(archive_list))
        .route("/api/archive/{id}/file", get(archive_file))
        .route("/editor/{id}", get(editor))
        .route(
            "/api/save/{id}",
            post(save_metadata).layer(DefaultBodyLimit::max(9 * 1024 * 1024)),
        )
        .route("/api/copy_metadata/{id}", post(copy_metadata))
        .route("/api/delete/{id}", delete(delete_book).post(delete_book))
        .route(
            "/api/upload_single",
            post(upload).layer(DefaultBodyLimit::max((MAX_UPLOAD + 1024 * 1024) as usize)),
        )
        .route("/log", get(manage))
        .route("/api/logs/live", get(logs))
        .route("/api/library/list", get(libraries))
        .route("/api/admin/index", post(index))
        .route("/api/system/status", get(status));
    for name in ["css", "js", "fonts"] {
        router = router.nest_service(&format!("/{name}"), ServeDir::new(web.join(name)));
    }
    for name in [
        "icon.ico",
        "logo128x128.png",
        "logo512x512.png",
        "loading.gif",
    ] {
        router = router.route_service(&format!("/{name}"), ServeFile::new(web.join(name)));
    }
    router
        .layer(middleware::from_fn_with_state(state.clone(), auth))
        .with_state(state)
}

fn same_origin(headers: &HeaderMap) -> bool {
    if let Some(origin) = headers.get(header::ORIGIN) {
        return origin
            .to_str()
            .ok()
            .and_then(|origin| origin.parse::<Uri>().ok())
            .and_then(|uri| uri.authority().cloned())
            .is_some_and(|authority| {
                headers
                    .get(header::HOST)
                    .and_then(|host| host.to_str().ok())
                    .is_some_and(|host| host.eq_ignore_ascii_case(authority.as_str()))
            });
    }
    true
}

fn cookie_matches(headers: &HeaderMap, value: &str) -> bool {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|cookies| cookies.split(';'))
        .filter_map(|cookie| cookie.trim().strip_prefix("ebook_session="))
        .any(|token| bool::from(token.as_bytes().ct_eq(value.as_bytes())))
}

fn local_management(request: &Request) -> bool {
    let local = request.extensions().get::<ConnectInfo<SocketAddr>>()
        .is_some_and(|ConnectInfo(addr)|addr.ip().is_loopback() ||
            matches!(addr.ip(), std::net::IpAddr::V6(ip) if ip.to_ipv4_mapped().is_some_and(|v4|v4.is_loopback())));
    let local_host = request
        .headers()
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
        .and_then(|host| host.parse::<axum::http::uri::Authority>().ok())
        .is_some_and(|host| matches!(host.host(), "localhost" | "127.0.0.1" | "[::1]"));
    local && local_host
}

async fn auth(AppState(state): AppState<Arc<State>>, mut request: Request, next: Next) -> Response {
    let write = !matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );
    if write && !same_origin(request.headers()) {
        return Error(StatusCode::FORBIDDEN, "Nguồn yêu cầu không hợp lệ.".into()).into_response();
    }
    let path = request.uri().path();
    let public = path == "/set-password"
        || path == "/manifest.json"
        || path == "/system/info/public"
        || path.starts_with("/js/")
        || path.starts_with("/css/")
        || path.starts_with("/fonts/")
        || matches!(
            path,
            "/icon.ico" | "/logo128x128.png" | "/logo512x512.png" | "/loading.gif"
        );
    let protected = !state.settings.password.is_empty();
    let allowed = protected && cookie_matches(request.headers(), &state.session);
    if protected && !public && !allowed {
        if path == "/" {
            return Html(state.templates.login.clone()).into_response();
        }
        return Error(
            StatusCode::UNAUTHORIZED,
            "Hãy đăng nhập từ trang chủ.".into(),
        )
        .into_response();
    }
    let can_manage = allowed || (!protected && local_management(&request));
    if (write || path == "/log" || path.starts_with("/editor/")) && !public && !can_manage {
        return Error(
            StatusCode::FORBIDDEN,
            "Thao tác quản trị chỉ mở trên máy chạy EbookServer khi chưa đặt mật khẩu.".into(),
        )
        .into_response();
    }
    request.extensions_mut().insert(Access { can_manage });
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response.headers_mut().insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static("SAMEORIGIN"),
    );
    if protected && !public && !response.headers().contains_key(header::CACHE_CONTROL) {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, no-store"),
        );
    }
    response
}

#[derive(Deserialize)]
struct Login {
    p: String,
}
async fn login(AppState(state): AppState<Arc<State>>, Form(data): Form<Login>) -> Http<Response> {
    if state.settings.password.is_empty() {
        return Ok(Redirect::to("/").into_response());
    }
    let entered = Sha256::digest(data.p.as_bytes());
    let expected = Sha256::digest(state.settings.password.as_bytes());
    if !bool::from(entered.as_slice().ct_eq(expected.as_slice())) {
        tokio::time::sleep(Duration::from_millis(240)).await;
        return Ok((
            StatusCode::UNAUTHORIZED,
            Html(state.templates.login.replace(
                "<form action=",
                "<p role=\"alert\">Mật khẩu không đúng.</p><form action=",
            )),
        )
            .into_response());
    }
    Ok((
        [(
            header::SET_COOKIE,
            format!(
                "ebook_session={}; HttpOnly; SameSite=Strict; Path=/",
                state.session
            ),
        )],
        Redirect::to("/"),
    )
        .into_response())
}

#[derive(Clone, Copy)]
struct Access {
    can_manage: bool,
}

async fn home(
    AppState(state): AppState<Arc<State>>,
    Extension(access): Extension<Access>,
) -> Html<String> {
    Html(
        state
            .templates
            .index
            .replace(
                "__WRITE_MODE__",
                if access.can_manage { "true" } else { "false" },
            )
            .replace("__MAX_UPLOAD_FILES__", "10")
            .replace(
                "__USE_TTS_PLUGIN__",
                if state.settings.tts_url.is_some() {
                    "1"
                } else {
                    "0"
                },
            )
            .replace("__SERVER_ID__", &state.server_id)
            .replace("__ENCRYPT_KEY__", ""),
    )
}
async fn manifest() -> Json<Value> {
    Json(json!({
        "name":"EbookServer","short_name":"EbookServer","start_url":"/","display":"standalone",
        "icons":[{"src":"/logo128x128.png","sizes":"128x128","type":"image/png"},
                 {"src":"/logo512x512.png","sizes":"512x512","type":"image/png"}]
    }))
}
async fn system_info(AppState(state): AppState<Arc<State>>) -> Json<Value> {
    Json(json!({
        "LocalAddress":state.url,"ServerName":"EbookServer","Version":env!("CARGO_PKG_VERSION"),
        "ProductName":"EbookServer","OperatingSystem":std::env::consts::OS,"Id":state.server_id,"StartupWizardCompleted":true
    }))
}
async fn ready() -> Json<Value> {
    Json(json!({"success":true}))
}

async fn run_blocking<T: Send + 'static>(
    run: impl FnOnce() -> Result<T> + Send + 'static,
) -> Http<T> {
    tokio::task::spawn_blocking(run)
        .await
        .map_err(|error| anyhow::anyhow!(error))?
        .map_err(Error::from)
}
async fn db<T: Send + 'static>(
    state: &Arc<State>,
    run: impl FnOnce(&rusqlite::Connection) -> Result<T> + Send + 'static,
) -> Http<T> {
    let permit = state
        .reads
        .clone()
        .try_acquire_owned()
        .map_err(|_| Error::busy())?;
    let catalog = state.catalog.clone();
    run_blocking(move || {
        let _permit = permit;
        catalog.read(run)
    })
    .await
}
async fn record(state: &Arc<State>, id: String) -> Http<Record> {
    db(state, move |conn| catalog::get_record(conn, &id))
        .await?
        .ok_or_else(Error::missing)
}
fn query_library(state: &State, mut query: ListQuery) -> ListQuery {
    if let Some(lib) = state
        .catalog
        .libraries
        .iter()
        .find(|lib| lib.name == query.lib)
    {
        query.lib = lib.id.clone();
    }
    query
}
async fn books(
    AppState(state): AppState<Arc<State>>,
    Query(query): Query<ListQuery>,
) -> Http<Json<Value>> {
    let query = query_library(&state, query);
    Ok(Json(
        db(&state, move |conn| {
            catalog::list(conn, query, false, Vec::new())
        })
        .await?,
    ))
}
#[derive(Deserialize)]
struct Viewed {
    ids: Vec<String>,
}
async fn viewed(
    AppState(state): AppState<Arc<State>>,
    Query(query): Query<ListQuery>,
    Json(viewed): Json<Viewed>,
) -> Http<Json<Value>> {
    let query = query_library(&state, query);
    if viewed.ids.is_empty() {
        return Ok(Json(
            json!({"books":[],"total":0,"total_pages":1,"current_page":query.page.max(1),"valid_ids":[]}),
        ));
    }
    Ok(Json(
        db(&state, move |conn| {
            catalog::list(conn, query, false, viewed.ids)
        })
        .await?,
    ))
}
async fn folders(
    AppState(state): AppState<Arc<State>>,
    Query(query): Query<ListQuery>,
) -> Http<Json<Value>> {
    Ok(Json(
        db(&state, move |conn| {
            catalog::list(conn, query, true, Vec::new())
        })
        .await?,
    ))
}

fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn template(source: &str, replacements: &[(&str, &str)]) -> String {
    // Substitute only tokens from the original template, without reprocessing inserted filenames.
    let mut result = String::new();
    let mut rest = source;
    while let Some((start, token, value)) = replacements
        .iter()
        .filter_map(|(token, value)| rest.find(token).map(|start| (start, *token, *value)))
        .min_by_key(|entry| entry.0)
    {
        result.push_str(&rest[..start]);
        result.push_str(value);
        rest = &rest[start + token.len()..];
    }
    result.push_str(rest);
    result
}
fn encoded(value: &str) -> String {
    use std::fmt::Write;
    let mut output = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            output.push(byte as char);
        } else {
            write!(output, "%{byte:02X}").expect("String write");
        }
    }
    output
}
fn disposition(name: &str, download: bool) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{}; filename*=UTF-8''{}",
        if download { "attachment" } else { "inline" },
        encoded(name)
    ))
    .expect("escaped filename header")
}
fn mime_for(name: &str) -> mime_guess::Mime {
    if catalog::extension(name) == "epub" {
        "application/epub+zip".parse().expect("constant MIME type")
    } else {
        mime_guess::from_path(name).first_or_octet_stream()
    }
}
async fn stream(
    state: &Arc<State>,
    path: PathBuf,
    name: &str,
    download: bool,
    req: Request,
    cache: bool,
) -> Http<Response> {
    let permit = state
        .transfers
        .clone()
        .try_acquire_owned()
        .map_err(|_| Error::busy())?;
    let mut response = ServeFile::new_with_mime(path, &mime_for(name))
        .try_call(req)
        .await?
        .into_response();
    if response.status().is_success() {
        response
            .headers_mut()
            .insert(header::CONTENT_DISPOSITION, disposition(name, download));
    }
    if cache {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, max-age=60"),
        );
    }
    Ok(response.map(move |body| {
        Body::from_stream(body.into_data_stream().map(move |value| {
            let _hold = &permit;
            value
        }))
    }))
}
async fn cover(
    AppState(state): AppState<Arc<State>>,
    Path(id): Path<String>,
    req: Request,
) -> Http<Response> {
    let record = record(&state, id).await?;
    let catalog = state.catalog.clone();
    let path = run_blocking(move || Ok(catalog.cover_path(&record)))
        .await?
        .ok_or_else(Error::missing)?;
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    stream(&state, path, &name, false, req, true).await
}
async fn book_file(
    state: &Arc<State>,
    record: Record,
    req: Request,
    download: bool,
) -> Http<Response> {
    let id = record.book.id.clone();
    let name = FsPath::new(&record.book.path)
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let log = download && req.method() == Method::GET && !req.headers().contains_key(header::RANGE);
    let catalog = state.catalog.clone();
    let path = run_blocking(move || Ok(catalog.disk_path(&record).ok()))
        .await?
        .ok_or_else(Error::missing)?;
    let response = stream(state, path, &name, download, req, false).await?;
    if log && response.status().is_success() {
        state.record_download(id);
    }
    Ok(response)
}
async fn download(
    AppState(state): AppState<Arc<State>>,
    Path(id): Path<String>,
    req: Request,
) -> Http<Response> {
    let record = record(&state, id).await?;
    book_file(&state, record, req, true).await
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Reader {
    raw: bool,
}
fn viewer(state: &State, ext: &str, name: &str, url: &str) -> Http<Html<String>> {
    let page = match ext {
        "pdf" => &state.templates.pdf,
        "epub" => &state.templates.epub,
        "azw3" | "mobi" | "prc" => &state.templates.kindle,
        _ => return Err(Error::bad("Định dạng này chỉ hỗ trợ tải xuống.")),
    };
    Ok(Html(template(
        page,
        &[
            ("__BOOK_TITLE_HTML__", &html_escape(name)),
            ("__BOOK_URL__", url),
        ],
    )))
}
async fn read_book(
    AppState(state): AppState<Arc<State>>,
    Path(id): Path<String>,
    Query(query): Query<Reader>,
    req: Request,
) -> Http<Response> {
    let record = record(&state, id).await?;
    if query.raw {
        return book_file(&state, record, req, false).await;
    }
    let url = format!("/read/{}?raw=true", record.book.id);
    let html = viewer(&state, &record.book.ext, &record.book.name, &url)?;
    if req.method() == Method::GET {
        state.record_download(record.book.id);
    }
    Ok(html.into_response())
}
async fn listen(AppState(state): AppState<Arc<State>>, Path(id): Path<String>) -> Http<Redirect> {
    let record = record(&state, id).await?;
    let url = state
        .settings
        .tts_url
        .as_ref()
        .ok_or_else(|| Error::bad("TTS chưa được cấu hình."))?;
    Ok(Redirect::temporary(&format!(
        "{url}?book={}",
        record.book.id
    )))
}

fn archive_entry(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 1024
        && !name.contains(['\\', ':'])
        && name.chars().all(|ch| !ch.is_control())
        && FsPath::new(name)
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
}
async fn archive_book(state: &Arc<State>, id: String) -> Http<Record> {
    let record = record(state, id).await?;
    if !matches!(record.book.ext.as_str(), "zip" | "cbz") {
        return Err(Error::bad("Chỉ đọc nội dung của ZIP và CBZ."));
    }
    Ok(record)
}
async fn unzip(
    AppState(state): AppState<Arc<State>>,
    Path(id): Path<String>,
) -> Http<Html<String>> {
    let record = archive_book(&state, id).await?;
    Ok(Html(
        state
            .templates
            .unzip
            .replace("__BOOK_ID__", &record.book.id),
    ))
}
fn open_zip(path: PathBuf) -> Result<ZipArchive<BufReader<File>>> {
    let zip = ZipArchive::new(BufReader::new(File::open(path)?))?;
    anyhow::ensure!(zip.len() <= 50_000, "ZIP có quá nhiều mục");
    Ok(zip)
}
async fn archive_list(
    AppState(state): AppState<Arc<State>>,
    Path(id): Path<String>,
) -> Http<Json<Value>> {
    let permit = state
        .transfers
        .clone()
        .try_acquire_owned()
        .map_err(|_| Error::busy())?;
    let record = archive_book(&state, id).await?;
    let catalog = state.catalog.clone();
    Ok(Json(
        run_blocking(move || {
            let _permit = permit;
            let mut zip = open_zip(catalog.disk_path(&record)?)?;
            let mut files = Vec::new();
            for i in 0..zip.len() {
                let file = zip.by_index_raw(i)?;
                let name = file.name()?;
                if !file.is_file() || !archive_entry(&name) {
                    continue;
                }
                files.push(json!({"original_path":name,"size_bytes":file.size()}));
            }
            Ok(json!({"success":true,"files":files,"book_name":record.book.name}))
        })
        .await?,
    ))
}
#[derive(Deserialize)]
struct Member {
    filepath: String,
    #[serde(default)]
    action: String,
}
async fn read_archive(
    AppState(state): AppState<Arc<State>>,
    Path(id): Path<String>,
    Query(q): Query<Member>,
) -> Http<Html<String>> {
    if !archive_entry(&q.filepath) {
        return Err(Error::bad("Đường dẫn trong ZIP không hợp lệ."));
    }
    let record = archive_book(&state, id).await?;
    let name = q.filepath.rsplit('/').next().unwrap_or("");
    viewer(
        &state,
        &catalog::extension(name),
        name,
        &format!(
            "/api/archive/{}/file?filepath={}&action=read",
            record.book.id,
            encoded(&q.filepath)
        ),
    )
}
async fn archive_file(
    AppState(state): AppState<Arc<State>>,
    Path(id): Path<String>,
    Query(query): Query<Member>,
    method: Method,
) -> Http<Response> {
    if !archive_entry(&query.filepath) {
        return Err(Error::bad("Đường dẫn trong ZIP không hợp lệ."));
    }
    let permit = state
        .transfers
        .clone()
        .try_acquire_owned()
        .map_err(|_| Error::busy())?;
    let record = archive_book(&state, id).await?;
    let cat = state.catalog.clone();
    let name = query.filepath.rsplit('/').next().unwrap_or("").to_owned();
    let inline = query.action == "read"
        && matches!(
            catalog::extension(&name).as_str(),
            "pdf" | "epub" | "azw3" | "mobi" | "prc"
        );
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let (stream_tx, stream_rx) = tokio::sync::mpsc::channel(4);
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let zip = cat.disk_path(&record).and_then(open_zip);
        let mut zip = match zip {
            Ok(zip) => zip,
            Err(error) => {
                let _ = ready_tx.send(Err(error));
                return;
            }
        };
        let Ok(file) = zip.by_name(&query.filepath) else {
            let _ = ready_tx.send(Ok(None));
            return;
        };
        if !file.is_file() || file.size() > MAX_UPLOAD {
            let _ = ready_tx.send(Ok(None));
            return;
        }
        let size = file.size();
        if ready_tx.send(Ok(Some(size))).is_err() || method == Method::HEAD {
            return;
        }
        let mut limited = file.take(size + 1);
        let mut buffer = [0_u8; 64 * 1024];
        let mut left = size;
        loop {
            match limited.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) if read as u64 <= left => {
                    left -= read as u64;
                    if stream_tx
                        .blocking_send(Ok(Bytes::copy_from_slice(&buffer[..read])))
                        .is_err()
                    {
                        break;
                    }
                }
                Ok(_) => {
                    let _ = stream_tx.blocking_send(Err(std::io::Error::other(
                        "Kích thước mục ZIP không chính xác",
                    )));
                    break;
                }
                Err(error) => {
                    let _ = stream_tx.blocking_send(Err(error));
                    break;
                }
            }
        }
    });
    let size = ready_rx
        .await
        .map_err(|error| anyhow::anyhow!(error))??
        .ok_or_else(Error::missing)?;
    let mut response = Body::from_stream(ReceiverStream::new(stream_rx)).into_response();
    let content_type = if inline {
        mime_for(&name).to_string()
    } else {
        "application/octet-stream".into()
    };
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&content_type).expect("MIME type"),
    );
    response
        .headers_mut()
        .insert(header::CONTENT_LENGTH, HeaderValue::from(size));
    response
        .headers_mut()
        .insert(header::CONTENT_DISPOSITION, disposition(&name, !inline));
    Ok(response)
}

async fn upload(
    AppState(state): AppState<Arc<State>>,
    mut multipart: Multipart,
) -> Http<Json<Value>> {
    let permit = state
        .uploads
        .clone()
        .try_acquire_owned()
        .map_err(|_| Error::busy())?;
    let lib = state.catalog.libraries[0].clone();
    let dir = lib.path.join("Upload");
    let (dir, temp) = run_blocking(move || {
        std::fs::create_dir_all(&dir)?;
        let dir = dir.canonicalize()?;
        anyhow::ensure!(
            dir.starts_with(&lib.path),
            "Thư mục Upload nằm ngoài tủ sách"
        );
        let temp = tempfile::NamedTempFile::new_in(&dir)?;
        Ok((dir, temp))
    })
    .await?;
    let mut name = None;
    let mut size = 0_u64;
    let mut output = tokio::fs::File::from_std(temp.reopen()?);
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| Error::bad(e.body_text()))?
    {
        if field.name() != Some("file") {
            return Err(Error::bad("Thiếu trường file của yêu cầu tải lên."));
        }
        if name.is_some() {
            return Err(Error::bad("Mỗi yêu cầu chỉ nhận một tệp."));
        }
        let filename = field
            .file_name()
            .filter(|name| {
                catalog::safe_filename(name) && catalog::supported(&catalog::extension(name))
            })
            .ok_or_else(|| Error::bad("Tên tệp hoặc định dạng sách không hợp lệ."))?
            .to_owned();
        while let Some(chunk) = tokio::time::timeout(Duration::from_secs(45), field.chunk())
            .await
            .map_err(|_| {
                Error(
                    StatusCode::REQUEST_TIMEOUT,
                    "Quá thời gian nhận dữ liệu.".into(),
                )
            })?
            .map_err(|e| Error::bad(e.body_text()))?
        {
            size += chunk.len() as u64;
            if size > MAX_UPLOAD {
                return Err(Error(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "Tệp vượt giới hạn 500 MiB.".into(),
                ));
            }
            output.write_all(&chunk).await?;
        }
        name = Some(filename);
    }
    let name = name
        .filter(|_| size > 0)
        .ok_or_else(|| Error::bad("Chưa nhận được tệp sách."))?;
    output.flush().await?;
    output.sync_data().await?;
    drop(output);
    let catalog = state.catalog.clone();
    let file = name.clone();
    let id = run_blocking(move || {
        let _permit = permit;
        catalog.upload(temp, &dir, &file, size)
    })
    .await?;
    if let Some(id) = id {
        state.metadata_wake.notify_one();
        Ok(Json(
            json!({"success":true,"status":"success","message":"Đã tải sách lên.","book_id":id,"filename":name,"folder":"Upload"}),
        ))
    } else {
        Ok(Json(
            json!({"success":true,"status":"duplicate","message":"Tệp đã có trong tủ sách."}),
        ))
    }
}

async fn editor(
    AppState(state): AppState<Arc<State>>,
    Path(id): Path<String>,
) -> Http<Html<String>> {
    let record = record(&state, id).await?;
    let b = &record.book;
    let stem = FsPath::new(&b.path)
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let cover = if b.has_cover {
        format!("/cover/{}", b.id)
    } else {
        "/logo128x128.png".into()
    };
    Ok(Html(template(
        &state.templates.editor,
        &[
            ("__ID__", &b.id),
            ("__FILENAME__", &html_escape(stem)),
            ("__EXT__", &b.ext),
            ("__NAME__", &html_escape(&b.name)),
            ("__AUTHOR__", &html_escape(&b.author)),
            ("__PUBLISHER__", &html_escape(&b.publisher)),
            ("__PUBLISH_DATE__", &html_escape(&b.publish_date)),
            ("__DESCRIPTION__", &html_escape(&b.description)),
            ("__CATEGORY__", &html_escape(&b.category)),
            ("__KEYWORD__", &html_escape(&b.keyword)),
            ("__COVER_SRC__", &cover),
        ],
    )))
}
async fn save_metadata(
    AppState(state): AppState<Arc<State>>,
    Path(id): Path<String>,
    mut parts: Multipart,
) -> Http<Json<Value>> {
    let permit = state
        .admin
        .clone()
        .try_acquire_owned()
        .map_err(|_| Error::busy())?;
    let record = record(&state, id).await?;
    let mut meta = Metadata::default();
    let mut image = None;
    let mut filename = None;
    let mut title = None;
    while let Some(mut field) = parts
        .next_field()
        .await
        .map_err(|e| Error::bad(e.body_text()))?
    {
        let kind = field.name().unwrap_or("").to_owned();
        if kind == "cover" {
            let mut bytes = Vec::new();
            while let Some(chunk) = field.chunk().await.map_err(|e| Error::bad(e.body_text()))? {
                if (bytes.len() + chunk.len()) as u64 > metadata::MAX_COVER {
                    return Err(Error::bad("Ảnh bìa vượt giới hạn 8 MiB."));
                }
                bytes.extend_from_slice(&chunk);
            }
            if !bytes.is_empty() {
                let suffix = metadata::picture_type(&bytes)
                    .ok_or_else(|| Error::bad("Ảnh bìa cần là JPEG, PNG hoặc WebP."))?;
                image = Some((bytes, suffix));
            }
            continue;
        }
        let data = field.text().await.map_err(|e| Error::bad(e.body_text()))?;
        if data.len() > 64 * 1024 {
            return Err(Error::bad("Thông tin sách quá dài."));
        }
        match kind.as_str() {
            "author" => meta.author = data,
            "publisher" => meta.publisher = data,
            "publish_date" => meta.publish_date = data,
            "description" => meta.description = data,
            "keyword" => meta.keyword = data,
            "category" => meta.category = data,
            "filename" => filename = Some(data),
            "title" => title = Some(data),
            _ => {}
        }
    }
    let catalog = state.catalog.clone();
    let result = run_blocking(move || {
        let _permit = permit;
        let image = image
            .as_ref()
            .map(|(bytes, suffix)| (bytes.as_slice(), *suffix));
        catalog.edit(&record, &meta, image, filename.as_deref(), title.as_deref())?;
        Ok(record.book.id)
    })
    .await?;
    Ok(Json(
        json!({"success":true,"message":"Đã lưu thông tin trong thư viện.","new_id":result}),
    ))
}
#[derive(Deserialize)]
struct CopyMetadata {
    target_ids: Vec<String>,
    #[serde(default)]
    fields: Vec<String>,
}
async fn copy_metadata(
    AppState(state): AppState<Arc<State>>,
    Path(id): Path<String>,
    Json(payload): Json<CopyMetadata>,
) -> Http<Json<Value>> {
    let permit = state
        .admin
        .clone()
        .try_acquire_owned()
        .map_err(|_| Error::busy())?;
    let original = record(&state, id).await?;
    let catalog = state.catalog.clone();
    let count = run_blocking(move || {
        let _permit = permit;
        let mut count = 0;
        let take = |field: &str, orig: &str, previous: &str| {
            if payload.fields.iter().any(|name| name == field) {
                orig.to_owned()
            } else {
                previous.to_owned()
            }
        };
        let image = if payload.fields.iter().any(|name| name == "cover") {
            let cover = catalog
                .cover_path(&original)
                .and_then(|path| std::fs::read(path).ok());
            cover.filter(|bytes| bytes.len() as u64 <= metadata::MAX_COVER)
        } else {
            None
        };
        for id in payload.target_ids.iter().take(100) {
            let Some(target) = catalog.read(|conn| catalog::get_record(conn, id))? else {
                continue;
            };
            if target.book.id == original.book.id {
                continue;
            }
            let a = &original.book;
            let b = &target.book;
            let meta = Metadata {
                author: take("author", &a.author, &b.author),
                publisher: take("publisher", &a.publisher, &b.publisher),
                publish_date: take("publish_date", &a.publish_date, &b.publish_date),
                description: take("description", &a.description, &b.description),
                category: take("category", &a.category, &b.category),
                keyword: take("keyword", &a.keyword, &b.keyword),
                ..Default::default()
            };
            let image = image
                .as_deref()
                .and_then(|bytes| metadata::picture_type(bytes).map(|suffix| (bytes, suffix)));
            catalog.apply_metadata(&target, &meta, image, false)?;
            count += 1;
        }
        Ok(count)
    })
    .await?;
    Ok(Json(
        json!({"success":true,"message":format!("Đã sao chép thông tin cho {count} sách."),"count":count}),
    ))
}
async fn delete_book(
    AppState(state): AppState<Arc<State>>,
    Path(id): Path<String>,
) -> Http<Json<Value>> {
    let permit = state
        .admin
        .clone()
        .try_acquire_owned()
        .map_err(|_| Error::busy())?;
    let catalog = state.catalog.clone();
    run_blocking(move || {
        let _permit = permit;
        catalog.delete(&id)
    })
    .await?;
    Ok(Json(
        json!({"success":true,"message":"Đã chuyển sách vào thư mục rust-trash của tủ."}),
    ))
}
async fn manage(AppState(state): AppState<Arc<State>>) -> Html<String> {
    Html(state.templates.manage.clone())
}
fn library_list(state: &State) -> Vec<Value> {
    state
        .catalog
        .libraries
        .iter()
        .map(|lib| json!({"id":lib.id,"name":lib.name}))
        .collect()
}
async fn libraries(AppState(state): AppState<Arc<State>>) -> Json<Value> {
    Json(json!({"success":true,"libraries":library_list(&state)}))
}
async fn logs(AppState(state): AppState<Arc<State>>) -> Json<Value> {
    Json(json!({"library":{"libraries":library_list(&state)},"success":true}))
}
async fn status(AppState(state): AppState<Arc<State>>) -> Json<Value> {
    Json(
        json!({"success":true,"is_processing":state.indexing.load(Ordering::Acquire),
        "error":state.scan_error.lock().expect("scan state poisoned").clone(),"libraries":library_list(&state)}),
    )
}
async fn index(AppState(state): AppState<Arc<State>>) -> Http<Json<Value>> {
    if !state.index() {
        return Err(Error::busy());
    }
    Ok(Json(
        json!({"success":true,"message":"Đang cập nhật chỉ mục trong nền."}),
    ))
}
