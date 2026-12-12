mod folders;
pub mod localsend;

use crate::config::Language;
use anyhow::{Context, Result, ensure};
use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::{Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::StreamExt;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::io::ReaderStream;

pub const PREFIX: &str = "/.transfer/";
pub const SCRIPT: &str = "/.transfer.js";
const MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const LIFETIME: Duration = Duration::from_secs(600);
const IDLE_TIMEOUT: Duration = Duration::from_secs(45);

use serde::Serialize;

const MAX_TEXT_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    File,
    Folder,
    Note,
}

impl Kind {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "file" => Some(Self::File),
            "folder" => Some(Self::Folder),
            "note" => Some(Self::Note),
            _ => None,
        }
    }
}

#[derive(Clone, Default)]
pub struct Transfers {
    incoming: Arc<Mutex<Option<Session>>>,
    outgoing: Arc<Mutex<Option<DownloadSession>>>,
    received: Option<mpsc::Sender<PathBuf>>,
}

struct Link {
    token: String,
    expires: Instant,
    paired: bool,
    kind: Kind,
    note: Option<String>,
    clipboard: Option<String>,
    clipboard_revision: u64,
}

impl Link {
    fn new(token: String, expires: Instant, kind: Kind) -> Self {
        Self {
            token,
            expires,
            paired: false,
            kind,
            note: None,
            clipboard: None,
            clipboard_revision: 0,
        }
    }

    fn valid(&self, token: &str) -> bool {
        self.expires > Instant::now() && bool::from(self.token.as_bytes().ct_eq(token.as_bytes()))
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            paired: self.paired,
            kind: self.kind,
            clipboard_revision: self.clipboard_revision,
            text: self.note.clone().filter(|_| self.kind == Kind::Note),
            clipboard: self.clipboard.clone().filter(|_| self.kind == Kind::Note),
        }
    }

    fn set_text(&mut self, clipboard: bool, text: String) -> bool {
        if self.kind != Kind::Note {
            return false;
        }
        if clipboard {
            self.clipboard = Some(text.clone());
            self.clipboard_revision = self.clipboard_revision.wrapping_add(1);
        }
        self.note = Some(text);
        true
    }
}

#[derive(Serialize)]
pub struct Snapshot {
    pub paired: bool,
    pub kind: Kind,
    pub text: Option<String>,
    pub clipboard_revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clipboard: Option<String>,
}

#[derive(Serialize)]
struct PhoneState {
    #[serde(flatten)]
    snapshot: Snapshot,
    upload: bool,
    destination: bool,
    files: Vec<PhoneFile>,
}

#[derive(Serialize)]
struct PhoneFile {
    name: String,
    size: u64,
}

struct DownloadSession {
    link: Link,
    files: Vec<SharedFile>,
    folder: Option<SharedFile>,
}

impl DownloadSession {
    fn files_for(&self, kind: Kind) -> &[SharedFile] {
        match kind {
            Kind::File => &self.files,
            Kind::Folder => self.folder.as_slice(),
            _ => &[],
        }
    }
}

#[derive(Clone)]
struct SharedFile {
    path: PathBuf,
    name: String,
    size: u64,
    archive: Option<Arc<tempfile::TempPath>>,
}

struct Session {
    link: Link,
    directory: Option<PathBuf>,
    folder: Option<folders::Staged>,
    busy: bool,
}

#[derive(Clone)]
pub struct Ticket {
    pub path: String,
    pub expires: Instant,
}

impl Ticket {
    fn token(&self) -> &str {
        self.path.strip_prefix(PREFIX).unwrap_or_default()
    }
}

impl Transfers {
    pub fn new(received: Option<mpsc::Sender<PathBuf>>) -> Self {
        Self {
            received,
            ..Self::default()
        }
    }

    pub fn issue(&self, directory: Option<&Path>, lang: Language) -> Result<Ticket> {
        let directory = directory.map(|path| destination(path, lang)).transpose()?;
        let (token, ticket) = new_ticket(lang)?;
        *self
            .incoming
            .lock()
            .map_err(|_| anyhow::anyhow!("Transfer session unavailable"))? = Some(Session {
            directory,
            folder: None,
            busy: false,
            link: Link::new(token, ticket.expires, Kind::File),
        });
        Ok(ticket)
    }

