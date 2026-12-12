use super::{Accepted, FileInfo, Prepare, Shared, hex_sha256, tls::ClientCertificate};
use crate::transfer::{IDLE_TIMEOUT, MAX_BYTES, folders, verify_folder};
use axum::{
    Extension, Json,
    extract::{ConnectInfo, Query, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::StreamExt;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{io::AsyncWriteExt, sync::oneshot};

const APPROVAL_TIMEOUT: Duration = Duration::from_secs(90);
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(900);

#[derive(Default)]
pub(super) struct Incoming {
    pub destination: Option<PathBuf>,
    pub session: Option<Session>,
    pub remembered: HashSet<String>,
}

#[derive(Clone)]
pub struct Offer {
    pub id: String,
    pub alias: String,
    pub ip: IpAddr,
    pub count: usize,
    pub bytes: u64,
    pub names: Vec<String>,
    pub can_remember: bool,
}

pub(super) struct Session {
    offer: Offer,
    expires: Instant,
    destination: PathBuf,
    certificate: Option<String>,
    approval: Option<oneshot::Sender<bool>>,
    approved: bool,
    files: BTreeMap<String, File>,
}

#[derive(Clone)]
struct File {
    info: FileInfo,
    relative: PathBuf,
    token: String,
    receiving: bool,
    done: bool,
}

impl Incoming {
    pub fn expire(&mut self) {
        if self
            .session
            .as_ref()
            .is_some_and(|session| session.expires <= Instant::now())
        {
            self.session = None;
        }
    }

    pub fn offer(&self) -> Option<Offer> {
        let session = self.session.as_ref()?;
        session.approval.is_some().then(|| session.offer.clone())
    }

    pub fn decide(&mut self, id: &str, allow: bool, remember: bool) -> Option<(String, String)> {
        self.expire();
        let session = self
            .session
            .as_mut()
            .filter(|session| session.offer.id == id)?;
        let approval = session.approval.take()?;
        session.approved = approval.send(allow).is_ok() && allow;
        if session.approved {
            session.expires = Instant::now() + UPLOAD_TIMEOUT;
        }
        if session.approved && session.offer.can_remember && remember {
            return Some((session.certificate.clone()?, session.offer.alias.clone()));
        }
        None
    }
}

pub(super) async fn prepare(
    State(state): State<Arc<Shared>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Extension(ClientCertificate(certificate)): Extension<ClientCertificate>,
    Json(prepare): Json<Prepare>,
) -> Result<Response, StatusCode> {
    if !super::lan_address(peer.ip()) {
        return Err(StatusCode::FORBIDDEN);
    }
    if prepare.files.is_empty()
        || prepare.files.len() > 128
        || !prepare.info.version.starts_with("2.")
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut files = BTreeMap::new();
    let mut used = HashSet::new();
    let mut total = 0;
    for (id, info) in prepare.files {
        if id.is_empty()
            || id.len() > 128
            || info.id != id
            || info.size > MAX_BYTES
            || info.sha256.as_deref().is_some_and(|sha| !hex_sha256(sha))
        {
            return Err(StatusCode::BAD_REQUEST);
        }
        let relative = folders::relative(&info.file_name).map_err(|_| StatusCode::BAD_REQUEST)?;
        if !used.insert(relative.to_string_lossy().to_lowercase()) {
            return Err(StatusCode::BAD_REQUEST);
        }
        total += info.size;
        files.insert(
            id,
            File {
                info,
                relative,
                token: token()?,
                receiving: false,
                done: false,
            },
        );
    }
    let id = token()?;
    let alias: String = prepare
        .info
        .alias
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect();
    let can_remember = certificate
        .as_ref()
        .is_some_and(|fingerprint| fingerprint.eq_ignore_ascii_case(&prepare.info.fingerprint));
    let accepted = Accepted {
        session_id: id.clone(),
        files: files
            .iter()
            .map(|(id, file)| (id.clone(), file.token.clone()))
            .collect(),
    };
    let decision = {
        let mut incoming = state.incoming.lock().unwrap();
        incoming.expire();
        if incoming.session.is_some() {
            return Err(StatusCode::CONFLICT);
        }
        let destination = incoming.destination.clone().ok_or(StatusCode::FORBIDDEN)?;
        let approved = can_remember
            && certificate
                .as_ref()
                .is_some_and(|fingerprint| incoming.remembered.contains(fingerprint));
        let (approval, decision) = if approved {
            (None, None)
        } else {
            let (approval, decision) = oneshot::channel();
            (Some(approval), Some(decision))
        };
        incoming.session = Some(Session {
            offer: Offer {
                id: id.clone(),
                alias,
                ip: peer.ip(),
                count: files.len(),
                bytes: total,
                names: files
                    .values()
                    .take(4)
                    .map(|file| file.info.file_name.clone())
                    .collect(),
                can_remember,
            },
            expires: Instant::now()
                + if approved {
                    UPLOAD_TIMEOUT
                } else {
                    APPROVAL_TIMEOUT
                },
            destination,
            certificate,
            approval,
            approved,
            files,
        });
        decision
    };
    let Some(decision) = decision else {
        return Ok(Json(accepted).into_response());
    };
    if matches!(
        tokio::time::timeout(APPROVAL_TIMEOUT, decision).await,
        Ok(Ok(true))
    ) {
        return Ok(Json(accepted).into_response());
    }
    let mut incoming = state.incoming.lock().unwrap();
    if incoming
        .session
        .as_ref()
        .is_some_and(|session| session.offer.id == id)
    {
        incoming.session = None;
    }
    Err(StatusCode::FORBIDDEN)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Upload {
    session_id: String,
    file_id: String,
    token: String,
}

pub(super) async fn upload(
    State(state): State<Arc<Shared>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Extension(ClientCertificate(certificate)): Extension<ClientCertificate>,
    Query(upload): Query<Upload>,
    request: Request,
) -> Result<StatusCode, StatusCode> {
    let (directory, file) = {
        let mut incoming = state.incoming.lock().unwrap();
        incoming.expire();
        let session = incoming
            .session
            .as_mut()
            .filter(|session| {
                session.approved
                    && session.offer.id == upload.session_id
                    && session.offer.ip == peer.ip()
                    && session.certificate == certificate
            })
            .ok_or(StatusCode::FORBIDDEN)?;
        let file = session
            .files
            .get_mut(&upload.file_id)
            .filter(|file| file.token == upload.token && !file.done)
            .ok_or(StatusCode::FORBIDDEN)?;
        if file.receiving {
            return Err(StatusCode::CONFLICT);
        }
        file.receiving = true;
        session.expires = Instant::now() + UPLOAD_TIMEOUT;
        (session.destination.clone(), file.clone())
    };

    let _lease = UploadLease {
        state: &state,
        request: &upload,
    };
    let result = stage(request, directory, &file).await;
    let mut incoming = state.incoming.lock().unwrap();
    let session = incoming
        .session
        .as_mut()
        .filter(|session| session.offer.id == upload.session_id)
        .ok_or(StatusCode::FORBIDDEN)?;
    let entry = session.files.get_mut(&upload.file_id).unwrap();
    entry.receiving = false;
    let (temp, target) = result?;
    temp.persist_noclobber(&target).map_err(|err| {
        if err.error.kind() == std::io::ErrorKind::AlreadyExists {
            StatusCode::CONFLICT
        } else {
            StatusCode::INTERNAL_SERVER_ERROR
        }
    })?;
    entry.done = true;
    if session.files.values().all(|file| file.done) {
        incoming.session = None;
    }
    drop(incoming);
    state.log.add(format_args!(
        "LocalSend {} → {}",
        peer.ip(),
        target.display()
    ));
    if let Some(received) = &state.received {
        let _ = received.send(target);
    }
    Ok(StatusCode::OK)
}

struct UploadLease<'a> {
    state: &'a Shared,
    request: &'a Upload,
}

impl Drop for UploadLease<'_> {
    fn drop(&mut self) {
        let mut incoming = self.state.incoming.lock().unwrap();
        if let Some(session) = incoming
            .session
            .as_mut()
            .filter(|session| session.offer.id == self.request.session_id)
        {
            if let Some(file) = session.files.get_mut(&self.request.file_id) {
                file.receiving = false;
            }
        }
    }
}

async fn stage(
    request: Request,
    destination: PathBuf,
    file: &File,
) -> Result<(tempfile::NamedTempFile, PathBuf), StatusCode> {
    let root = verify_folder(destination)
        .await
        .map_err(|_| StatusCode::FORBIDDEN)?;
    let parent = file
        .relative
        .parent()
        .ok_or(StatusCode::BAD_REQUEST)?
        .to_owned();
    let root_for_check = root.clone();
    let directory = tokio::task::spawn_blocking(move || checked_parent(&root_for_check, &parent))
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)??;
    let save_error = StatusCode::INTERNAL_SERVER_ERROR;
    let temp = tempfile::Builder::new()
        .prefix(".localsend-")
        .tempfile_in(&directory)
        .map_err(|_| save_error)?;
    let mut output = tokio::fs::File::from_std(temp.reopen().map_err(|_| save_error)?);
    let mut stream = request.into_body().into_data_stream();
    let mut remaining = file.info.size;
    let mut hash = Sha256::new();
    while let Some(chunk) = tokio::time::timeout(IDLE_TIMEOUT, stream.next())
        .await
        .map_err(|_| StatusCode::REQUEST_TIMEOUT)?
    {
        let bytes = chunk.map_err(|_| StatusCode::BAD_REQUEST)?;
        remaining = remaining
            .checked_sub(bytes.len() as u64)
            .ok_or(StatusCode::BAD_REQUEST)?;
        if file.info.sha256.is_some() {
            hash.update(&bytes);
        }
        output.write_all(&bytes).await.map_err(|_| save_error)?;
    }
    if remaining != 0 {
        return Err(StatusCode::BAD_REQUEST);
    }
    if file
        .info
        .sha256
        .as_deref()
        .is_some_and(|expect| !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(expect))
    {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    output.sync_all().await.map_err(|_| save_error)?;
    drop(output);
    verify_folder(directory)
        .await
        .map_err(|_| StatusCode::FORBIDDEN)?;
    Ok((temp, root.join(&file.relative)))
}

fn checked_parent(root: &Path, parent: &Path) -> Result<PathBuf, StatusCode> {
    let mut current = root.to_owned();
    for name in parent {
        current.push(name);
        match fs::create_dir(&current) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(StatusCode::INTERNAL_SERVER_ERROR),
        }
        let meta = fs::symlink_metadata(&current).map_err(|_| StatusCode::FORBIDDEN)?;
        if !meta.is_dir() || crate::server::is_link(&meta) {
            return Err(StatusCode::FORBIDDEN);
        }
    }
    Ok(current)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Cancel {
    session_id: String,
}

pub(super) async fn cancel(
    State(state): State<Arc<Shared>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Extension(ClientCertificate(certificate)): Extension<ClientCertificate>,
    Query(cancel): Query<Cancel>,
) -> StatusCode {
    let mut incoming = state.incoming.lock().unwrap();
    if incoming.session.as_ref().is_some_and(|session| {
        session.offer.id == cancel.session_id
            && session.offer.ip == peer.ip()
            && session.certificate == certificate
    }) {
        incoming.session = None;
        StatusCode::OK
    } else {
        StatusCode::FORBIDDEN
    }
}

fn token() -> Result<String, StatusCode> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}
