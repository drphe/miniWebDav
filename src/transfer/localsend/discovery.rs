use super::{Info, PORT, Peer, Shared, lan_address, peer_client};
use anyhow::{Context, Result, bail, ensure};
use if_addrs::{IfAddr, IfOperStatus};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    future::pending,
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::Arc,
    time::Duration,
};
use tokio::net::UdpSocket;

const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 167);
const TARGET: SocketAddrV4 = SocketAddrV4::new(GROUP, PORT);
const REGISTER_TIMEOUT: Duration = Duration::from_secs(3);
const IPHONE_RECEIVER: &str = "_tranferit-recv._tcp.local.";

struct PhoneDiscovery {
    daemon: mdns_sd::ServiceDaemon,
    events: mdns_sd::Receiver<mdns_sd::ServiceEvent>,
    addresses: BTreeMap<String, Vec<SocketAddr>>,
}

impl PhoneDiscovery {
    fn start() -> Result<Self> {
        let daemon = mdns_sd::ServiceDaemon::new()?;
        let events = daemon.browse(IPHONE_RECEIVER)?;
        Ok(Self {
            daemon,
            events,
            addresses: BTreeMap::new(),
        })
    }

    async fn receive(phone: &Option<Self>) -> Option<mdns_sd::ServiceEvent> {
        match phone {
            Some(phone) => phone.events.recv_async().await.ok(),
            None => pending().await,
        }
    }
}

impl Drop for PhoneDiscovery {
    fn drop(&mut self) {
        let _ = self.daemon.stop_browse(IPHONE_RECEIVER);
        let _ = self.daemon.shutdown();
    }
}

#[derive(Default)]
struct Multicast {
    interfaces: Vec<Ipv4Addr>,
    receiver: Option<UdpSocket>,
    senders: Vec<UdpSocket>,
}

impl Multicast {
    fn refresh(&mut self, state: &Shared) {
        let mut interfaces = interfaces();
        if interfaces.is_empty() {
            interfaces.push(Ipv4Addr::UNSPECIFIED);
        }
        if self.interfaces == interfaces && self.receiver.is_some() && !self.senders.is_empty() {
            return;
        }
        if self.interfaces != interfaces {
            state.peers.lock().unwrap().clear();
        }
        self.receiver = None;
        self.senders.clear();
        let mut addresses = state.interfaces.lock().unwrap();
        *addresses = interfaces
            .iter()
            .copied()
            .filter(|ip| !ip.is_unspecified())
            .collect();
        drop(addresses);

        let result = listener(&interfaces);
        if let Err(error) = &result {
            if self.interfaces != interfaces {
                state
                    .log
                    .add(format_args!("LocalSend · UDP {PORT}: {error}"));
            }
        }
        self.receiver = result.ok();
        self.senders = interfaces
            .iter()
            .filter_map(|ip| sender(*ip).ok())
            .collect();
        self.interfaces = interfaces;
    }

    async fn announce(&self, info: &Info, announce: bool) {
        let mut outgoing = info.clone();
        outgoing.announce = Some(announce);
        let bytes = serde_json::to_vec(&outgoing).expect("serialize LocalSend announcement");
        for sender in &self.senders {
            let _ = sender.send_to(&bytes, TARGET).await;
        }
    }

    async fn receive(&self, buffer: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        match &self.receiver {
            Some(socket) => socket.recv_from(buffer).await,
            None => pending().await,
        }
    }
}

fn interfaces() -> Vec<Ipv4Addr> {
    // Include Wi-Fi even when a VPN or Ethernet owns the default route.
    let mut addresses = BTreeSet::new();
    for interface in if_addrs::get_if_addrs().unwrap_or_default() {
        if interface.is_p2p()
            || !matches!(
                interface.oper_status,
                IfOperStatus::Up | IfOperStatus::Unknown
            )
        {
            continue;
        }
        if let IfAddr::V4(address) = interface.addr {
            if lan_address(address.ip.into()) && !address.ip.is_loopback() {
                addresses.insert(address.ip);
            }
        }
    }
    if addresses.is_empty() {
        addresses.extend(crate::server::local_ip());
    }
    addresses.into_iter().collect()
}

fn socket() -> io::Result<socket2::Socket> {
    socket2::Socket::new(
        socket2::Domain::IPV4,
        socket2::Type::DGRAM,
        Some(socket2::Protocol::UDP),
    )
}

fn listener(interfaces: &[Ipv4Addr]) -> io::Result<UdpSocket> {
    let socket = socket()?;
    socket.set_reuse_address(true)?;
    socket.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, PORT).into())?;
    let mut joined = false;
    let mut error = None;
    for ip in interfaces {
        match socket.join_multicast_v4(&GROUP, ip) {
            Ok(()) => joined = true,
            Err(cause) => error = Some(cause),
        }
    }
    if !joined {
        if let Some(error) = error {
            return Err(error);
        }
    }
    socket.set_nonblocking(true)?;
    UdpSocket::from_std(socket.into())
}