    pub fn offer(&self, paths: &[PathBuf], lang: Language) -> Result<Ticket> {
        let files = shared_files(paths, lang)?;
        let (token, ticket) = new_ticket(lang)?;
        *self
            .outgoing
            .lock()
            .map_err(|_| anyhow::anyhow!("Transfer session unavailable"))? =
            Some(DownloadSession {
                files,
                folder: None,
                link: Link::new(token, ticket.expires, Kind::File),
            });
        Ok(ticket)
    }

    pub fn set_destination(&self, ticket: &Ticket, path: &Path, lang: Language) -> Result<()> {
        let path = destination(path, lang)?;
        let mut active = self
            .incoming
            .lock()
            .map_err(|_| anyhow::anyhow!("Transfer session unavailable"))?;
        let session = active
            .as_mut()
            .filter(|s| s.link.valid(ticket.token()))
            .context(EXPIRED.1)?;
        ensure!(!session.busy, "Đang nhận tệp. Hãy thử lại sau.");
        session.directory = Some(path);
        session.folder = None;
        Ok(())
    }

    pub fn set_files(&self, ticket: &Ticket, paths: &[PathBuf], lang: Language) -> Result<()> {
        let files = shared_files(paths, lang)?;
        let mut active = self
            .outgoing
            .lock()
            .map_err(|_| anyhow::anyhow!("Transfer session unavailable"))?;
        active
            .as_mut()
            .filter(|s| s.link.valid(ticket.token()))
            .context(EXPIRED.1)?
            .files = files;
        Ok(())
    }

    pub fn set_folder(&self, ticket: &Ticket, path: &Path) -> Result<()> {
        let file = folders::archive(path)?;
        let mut active = self
            .outgoing
            .lock()
            .map_err(|_| anyhow::anyhow!("Transfer session unavailable"))?;
        active
            .as_mut()
            .filter(|s| s.link.valid(ticket.token()))
            .context(EXPIRED.1)?
            .folder = Some(file);
        Ok(())
    }

    pub fn set_kind(&self, ticket: &Ticket, kind: Kind) {
        self.with_link(ticket.token(), |link| link.kind = kind);
    }

    pub fn snapshot(&self, ticket: &Ticket) -> Option<Snapshot> {
        self.with_link(ticket.token(), |link| link.snapshot())
    }

    pub fn prune(&self) {
        if let Ok(mut active) = self.incoming.lock() {
            if active
                .as_ref()
                .is_some_and(|s| s.link.expires <= Instant::now() && !s.busy)
            {
                *active = None;
            }
        }
        if let Ok(mut active) = self.outgoing.lock() {
            if active
                .as_ref()
                .is_some_and(|s| s.link.expires <= Instant::now())
            {
                *active = None;
            }
        }
    }

    pub fn send_text(&self, ticket: &Ticket, clipboard: bool, text: String) -> Result<()> {
        ensure!(
            (!clipboard || !text.is_empty()) && text.len() <= MAX_TEXT_BYTES,
            "Bảng nhớ tạm trống hoặc văn bản vượt quá 256 KB."
        );
        let mut active = self
            .outgoing
            .lock()
            .map_err(|_| anyhow::anyhow!("Transfer session unavailable"))?;
        let session = active
            .as_mut()
            .filter(|s| s.link.valid(ticket.token()))
            .context(EXPIRED.1)?;
        ensure!(
            session.link.set_text(clipboard, text),
            "Đã đổi loại truyền. Hãy chọn lại và thử lại."
        );
        Ok(())
    }

    fn with_link<T>(&self, token: &str, action: impl FnOnce(&mut Link) -> T) -> Option<T> {
        if let Ok(mut active) = self.incoming.lock() {
            if let Some(session) = active.as_mut().filter(|s| s.link.valid(token)) {
                return Some(action(&mut session.link));
            }
        }
        let mut active = self.outgoing.lock().ok()?;
        active
            .as_mut()
            .filter(|s| s.link.valid(token))
            .map(|s| action(&mut s.link))
    }

