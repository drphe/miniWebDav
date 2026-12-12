mod discovery;
mod receive;
mod tls;
pub use receive::Offer;

use super::{IDLE_TIMEOUT, MAX_BYTES, folders, shared_files};
use crate::{config::Language, server::Log};
use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::{ConnectInfo, DefaultBodyLimit, State},
    routing::{get, post},
};
use axum_server::Handle;
use futures_util::StreamExt;
use rustls::{
    DigitallySignedStruct, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{WebPkiSupportedAlgorithms, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime, pem::PemObject},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};
use tokio::{runtime::Runtime, sync::Notify, task::JoinHandle};
use tokio_util::io::ReaderStream;

pub const PORT: u16 = 53317;
const PEER_TTL: Duration = Duration::from_secs(90);
const API: &str = "/api/localsend/v2";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub alias: String,
    version: String,
    device_model: Option<String>,
    device_type: Option<String>,
    fingerprint: String,
    port: u16,
    protocol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    announce: Option<bool>,
}

impl Info {
    fn announces(&self) -> bool {
        self.announce.unwrap_or(true)
    }
}

#[derive(Clone)]
pub struct Peer {
    pub info: Info,
    pub addr: SocketAddr,
    seen: Instant,
    last_dial: Option<Instant>,
}

impl Peer {
    pub fn same_device(&self, other: &Self) -> bool {
        self.addr == other.addr
            && self
                .info
                .fingerprint
                .eq_ignore_ascii_case(&other.info.fingerprint)
    }

    fn endpoint(&self, route: &str) -> String {
        format!("{}://{}{API}/{route}", self.info.protocol, self.addr)
    }

    fn client(&self, identity: &Identity) -> Result<reqwest::Client> {
        peer_client(
            identity,
            self.info.protocol == "https",
            Some(&self.info.fingerprint),
        )
    }
}

fn peer_client(
    identity: &Identity,
    https: bool,
    fingerprint: Option<&str>,
) -> Result<reqwest::Client> {
    peer_client_with_timeout(identity, https, fingerprint, Some(IDLE_TIMEOUT))
}

fn peer_client_with_timeout(
    identity: &Identity,
    https: bool,
    fingerprint: Option<&str>,
    response_timeout: Option<Duration>,
) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(4))
        .tls_info(https && fingerprint.is_none());
    if let Some(timeout) = response_timeout {
        builder = builder.read_timeout(timeout);
    }
    if https {
        let provider = rustls::crypto::ring::default_provider();
        let algorithms = provider.signature_verification_algorithms;
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(PinnedCert {
                fingerprint: fingerprint.map(str::to_owned),
                algorithms,
            }))
            .with_client_auth_cert(vec![identity.cert.clone()], identity.key.clone_key())?;
        builder = builder.use_preconfigured_tls(config);
    }
    Ok(builder.build()?)
}