fn sender(ip: Ipv4Addr) -> io::Result<UdpSocket> {
    let socket = socket()?;
    socket.bind(&SocketAddrV4::new(ip, 0).into())?;
    socket.set_multicast_if_v4(&ip)?;
    socket.set_multicast_ttl_v4(1)?;
    socket.set_nonblocking(true)?;
    UdpSocket::from_std(socket.into())
}

pub(super) async fn run(state: Arc<Shared>) {
    let mut multicast = Multicast::default();
    let mut timer = tokio::time::interval(Duration::from_secs(5));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_socket_error = None::<std::time::Instant>;
    let budget = Arc::new(tokio::sync::Semaphore::new(12));
    let (legacy_reply, mut replies) = tokio::sync::mpsc::channel(12);
    let mut buffer = [0u8; 4096];
    let mut phone = PhoneDiscovery::start().ok();
    loop {
        tokio::select! {
            _ = timer.tick() => {
                multicast.refresh(&state);
                multicast.announce(&state.info, true).await;
            }
            _ = state.refresh.notified() => {
                multicast.receiver = None;
                multicast.refresh(&state);
                multicast.announce(&state.info, true).await;
                if let Some(discovery) = &phone {
                    for addr in discovery.addresses.values().flatten().copied().take(16) {
                        probe_phone(&state, addr, &budget);
                    }
                }
            }
            Some(()) = replies.recv() => multicast.announce(&state.info, false).await,
            event = PhoneDiscovery::receive(&phone) => match event {
                Some(mdns_sd::ServiceEvent::ServiceResolved(info)) => {
                    let Some(discovery) = &mut phone else { continue; };
                    if discovery.addresses.len() >= 64 && !discovery.addresses.contains_key(info.get_fullname()) {
                        continue;
                    }
                    let addresses: Vec<_> = info.get_addresses_v4().into_iter().take(4)
                        .map(|ip| SocketAddr::new(ip.into(), info.get_port()))
                        .filter(|addr| lan_address(addr.ip()) && !addr.ip().is_loopback() && addr.port() != 0)
                        .collect();
                    for addr in addresses.iter().copied() { probe_phone(&state, addr, &budget); }
                    discovery.addresses.insert(info.get_fullname().to_owned(), addresses);
                }
                Some(mdns_sd::ServiceEvent::ServiceRemoved(_, name)) => {
                    if let Some(addresses) = phone.as_mut().and_then(|item| item.addresses.remove(&name)) {
                        let mut peers = state.peers.lock().unwrap();
                        for addr in addresses { peers.remove(&addr); }
                    }
                }
                None => phone = None,
                _ => {}
            },
            result = multicast.receive(&mut buffer) => {
                let (length, addr) = match result {
                    Ok(packet) => packet,
                    Err(error) => {
                        if last_socket_error.is_none_or(|last| last.elapsed() >= Duration::from_secs(30)) {
                            state.log.add(format_args!("LocalSend · UDP {PORT}: {error}"));
                            last_socket_error = Some(std::time::Instant::now());
                        }
                        multicast.receiver = None;
                        timer.reset_after(Duration::from_secs(1));
                        continue;
                    }
                };
                let Ok(info) = serde_json::from_slice::<Info>(&buffer[..length]) else { continue; };
                if !info.announces() {
                    state.remember(addr.ip(), info, false);
                    continue;
                }
                let Ok(permit) = budget.clone().try_acquire_owned() else { continue; };
                let use_legacy_reply = info.announce == Some(true) && matches!(info.version.as_str(), "2.0" | "2.1");
                let Some(peer) = state.remember(addr.ip(), info, true) else { continue; };
                let state = state.clone();
                let reply = legacy_reply.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    if let Err(error) = dial(&state, &peer).await {
                        state.log.add(format_args!("LocalSend · {} · {error:#}", peer.addr));
                        if use_legacy_reply {
                            let _ = reply.try_send(());
                        }
                    }
                });
            }
        }
    }
}

fn probe_phone(state: &Arc<Shared>, address: SocketAddr, budget: &Arc<tokio::sync::Semaphore>) {
    let Ok(permit) = budget.clone().try_acquire_owned() else {
        return;
    };
    let state = state.clone();
    tokio::spawn(async move {
        let _permit = permit;
        let _ = register_address(&state, address, "http").await;
    });
}

async fn dial(state: &Shared, peer: &Peer) -> Result<()> {
    let info = registration(
        state,
        peer.addr,
        &peer.info.protocol,
        Some(&peer.info.fingerprint),
    )
    .await?;
    if peer
        .info
        .fingerprint
        .eq_ignore_ascii_case(&info.fingerprint)
    {
        state.remember(peer.addr.ip(), info, false);
    }
    Ok(())
}