    fn phone_state(&self, token: &str) -> Option<PhoneState> {
        if let Ok(mut active) = self.incoming.lock() {
            if let Some(session) = active.as_mut().filter(|s| s.link.valid(token)) {
                session.link.paired = true;
                let mut snapshot = session.link.snapshot();
                snapshot.text = None;
                snapshot.clipboard = None;
                return Some(PhoneState {
                    snapshot,
                    upload: true,
                    destination: session.directory.is_some(),
                    files: Vec::new(),
                });
            }
        }
        let mut active = self.outgoing.lock().ok()?;
        let session = active.as_mut().filter(|s| s.link.valid(token))?;
        session.link.paired = true;
        Some(PhoneState {
            snapshot: session.link.snapshot(),
            upload: false,
            destination: false,
            files: session
                .files_for(session.link.kind)
                .iter()
                .map(|f| PhoneFile {
                    name: f.name.clone(),
                    size: f.size,
                })
                .collect(),
        })
    }

    pub fn revoke(&self) {
        self.revoke_incoming();
        self.revoke_outgoing();
    }

    pub fn revoke_outgoing(&self) {
        if let Ok(mut active) = self.outgoing.lock() {
            *active = None;
        }
    }

    pub fn revoke_incoming(&self) {
        if let Ok(mut active) = self.incoming.lock() {
            *active = None;
        }
    }

    pub async fn respond(&self, req: Request, log: &crate::server::Log) -> Option<Response> {
        if req.uri().path() == SCRIPT && req.method() == Method::GET {
            return Some(response(
                "application/javascript; charset=utf-8",
                concat!(
                    include_str!("qr_session.js"),
                    "\n",
                    include_str!("transfer.js")
                ),
            ));
        }
        let target = req.uri().path().strip_prefix(PREFIX)?;
        let (token, item) = target
            .split_once('/')
            .map_or((target, ""), |(token, item)| (token, item));
        let (token, item) = (token.to_owned(), item.to_owned());
        if token.len() != 32
            || !token
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
        {
            return Some(StatusCode::NOT_FOUND.into_response());
        }
        Some(match (req.method().clone(), item.as_str()) {
            (Method::GET, "") if self.with_link(&token, |_| ()).is_some() => {
                response("text/html; charset=utf-8", PAGE)
            }
            (Method::GET, "") => EXPIRED.into_response(),
            (Method::GET, "state") => match self.phone_state(&token) {
                Some(state) => response(
                    "application/json; charset=utf-8",
                    serde_json::to_string(&state).unwrap(),
                ),
                None => EXPIRED.into_response(),
            },
            (Method::PUT, "kind") => self
                .change_kind(req, &token)
                .await
                .unwrap_or_else(|err| err.into_response()),
            (Method::PUT, "note" | "clipboard") => self
                .receive_text(req, &token, item == "clipboard")
                .await
                .unwrap_or_else(|err| err.into_response()),
            (Method::POST, "folder") => self
                .begin_folder(req, &token)
                .await
                .unwrap_or_else(|err| err.into_response()),
            (Method::POST, item) if item.starts_with("folder/") => {
                match self.finish_folder(&token, &item[7..]) {
                    Ok(path) => self.notify(path, log),
                    Err(err) => err.into_response(),
                }
            }
            (Method::DELETE, item) if item.starts_with("folder/") => {
                match self.cancel_folder(&token, &item[7..]) {
                    Ok(()) => StatusCode::NO_CONTENT.into_response(),
                    Err(err) => err.into_response(),
                }
            }
            (Method::PUT, item) if item.is_empty() || item.starts_with("folder/") => {
                let folder = item.strip_prefix("folder/");
                match self.upload(req, &token, folder).await {
                    Ok(path) if folder.is_none() => self.notify(path, log),
                    Ok(_) => StatusCode::CREATED.into_response(),
                    Err(err) => err.into_response(),
                }
            }
            (Method::GET | Method::HEAD, item) => {
                let (kind, index) = item
                    .split_once('/')
                    .map_or((Some(Kind::File), item), |(kind, index)| {
                        (Kind::parse(kind), index)
                    });
                let file = self.outgoing.lock().ok().and_then(|active| {
                    let s = active.as_ref().filter(|s| s.link.valid(&token))?;
                    s.files_for(kind?)
                        .get(index.parse::<usize>().ok()?)
                        .cloned()
                });
                match file {
                    Some(file) => download(file, req.method() == Method::HEAD, log).await,
                    None => EXPIRED.into_response(),
                }
            }
            _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        })
    }

    async fn change_kind(
        &self,
        req: Request,
        token: &str,
    ) -> std::result::Result<Response, UploadError> {
        let text = read_text(req, 16).await?;
        let kind = Kind::parse(&text).ok_or(BAD_TEXT)?;
        self.with_link(token, |link| link.kind = kind)
            .ok_or(EXPIRED)?;
        Ok(StatusCode::NO_CONTENT.into_response())
    }