#[derive(Debug)]
struct PinnedCert {
    fingerprint: Option<String>,
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for PinnedCert {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if let Some(expected) = &self.fingerprint {
            let actual = format!("{:X}", Sha256::digest(certificate.as_ref()));
            if !expected.eq_ignore_ascii_case(&actual) {
                return Err(rustls::Error::General(
                    "LocalSend certificate does not match discovery".into(),
                ));
            }
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, certificate, signature, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, certificate, signature, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

struct Identity {
    cert: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
}

impl Identity {
    fn load(directory: &Path) -> Result<Self> {
        let mut params = rcgen::CertificateParams::new(vec!["LocalSend".into()])?;
        params.extended_key_usages = vec![
            rcgen::ExtendedKeyUsagePurpose::ServerAuth,
            rcgen::ExtendedKeyUsagePurpose::ClientAuth,
        ];
        let (cert, key) = crate::server::local_tls::identity(directory, "identity", params)?;
        Ok(Self {
            cert: CertificateDer::from_pem_file(cert)?,
            key: PrivateKeyDer::from_pem_file(key)?,
        })
    }
}

struct Shared {
    identity: Arc<Identity>,
    info: Info,
    peers: Mutex<HashMap<SocketAddr, Peer>>,
    interfaces: Mutex<Vec<Ipv4Addr>>,
    refresh: Notify,
    incoming: Mutex<receive::Incoming>,
    log: Log,
    received: Option<mpsc::Sender<PathBuf>>,
}

impl Shared {
    fn remember(&self, ip: IpAddr, info: Info, dial: bool) -> Option<Peer> {
        if !lan_address(ip)
            || info
                .fingerprint
                .eq_ignore_ascii_case(&self.info.fingerprint)
            || info.port == 0
            || !info.version.starts_with("2.")
            || !matches!(info.protocol.as_str(), "http" | "https")
            || info.alias.is_empty()
            || info.alias.len() > 128
            || info.alias.chars().any(char::is_control)
            || info.fingerprint.is_empty()
            || info.fingerprint.len() > 128
            || (info.protocol == "https" && !hex_sha256(&info.fingerprint))
        {
            return None;
        }
        let addr = SocketAddr::new(ip, info.port);
        let mut peer = Peer {
            info,
            addr,
            seen: Instant::now(),
            last_dial: None,
        };
        let mut peers = self.peers.lock().unwrap();
        peers.retain(|_, peer| peer.seen.elapsed() < PEER_TTL);
        if peers.len() >= 128 && !peers.contains_key(&addr) {
            return None;
        }
        peer.last_dial = peers
            .get(&addr)
            .filter(|previous| previous.same_device(&peer))
            .and_then(|previous| previous.last_dial);
        let should_dial = dial
            && peer
                .last_dial
                .is_none_or(|last| last.elapsed() >= Duration::from_secs(8));
        if should_dial {
            peer.last_dial = Some(Instant::now());
        }
        peers.insert(addr, peer.clone());
        (!dial || should_dial).then_some(peer)
    }
}

pub struct LocalSend {
    shared: Arc<Shared>,
    handle: Handle<SocketAddr>,
    listener: JoinHandle<Result<()>>,
    discovery: JoinHandle<()>,
    expiry: JoinHandle<()>,
}

impl LocalSend {
    pub fn start(
        runtime: &Runtime,
        directory: &Path,
        alias: String,
        log: Log,
        received: Option<mpsc::Sender<PathBuf>>,
    ) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT))
            .or_else(|_| TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let _ = rustls::crypto::ring::default_provider().install_default();
        let identity = Arc::new(Identity::load(directory)?);
        let acceptor = tls::Acceptor::new(&identity)?;
        let shared = Arc::new(Shared {
            info: Info {
                alias,
                version: "2.2".into(),
                device_model: Some(crate::APP_NAME.into()),
                device_type: Some("desktop".into()),
                fingerprint: format!("{:X}", Sha256::digest(identity.cert.as_ref())),
                port: addr.port(),
                protocol: "https".into(),
                announce: None,
            },
            identity,
            peers: Mutex::default(),
            interfaces: Mutex::default(),
            refresh: Notify::new(),
            incoming: Mutex::default(),
            log,
            received,
        });
        let app = Router::new()
            .nest(
                API,
                Router::new()
                    .route("/info", get(info))
                    .route("/register", post(register))
                    .route("/prepare-upload", post(receive::prepare))
                    .route("/upload", post(receive::upload))
                    .route("/cancel", post(receive::cancel)),
            )
            .layer(DefaultBodyLimit::max(256 * 1024))
            .with_state(shared.clone());
        let handle = Handle::new();
        let server_handle = handle.clone();
        let listener = runtime.spawn(async move {
            axum_server::from_tcp(listener)?
                .acceptor(acceptor)
                .handle(server_handle)
                .serve(app.into_make_service_with_connect_info::<SocketAddr>())
                .await?;
            Ok(())
        });
        let discovery = runtime.spawn(discovery::run(shared.clone()));
        let incoming = shared.clone();
        let expiry = runtime.spawn(async move {
            let mut timer = tokio::time::interval(Duration::from_secs(2));
            loop {
                timer.tick().await;
                incoming.incoming.lock().unwrap().expire();
            }
        });
        Ok(Self {
            shared,
            handle,
            listener,
            discovery,
            expiry,
        })
    }

    pub fn peers(&self) -> Vec<Peer> {
        let peers = self.shared.peers.lock().unwrap();
        let mut result: Vec<Peer> = peers
            .values()
            .filter(|peer| peer.seen.elapsed() < PEER_TTL)
            .cloned()
            .collect();
        result.sort_by(|a, b| a.info.alias.cmp(&b.info.alias).then(a.addr.cmp(&b.addr)));
        result
    }

    pub fn listener_finished(&self) -> bool {
        self.listener.is_finished()
    }

    pub fn refresh(&self) {
        self.shared.refresh.notify_one();
    }

    pub fn addresses(&self) -> Vec<SocketAddr> {
        self.shared
            .interfaces
            .lock()
            .unwrap()
            .iter()
            .map(|ip| SocketAddr::new((*ip).into(), self.shared.info.port))
            .collect()
    }

    pub fn find(&self, runtime: &Runtime, endpoint: SocketAddr) -> JoinHandle<Result<Peer>> {
        let shared = self.shared.clone();
        runtime.spawn(discovery::find_at(shared, endpoint))
    }

    pub fn set_destination(&self, path: &std::path::Path, lang: Language) -> Result<()> {
        let path = super::destination(path, lang)?;
        self.shared.incoming.lock().unwrap().destination = Some(path);
        Ok(())
    }

    pub fn pending(&self) -> Option<Offer> {
        self.shared.incoming.lock().unwrap().offer()
    }

    pub fn decide(&self, id: &str, allow: bool, remember: bool) -> Option<(String, String)> {
        self.shared
            .incoming
            .lock()
            .unwrap()
            .decide(id, allow, remember)
    }

    pub fn set_remembered_devices(&self, devices: &BTreeMap<String, String>) {
        self.shared.incoming.lock().unwrap().remembered = devices.keys().cloned().collect();
    }

    pub fn send(
        &self,
        runtime: &Runtime,
        peer: Peer,
        files: Vec<PathBuf>,
        pin: String,
        lang: Language,
    ) -> JoinHandle<Result<usize>> {
        let info = self.shared.info.clone();
        let identity = self.shared.identity.clone();
        let shared = self.shared.clone();
        runtime.spawn(async move {
            let result = send_files(peer.clone(), info, identity, files, pin, lang).await;
            if result.as_ref().err().and_then(|e| e.downcast_ref::<reqwest::Error>())
                .is_some_and(reqwest::Error::is_connect) {
                let mut peers = shared.peers.lock().unwrap();
                if peers.get(&peer.addr).is_some_and(|saved| saved.same_device(&peer) && saved.seen <= peer.seen) {
                    peers.remove(&peer.addr);
                }
                shared.refresh.notify_one();
                return result.with_context(|| format!("{} ({})", lang.text(
                    "Không kết nối được LocalSend. Hãy mở LocalSend trên thiết bị nhận cùng Wi-Fi, rồi quét lại",
                    "Could not reach LocalSend. Open LocalSend on the receiver on the same Wi-Fi and rescan",
                ), peer.addr));
            }
            result
        })
    }
}

impl Drop for LocalSend {
    fn drop(&mut self) {
        self.shared.incoming.lock().unwrap().session = None;
        self.handle.shutdown();
        self.discovery.abort();
        self.expiry.abort();
        self.listener.abort();
    }
}

async fn info(State(state): State<Arc<Shared>>) -> Json<Info> {
    Json(state.info.clone())
}

async fn register(
    State(state): State<Arc<Shared>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(info): Json<Info>,
) -> Json<Info> {
    state.remember(addr.ip(), info, false);
    Json(state.info.clone())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct FileInfo {
    id: String,
    file_name: String,
    size: u64,
    file_type: String,
    sha256: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Prepare {
    info: Info,
    files: BTreeMap<String, FileInfo>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Accepted {
    session_id: String,
    files: BTreeMap<String, String>,
}

async fn send_files(
    peer: Peer,
    info: Info,
    identity: Arc<Identity>,
    paths: Vec<PathBuf>,
    pin: String,
    lang: Language,
) -> Result<usize> {
    let files = tokio::task::spawn_blocking(move || -> Result<Vec<_>> {
        paths
            .iter()
            .map(|path| {
                if path.is_dir() {
                    folders::archive(path)
                } else {
                    shared_files(std::slice::from_ref(path), lang).map(|mut files| files.remove(0))
                }
            })
            .collect()
    })
    .await??;
    ensure!(
        !files.is_empty() && files.len() <= 128,
        "Choose 1 to 128 files or folders"
    );
    let mut manifest = BTreeMap::new();
    for (index, file) in files.iter().enumerate() {
        ensure!(file.size <= MAX_BYTES, "{} exceeds 2 GB", file.name);
        let id = index.to_string();
        manifest.insert(
            id.clone(),
            FileInfo {
                id,
                file_name: file.name.clone(),
                size: file.size,
                file_type: mime_guess::from_path(&file.name)
                    .first_or_octet_stream()
                    .to_string(),
                sha256: None,
            },
        );
    }
    let client = peer.client(&identity)?;
    let mut prepare = client.post(peer.endpoint("prepare-upload"));
    if !pin.is_empty() {
        prepare = prepare.query(&[("pin", pin.as_str())]);
    }
    let response = prepare
        .json(&Prepare {
            info,
            files: manifest,
        })
        .send()
        .await
        .map_err(reqwest::Error::without_url)?;
    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        anyhow::bail!(
            "{}",
            lang.text(
                "Thiết bị yêu cầu mã PIN hợp lệ.",
                "The device requires a valid PIN."
            )
        );
    }
    if response.status() == reqwest::StatusCode::FORBIDDEN {
        anyhow::bail!(
            "{}",
            lang.text(
                "Thiết bị đã từ chối nhận.",
                "The device declined the transfer."
            )
        );
    }
    if response.status() == reqwest::StatusCode::NO_CONTENT {
        return Ok(0);
    }
    let session: Accepted = response.error_for_status()?.json().await?;
    let upload_client = peer_client_with_timeout(
        &identity,
        peer.info.protocol == "https",
        Some(&peer.info.fingerprint),
        None,
    )?;
    let result = async {
        let mut sent = 0;
        for (id, token) in &session.files {
            let file = files
                .get(id.parse::<usize>()?)
                .context("Unknown LocalSend file ID")?;
            let activity = Arc::new(Mutex::new(Instant::now()));
            let body_activity = Arc::clone(&activity);
            let stream = ReaderStream::new(tokio::fs::File::open(&file.path).await?).map(move |chunk| {
                if chunk.is_ok() { *body_activity.lock().unwrap() = Instant::now(); }
                chunk
            });
            let upload = upload_client
                .post(peer.endpoint("upload"))
                .query(&[
                    ("sessionId", session.session_id.as_str()),
                    ("fileId", id.as_str()),
                    ("token", token.as_str()),
                ])
                .header(reqwest::header::CONTENT_LENGTH, file.size)
                .body(reqwest::Body::wrap_stream(stream))
                .send();
            tokio::select! {
                biased;
                response = upload => { response.and_then(reqwest::Response::error_for_status).map_err(reqwest::Error::without_url)?; }
                _ = upload_stalled(&activity, IDLE_TIMEOUT) => anyhow::bail!("{}", lang.text(
                    "Gửi tệp bị gián đoạn vì kết nối không tiến triển.",
                    "The upload stalled without network progress.",
                )),
            }
            sent += 1;
        }
        Ok(sent)
    }
    .await;
    if result.is_err() {
        let _ = client
            .post(peer.endpoint("cancel"))
            .query(&[("sessionId", &session.session_id)])
            .timeout(Duration::from_secs(4))
            .send()
            .await;
    }
    result
}

async fn upload_stalled(activity: &Mutex<Instant>, idle: Duration) {
    loop {
        let last = *activity.lock().unwrap();
        if last.elapsed() >= idle {
            return;
        }
        tokio::time::sleep_until((last + idle).into()).await;
    }
}

fn hex_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn lan_address(ip: IpAddr) -> bool {
    let IpAddr::V4(ip) = ip else {
        return false;
    };
    let octets = ip.octets();
    ip.is_private()
        || ip.is_link_local()
        || ip.is_loopback()
        || (octets[0] == 100 && (64..=127).contains(&octets[1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_upload_keeps_running_while_bytes_continue() -> Result<()> {
        let runtime = Runtime::new()?;
        runtime.block_on(async {
            let idle = Duration::from_millis(160);
            let activity = Arc::new(Mutex::new(Instant::now()));
            let chunks = Arc::clone(&activity);
            let feed = async move {
                for _ in 0..5 {
                    tokio::time::sleep(Duration::from_millis(55)).await;
                    *chunks.lock().unwrap() = Instant::now();
                }
            };
            tokio::select! {
                _ = feed => {}
                _ = upload_stalled(&activity, idle) => anyhow::bail!("Active transfer was interrupted"),
            }
            tokio::time::timeout(Duration::from_secs(1), upload_stalled(&activity, idle)).await?;
            Ok(())
        })
    }

    #[test]
    fn recognizes_v22_announcements_and_v21_replies() -> Result<()> {
        let announcement = r#"{
            "alias":"Phone","version":"2.2","fingerprint":"fixture",
            "port":53317,"protocol":"http","deviceType":"mobile"
        }"#;
        let decoded: Info = serde_json::from_str(announcement)?;
        assert!(decoded.announces());
        let old_reply = r#"{
            "alias":"Old phone","version":"2.1","fingerprint":"legacy",
            "port":53317,"protocol":"http","announce":false
        }"#;
        assert!(!serde_json::from_str::<Info>(old_reply)?.announces());
        Ok(())
    }

    #[test]
    fn remembers_only_certificate_verified_devices_and_accepts_their_next_transfer() -> Result<()> {
        let runtime = Runtime::new()?;
        let root = tempfile::tempdir()?;
        let inbox = root.path().join("inbox");
        std::fs::create_dir(&inbox)?;
        let payload = root.path().join("hello.txt");
        std::fs::write(&payload, b"LocalSend interoperability")?;
        let sender_data = root.path().join("sender");
        let sender = LocalSend::start(
            &runtime,
            &sender_data,
            "Test sender".into(),
            Log::default(),
            None,
        )?;
        let receiver = LocalSend::start(
            &runtime,
            &root.path().join("receiver"),
            "Test receiver".into(),
            Log::default(),
            None,
        )?;
        assert_eq!(
            Identity::load(&sender_data)?.cert,
            sender.shared.identity.cert
        );
        receiver.set_destination(&inbox, Language::English)?;
        let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let peer = sender
            .shared
            .remember(ip, receiver.shared.info.clone(), false)
            .unwrap();
        runtime.block_on(async {
            let discovered = discovery::find_at(sender.shared.clone(), peer.addr).await?;
            assert!(discovered.same_device(&peer));
            assert!(
                receiver
                    .peers()
                    .iter()
                    .any(|peer| peer.info.alias == "Test sender")
            );

            let pending = || async {
                tokio::time::timeout(Duration::from_secs(6), async {
                    loop {
                        if let Some(offer) = receiver.pending() {
                            break offer;
                        }
                        tokio::time::sleep(Duration::from_millis(15)).await;
                    }
                })
                .await
            };
            let task = sender.send(
                &runtime,
                peer.clone(),
                vec![payload],
                String::new(),
                Language::English,
            );
            let offer = pending().await?;
            assert_eq!(offer.count, 1);
            assert_eq!(offer.names, ["hello.txt"]);
            assert!(offer.can_remember);
            assert!(!inbox.join("hello.txt").exists());
            let (fingerprint, alias) = receiver.decide(&offer.id, true, true).unwrap();
            assert_eq!(fingerprint, sender.shared.info.fingerprint);
            receiver.set_remembered_devices(&BTreeMap::from([(fingerprint, alias)]));
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(8), task).await???,
                1
            );
            assert_eq!(
                std::fs::read(inbox.join("hello.txt"))?,
                b"LocalSend interoperability"
            );

            let later = root.path().join("later.txt");
            std::fs::write(&later, b"automatic transfer")?;
            let task = sender.send(
                &runtime,
                peer.clone(),
                vec![later.clone()],
                String::new(),
                Language::English,
            );
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(5), task).await???,
                1
            );
            assert_eq!(
                std::fs::read(inbox.join("later.txt"))?,
                b"automatic transfer"
            );
            assert!(receiver.pending().is_none());

            let client = reqwest::Client::builder()
                .no_proxy()
                .danger_accept_invalid_certs(true)
                .build()?;
            let offer = Prepare {
                info: sender.shared.info.clone(),
                files: BTreeMap::from([(
                    "0".into(),
                    FileInfo {
                        id: "0".into(),
                        file_name: "unverified.txt".into(),
                        size: 1,
                        file_type: "text/plain".into(),
                        sha256: None,
                    },
                )]),
            };
            let attempt = runtime.spawn(
                client
                    .post(peer.endpoint("prepare-upload"))
                    .json(&offer)
                    .send(),
            );
            let unverified = pending().await?;
            assert!(!unverified.can_remember);
            assert!(receiver.decide(&unverified.id, false, true).is_none());
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(5), attempt)
                    .await???
                    .status(),
                403
            );

            receiver.set_remembered_devices(&BTreeMap::new());
            let task = sender.send(
                &runtime,
                peer,
                vec![later],
                String::new(),
                Language::English,
            );
            let after_forgetting = pending().await?;
            assert!(after_forgetting.can_remember);
            assert!(receiver.decide(&after_forgetting.id, false, true).is_none());
            assert!(
                tokio::time::timeout(Duration::from_secs(5), task)
                    .await??
                    .is_err()
            );
            Ok(())
        })
    }
}