pub(super) async fn find_at(state: Arc<Shared>, endpoint: SocketAddr) -> Result<Peer> {
    ensure!(
        lan_address(endpoint.ip()) && endpoint.port() != 0,
        "Enter a local IPv4 address"
    );
    // This request identifies the device. File sends use the observed TLS fingerprint.
    for scheme in ["https", "http"] {
        if let Ok(peer) = register_address(&state, endpoint, scheme).await {
            return Ok(peer);
        }
    }
    bail!("LocalSend · {endpoint}")
}

async fn register_address(state: &Shared, endpoint: SocketAddr, scheme: &str) -> Result<Peer> {
    let info = registration(state, endpoint, scheme, None).await?;
    state
        .remember(endpoint.ip(), info, false)
        .context("Invalid LocalSend device")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegisterResponse {
    alias: String,
    version: String,
    device_model: Option<String>,
    device_type: Option<String>,
    #[serde(default)]
    fingerprint: String,
}

async fn registration(
    state: &Shared,
    endpoint: SocketAddr,
    scheme: &str,
    expected_fingerprint: Option<&str>,
) -> Result<Info> {
    let response = peer_client(&state.identity, scheme == "https", expected_fingerprint)?
        .post(format!("{scheme}://{endpoint}{}/register", super::API))
        .timeout(REGISTER_TIMEOUT)
        .json(&state.info)
        .send()
        .await?
        .error_for_status()?;
    let authenticated_fingerprint = match (scheme, expected_fingerprint) {
        ("https", Some(pinned)) => Some(pinned.to_owned()),
        ("https", None) => {
            let der = response
                .extensions()
                .get::<reqwest::tls::TlsInfo>()
                .and_then(reqwest::tls::TlsInfo::peer_certificate)
                .context("Missing TLS certificate")?;
            Some(format!("{:X}", Sha256::digest(der)))
        }
        _ => None,
    };
    let remote = response.json::<RegisterResponse>().await?;
    // The v2 response omits the port and protocol. The connection already knows both.
    Ok(Info {
        alias: remote.alias,
        version: remote.version,
        device_model: remote.device_model,
        device_type: remote.device_type,
        fingerprint: authenticated_fingerprint.unwrap_or(remote.fingerprint),
        port: endpoint.port(),
        protocol: scheme.into(),
        announce: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::Log;
    use crate::transfer::localsend::{Identity, LocalSend, tls};
    use axum::{Json, Router, routing::post};
    use std::net::TcpListener;
    use tokio::runtime::Runtime;

    #[test]
    fn discovers_a_v2_peer_when_its_registration_response_omits_port_and_protocol() -> Result<()> {
        let runtime = Runtime::new()?;
        let root = tempfile::tempdir()?;
        let local = LocalSend::start(
            &runtime,
            &root.path().join("local"),
            "Local fixture".into(),
            Log::default(),
            None,
        )?;
        let identity = Identity::load(&root.path().join("remote"))?;
        let fingerprint = format!("{:X}", Sha256::digest(identity.cert.as_ref()));
        let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        socket.set_nonblocking(true)?;
        let endpoint = socket.local_addr()?;

        runtime.block_on(async {
            let router = Router::new().route(
                "/api/localsend/v2/register",
                post(|| async {
                    Json(serde_json::json!({
                        "alias": "LocalSend phone",
                        "version": "2.2",
                        "deviceModel": "Test handset",
                        "deviceType": "mobile",
                        "download": false
                    }))
                }),
            );
            let server = axum_server::from_tcp(socket)?.acceptor(tls::Acceptor::new(&identity)?);
            let task = tokio::spawn(server.serve(router.into_make_service()));
            let announcement = Info {
                alias: "Initial announcement".into(),
                fingerprint: fingerprint.clone(),
                port: endpoint.port(),
                ..local.shared.info.clone()
            };
            let peer = local
                .shared
                .remember(endpoint.ip(), announcement, true)
                .unwrap();
            dial(&local.shared, &peer).await?;
            let discovered = local.peers().into_iter().find(|peer| peer.addr == endpoint);
            assert_eq!(discovered.unwrap().info.alias, "LocalSend phone");

            let manual = find_at(local.shared.clone(), endpoint).await?;
            assert_eq!(manual.addr, endpoint);
            assert_eq!(manual.info.protocol, "https");
            assert_eq!(manual.info.fingerprint, fingerprint);
            assert!(
                registration(&local.shared, endpoint, "https", Some(&"0".repeat(64)))
                    .await
                    .is_err()
            );
            task.abort();
            Ok(())
        })
    }
}