    async fn receive_text(
        &self,
        req: Request,
        token: &str,
        clipboard: bool,
    ) -> std::result::Result<Response, UploadError> {
        let text = read_text(req, MAX_TEXT_BYTES).await?;
        if clipboard && text.is_empty() {
            return Err(BAD_TEXT);
        }
        let mut active = self.incoming.lock().map_err(|_| IO_ERROR)?;
        let session = active
            .as_mut()
            .filter(|s| s.link.valid(token))
            .ok_or(EXPIRED)?;
        if !session.link.set_text(clipboard, text) {
            return Err((StatusCode::CONFLICT, "Đã đổi loại truyền."));
        }
        Ok(StatusCode::NO_CONTENT.into_response())
    }

    async fn begin_folder(
        &self,
        req: Request,
        token: &str,
    ) -> std::result::Result<Response, UploadError> {
        let name = read_text(req, 255).await?;
        if !valid_filename(&name) {
            return Err(BAD_NAME);
        }
        let mut active = self.incoming.lock().map_err(|_| IO_ERROR)?;
        let session = active
            .as_mut()
            .filter(|s| s.link.valid(token))
            .ok_or(EXPIRED)?;
        if session.link.kind != Kind::Folder {
            return Err((StatusCode::CONFLICT, "Hãy chọn Thư mục."));
        }
        if session.busy {
            return Err(BUSY);
        }
        let base = session.directory.as_ref().ok_or(NO_DESTINATION)?;
        let staging = folders::Staged::new(base, name)?;
        let id = staging.id.clone();
        session.folder = Some(staging);
        Ok(response("text/plain; charset=utf-8", id))
    }

    fn finish_folder(&self, token: &str, id: &str) -> std::result::Result<PathBuf, UploadError> {
        let mut active = self.incoming.lock().map_err(|_| IO_ERROR)?;
        let session = active
            .as_mut()
            .filter(|s| s.link.valid(token))
            .ok_or(EXPIRED)?;
        if session.busy {
            return Err(BUSY);
        }
        let pending = session
            .folder
            .as_ref()
            .filter(|folder| folder.id == id)
            .ok_or(EXPIRED)?;
        let path = pending.commit(session.directory.as_deref().ok_or(NO_DESTINATION)?)?;
        session.folder = None;
        Ok(path)
    }

    fn cancel_folder(&self, token: &str, id: &str) -> std::result::Result<(), UploadError> {
        let mut active = self.incoming.lock().map_err(|_| IO_ERROR)?;
        let session = active
            .as_mut()
            .filter(|s| s.link.valid(token))
            .ok_or(EXPIRED)?;
        if session.busy {
            return Err(BUSY);
        }
        if session
            .folder
            .as_ref()
            .is_some_and(|folder| folder.id == id)
        {
            session.folder = None;
        }
        Ok(())
    }

    fn notify(&self, path: PathBuf, log: &crate::server::Log) -> Response {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        log.add(format_args!(
            "{} {name}",
            log.language().text("Đã nhận", "Received")
        ));
        let message = format!("Đã nhận {name}");
        if let Some(received) = &self.received {
            let _ = received.send(path);
        }
        (StatusCode::CREATED, message).into_response()
    }

    async fn upload(
        &self,
        request: Request,
        token: &str,
        folder: Option<&str>,
    ) -> std::result::Result<PathBuf, UploadError> {
        let name = request
            .headers()
            .get("x-transfer-name")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| {
                percent_encoding::percent_decode_str(value)
                    .decode_utf8()
                    .ok()
            })
            .ok_or(BAD_NAME)?;
        let name = if folder.is_some() {
            folders::relative(&name)?
        } else {
            if !valid_filename(&name) {
                return Err(BAD_NAME);
            }
            PathBuf::from(name.as_ref())
        };
        let length = request
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .ok_or((StatusCode::LENGTH_REQUIRED, "Thiếu kích thước tệp."))?;
        if length > MAX_BYTES {
            return Err((StatusCode::PAYLOAD_TOO_LARGE, "Tệp vượt quá 2 GB."));
        }
        let (directory, staging) = {
            let mut active = self.incoming.lock().map_err(|_| IO_ERROR)?;
            let session = active
                .as_mut()
                .filter(|s| s.link.valid(token))
                .ok_or(EXPIRED)?;
            if session.busy {
                return Err(BUSY);
            }
            let staging = folder
                .map(|id| {
                    session
                        .folder
                        .as_ref()
                        .filter(|f| f.id == id)
                        .map(|f| f.temp.clone())
                        .ok_or(EXPIRED)
                })
                .transpose()?;
            if staging.is_none() && session.link.kind != Kind::File {
                return Err((StatusCode::CONFLICT, "Hãy chọn Tệp."));
            }
            let directory = match &staging {
                Some(temp) => temp.path().to_owned(),
                None => session.directory.clone().ok_or(NO_DESTINATION)?,
            };
            session.busy = true;
            (directory, staging)
        };
        let _slot = UploadSlot {
            transfers: self,
            token,
        };
        let directory = verify_folder(directory).await?;
        let final_path = directory.join(name);
        if staging.is_some() {
            tokio::fs::create_dir_all(final_path.parent().ok_or(BAD_NAME)?)
                .await
                .map_err(|_| IO_ERROR)?;
        }
        let temp = tempfile::Builder::new()
            .prefix(".mini-transfer-")
            .tempfile_in(&directory)
            .map_err(|_| IO_ERROR)?;
        let mut file = tokio::fs::File::from_std(temp.reopen().map_err(|_| IO_ERROR)?);
        let mut remaining = length;
        let mut stream = request.into_body().into_data_stream();
        while let Some(part) = tokio::time::timeout(IDLE_TIMEOUT, stream.next())
            .await
            .map_err(|_| {
                (
                    StatusCode::REQUEST_TIMEOUT,
                    "Kết nối nhận tệp đã hết thời gian chờ.",
                )
            })?
        {
            let bytes = part.map_err(|_| (StatusCode::BAD_REQUEST, "Tệp gửi chưa đầy đủ."))?;
            remaining = remaining
                .checked_sub(bytes.len() as u64)
                .ok_or((StatusCode::BAD_REQUEST, "Kích thước tệp không khớp."))?;
            file.write_all(&bytes).await.map_err(|_| IO_ERROR)?;
        }
        if remaining != 0 {
            return Err((StatusCode::BAD_REQUEST, "Tệp gửi chưa đầy đủ."));
        }
        file.sync_all().await.map_err(|_| IO_ERROR)?;
        drop(file);
        verify_folder(directory).await?;
        let active = self.incoming.lock().map_err(|_| IO_ERROR)?;
        active
            .as_ref()
            .filter(|s| s.link.token == token)
            .ok_or(EXPIRED)?;
        temp.persist_noclobber(&final_path).map_err(|error| {
            if error.error.kind() == io::ErrorKind::AlreadyExists {
                (StatusCode::CONFLICT, "Thư mục đích đã có tệp cùng tên.")
            } else {
                IO_ERROR
            }
        })?;
        Ok(final_path)
    }
}

const BAD_TEXT: UploadError = (
    StatusCode::BAD_REQUEST,
    "Văn bản không hợp lệ hoặc vượt quá giới hạn.",
);
const BAD_NAME: UploadError = (
    StatusCode::BAD_REQUEST,
    "Tên tệp hoặc thư mục không hợp lệ.",
);
const BUSY: UploadError = (StatusCode::CONFLICT, "Đang nhận một tệp khác. Hãy thử lại.");
const NO_DESTINATION: UploadError = (StatusCode::CONFLICT, "Hãy chọn thư mục lưu trên máy tính.");

async fn read_text(req: Request, limit: usize) -> std::result::Result<String, UploadError> {
    let data = tokio::time::timeout(IDLE_TIMEOUT, to_bytes(req.into_body(), limit))
        .await
        .map_err(|_| (StatusCode::REQUEST_TIMEOUT, "Hết thời gian chờ."))?
        .map_err(|_| BAD_TEXT)?;
    let text = std::str::from_utf8(&data).map_err(|_| BAD_TEXT)?;
    Ok(text.to_owned())
}

fn destination(directory: &Path, lang: Language) -> Result<PathBuf> {
    let path = fs::canonicalize(directory).context(lang.text(
        "Không mở được thư mục lưu",
        "Could not open the destination folder",
    ))?;
    ensure!(
        path.is_dir(),
        "{}",
        lang.text("Hãy chọn một thư mục lưu", "Choose a destination folder")
    );
    tempfile::tempfile_in(&path).context(lang.text(
        "Không ghi được vào thư mục lưu",
        "Could not write to the destination folder",
    ))?;
    Ok(path)
}

fn shared_files(paths: &[PathBuf], lang: Language) -> Result<Vec<SharedFile>> {
    paths
        .iter()
        .map(|selected| {
            let name = selected
                .file_name()
                .and_then(|name| name.to_str())
                .context("Invalid file name")?;
            let path = fs::canonicalize(selected).with_context(|| {
                format!(
                    "{} {name}",
                    lang.text("Không mở được tệp", "Could not open file")
                )
            })?;
            let metadata = fs::metadata(&path)?;
            ensure!(
                metadata.is_file(),
                "{name} {}",
                lang.text("không phải là tệp", "is not a file")
            );
            Ok(SharedFile {
                path,
                name: name.to_owned(),
                size: metadata.len(),
                archive: None,
            })
        })
        .collect()
}

fn new_ticket(lang: Language) -> Result<(String, Ticket)> {
    let mut random = [0; 24];
    getrandom::fill(&mut random).map_err(|_| {
        anyhow::anyhow!(
            "{}",
            lang.text(
                "Không tạo được mã ngẫu nhiên",
                "Could not create a random transfer code"
            )
        )
    })?;
    let token = URL_SAFE_NO_PAD.encode(random);
    let ticket = Ticket {
        path: format!("{PREFIX}{token}"),
        expires: Instant::now() + LIFETIME,
    };
    Ok((token, ticket))
}

async fn download(file: SharedFile, headers_only: bool, log: &crate::server::Log) -> Response {
    let result = async {
        let canonical = tokio::fs::canonicalize(&file.path).await.ok()?;
        if canonical != file.path {
            return None;
        }
        let handle = tokio::fs::File::open(canonical).await.ok()?;
        let metadata = handle.metadata().await.ok()?;
        if !metadata.is_file() {
            return None;
        }
        let len = metadata.len();
        let body = if headers_only {
            Body::empty()
        } else {
            log.add(format_args!(
                "{} {}",
                log.language()
                    .text("Đã yêu cầu tải tệp", "File download requested"),
                file.name
            ));
            let archive = file.archive.clone();
            Body::from_stream(ReaderStream::new(handle.take(len)).map(move |chunk| {
                let _ = &archive;
                chunk
            }))
        };
        let filename =
            percent_encoding::utf8_percent_encode(&file.name, percent_encoding::NON_ALPHANUMERIC);
        Some(
            (
                [
                    (
                        header::CONTENT_DISPOSITION,
                        format!("attachment; filename*=UTF-8''{filename}"),
                    ),
                    (header::CONTENT_LENGTH, len.to_string()),
                ],
                body,
            )
                .into_response(),
        )
    }
    .await;
    let Some(mut response) = result else {
        return (StatusCode::NOT_FOUND, "Tệp không còn ở vị trí đã chọn.").into_response();
    };
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        "application/octet-stream".parse().unwrap(),
    );
    response
        .headers_mut()
        .insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    response
}

type UploadError = (StatusCode, &'static str);
const EXPIRED: UploadError = (
    StatusCode::GONE,
    "Mã QR đã hết hạn. Hãy tạo mã mới trên máy tính.",
);
const IO_ERROR: UploadError = (
    StatusCode::INTERNAL_SERVER_ERROR,
    "Máy tính không lưu được tệp.",
);

async fn verify_folder(directory: PathBuf) -> std::result::Result<PathBuf, UploadError> {
    let current = tokio::fs::canonicalize(&directory)
        .await
        .map_err(|_| IO_ERROR)?;
    if current != directory {
        return Err(IO_ERROR);
    }
    Ok(directory)
}

struct UploadSlot<'a> {
    transfers: &'a Transfers,
    token: &'a str,
}

impl Drop for UploadSlot<'_> {
    fn drop(&mut self) {
        if let Ok(mut active) = self.transfers.incoming.lock() {
            if let Some(session) = active.as_mut().filter(|s| s.link.token == self.token) {
                session.busy = false;
            }
        }
    }
}

fn valid_filename(name: &str) -> bool {
    if name.is_empty()
        || name.trim() != name
        || name.starts_with('.')
        || name.ends_with('.')
        || name.encode_utf16().count() > 240
        || name.len() > 255
        || name
            .chars()
            .any(|ch| ch.is_control() || "/\\:<>|\"?*".contains(ch))
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|s| {
            matches!(
                s,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

fn response(content_type: &'static str, body: impl IntoResponse) -> Response {
    ([
        (header::CONTENT_TYPE, content_type),
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"),
    ], body).into_response()
}

const PAGE: &str = include_str!("transfer.html");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifies_after_a_file_is_saved_and_keeps_its_destination() -> Result<()> {
        let inbox = tempfile::tempdir()?;
        let other_inbox = tempfile::tempdir()?;
        let (sender, receiver) = mpsc::channel();
        let transfers = Transfers::new(Some(sender));
        let ticket = transfers.issue(Some(inbox.path()), Language::Vietnamese)?;
        let log = crate::server::Log::default();
        let request = || {
            Request::builder()
                .method(Method::PUT)
                .uri(&ticket.path)
                .header("x-transfer-name", "example.txt")
                .header(header::CONTENT_LENGTH, 4)
                .body(Body::from("test"))
                .unwrap()
        };
        tokio::runtime::Runtime::new()?.block_on(async {
            let response = transfers.respond(request(), &log).await.unwrap();
            assert_eq!(response.status(), StatusCode::CREATED);
            let duplicate = transfers.respond(request(), &log).await.unwrap();
            assert_eq!(duplicate.status(), StatusCode::CONFLICT);
        });
        transfers.issue(Some(other_inbox.path()), Language::Vietnamese)?;
        let path = receiver.try_recv()?;
        assert_eq!(path, fs::canonicalize(inbox.path())?.join("example.txt"));
        assert_eq!(fs::read(path)?, b"test");
        assert!(matches!(
            receiver.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        Ok(())
    }

    #[test]
    fn outgoing_files_are_scoped_to_their_ticket_and_receive_stays_available() -> Result<()> {
        let root = tempfile::tempdir()?;
        let inbox = root.path().join("inbox");
        fs::create_dir(&inbox)?;
        let first = root.path().join("Sách & ghi chú.txt");
        let second = root.path().join("another.txt");
        fs::write(&first, b"first file")?;
        fs::write(&second, b"another file")?;
        let runtime = tokio::runtime::Runtime::new()?;
        runtime.block_on(async {
            let transfers = Transfers::default();
            let log = crate::server::Log::default();
            let incoming = transfers.issue(Some(&inbox), Language::Vietnamese)?;
            let outgoing = transfers.offer(&[first, second], Language::Vietnamese)?;
            let request = |uri: &str, method: Method| {
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .body(Body::empty())
                    .unwrap()
            };
            let state_url = format!("{}/state", outgoing.path);
            let page = transfers
                .respond(request(&state_url, Method::GET), &log)
                .await
                .unwrap();
            assert_eq!(page.status(), StatusCode::OK);
            let bytes = to_bytes(page.into_body(), 65536).await?;
            let state: serde_json::Value = serde_json::from_slice(&bytes)?;
            assert_eq!(state["files"][0]["name"], "Sách & ghi chú.txt");
            assert_eq!(state["files"][1]["name"], "another.txt");
            let address = format!("{}/0", outgoing.path);
            let response = transfers
                .respond(request(&address, Method::HEAD), &log)
                .await
                .unwrap();
            assert_eq!(response.headers()[header::CONTENT_LENGTH], "10");
            let response = transfers
                .respond(request(&address, Method::GET), &log)
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert!(
                response.headers()[header::CONTENT_DISPOSITION]
                    .to_str()?
                    .starts_with("attachment;")
            );
            assert_eq!(
                axum::body::to_bytes(response.into_body(), 1024)
                    .await?
                    .as_ref(),
                b"first file"
            );
            transfers.revoke_outgoing();
            assert_eq!(
                transfers
                    .respond(request(&address, Method::GET), &log)
                    .await
                    .unwrap()
                    .status(),
                StatusCode::GONE
            );
            assert_eq!(
                transfers
                    .respond(request(&incoming.path, Method::GET), &log)
                    .await
                    .unwrap()
                    .status(),
                StatusCode::OK
            );
            Ok(())
        })
    }
}

#[cfg(test)]
mod paired_tests;
