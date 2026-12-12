#[cfg(windows)]
pub(crate) mod windows;

use anyhow::{Result, ensure};
use axum::{
    body::{Body, Bytes},
    http::{Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::stream;
use std::{
    convert::Infallible,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, broadcast, watch};

pub const PREFIX: &str = "/.screen/";
pub const SCRIPT: &str = "/.screen-view.js";
const INVITE_TTL: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Lan,
    Internet,
}

#[derive(Clone)]
pub struct Invitation {
    token: String,
    pub expires: Instant,
}

impl Invitation {
    fn new() -> Result<Self> {
        let mut randomness = [0; 24];
        getrandom::fill(&mut randomness).map_err(|error| anyhow::anyhow!("{error}"))?;
        Ok(Self {
            token: URL_SAFE_NO_PAD.encode(randomness),
            expires: Instant::now() + INVITE_TTL,
        })
    }

    pub fn path(&self) -> String {
        format!("{PREFIX}{}/", self.token)
    }
}

pub struct Frame {
    #[cfg(windows)]
    pub size: [usize; 2],
    #[cfg(windows)]
    pub rgb: Vec<u8>,
    pub jpeg: Bytes,
}

pub struct Feed {
    pub video: watch::Sender<Option<Arc<Frame>>>,
    pub cursor: watch::Sender<Option<[u16; 2]>>,
    pub audio: broadcast::Sender<Bytes>,
    stopped: watch::Sender<bool>,
    viewers: Arc<Semaphore>,
    sound: bool,
    #[cfg(windows)]
    pub video_error: Mutex<Option<String>>,
    #[cfg(windows)]
    pub audio_error: Mutex<Option<String>>,
}

impl Feed {
    fn new(sound: bool) -> Self {
        Self {
            video: watch::channel(None).0,
            cursor: watch::channel(None).0,
            audio: broadcast::channel(10).0,
            stopped: watch::channel(false).0,
            viewers: Arc::new(Semaphore::new(4)),
            sound,
            #[cfg(windows)]
            video_error: Mutex::default(),
            #[cfg(windows)]
            audio_error: Mutex::default(),
        }
    }

    pub fn stopped(&self) -> bool {
        *self.stopped.borrow()
    }

    pub fn stop(&self) {
        self.stopped.send_replace(true);
        self.video.send_replace(None);
    }

    #[cfg(windows)]
    pub fn viewer_count(&self) -> usize {
        4 - self.viewers.available_permits()
    }
}

struct Session {
    invitation: Invitation,
    scope: Scope,
    feed: Arc<Feed>,
}

#[derive(Clone, Default)]
pub struct Shares(Arc<Mutex<Option<Session>>>);

impl Shares {
    pub fn start(&self, scope: Scope, sound: bool) -> Result<(Arc<Feed>, Invitation)> {
        let invitation = Invitation::new()?;
        let feed = Arc::new(Feed::new(sound));
        let mut active = self.0.lock().unwrap();
        if let Some(previous) = active.replace(Session {
            invitation: invitation.clone(),
            scope,
            feed: feed.clone(),
        }) {
            previous.feed.stop();
        }
        Ok((feed, invitation))
    }

    pub fn renew(&self) -> Result<Invitation> {
        let invitation = Invitation::new()?;
        let mut active = self.0.lock().unwrap();
        let session = active
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("No active screen share"))?;
        ensure!(!session.feed.stopped(), "Screen sharing has ended");
        session.invitation = invitation.clone();
        Ok(invitation)
    }

    pub fn stop(&self, scope: Option<Scope>) {
        let mut active = self.0.lock().unwrap();
        if active
            .as_ref()
            .is_some_and(|session| scope.is_none_or(|scope| session.scope == scope))
            && let Some(session) = active.take()
        {
            session.feed.stop();
        }
    }

    pub fn respond(&self, method: &Method, path: &str, scope: Scope) -> Response {
        const HEADERS: [(header::HeaderName, &str); 4] = [
            (header::CACHE_CONTROL, "private, no-store, no-transform"),
            (header::REFERRER_POLICY, "no-referrer"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::X_FRAME_OPTIONS, "DENY"),
        ];
        let mut response = self.route(method, path, scope);
        for (name, value) in HEADERS {
            response
                .headers_mut()
                .insert(name, header::HeaderValue::from_static(value));
        }
        response
    }

    fn route(&self, method: &Method, path: &str, scope: Scope) -> Response {
        if *method != Method::GET {
            return StatusCode::METHOD_NOT_ALLOWED.into_response();
        }
        if path == SCRIPT {
            return (
                [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                concat!(
                    include_str!("qr_session.js"),
                    "\n",
                    include_str!("screen/view.js")
                ),
            )
                .into_response();
        }
        let Some((token, action)) = path
            .strip_prefix(PREFIX)
            .and_then(|suffix| suffix.split_once('/'))
        else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let feed = self.0.lock().unwrap().as_ref().and_then(|session| {
            (session.scope == scope
                && Instant::now() < session.invitation.expires
                && !session.feed.stopped()
                && bool::from(session.invitation.token.as_bytes().ct_eq(token.as_bytes())))
            .then(|| session.feed.clone())
        });
        let Some(feed) = feed else {
            return (StatusCode::GONE, "Liên kết đã hết hạn hoặc phiên đã dừng. / This screen link is no longer available.").into_response();
        };
        match action {
            "" => {
                let page = include_str!("screen/view.html")
                    .replace("%AUDIO%", if feed.sound { "yes" } else { "no" });
                ([(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::CONTENT_SECURITY_POLICY, "default-src 'none'; img-src blob:; media-src 'self' blob:; style-src 'unsafe-inline'; script-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'")], page).into_response()
            }
            "stream" => stream_response(&feed),
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }
}

// Each packet has a type byte followed by a big-endian payload length.
pub fn packet(kind: u8, payload: &[u8]) -> Bytes {
    let mut data = Vec::with_capacity(5 + payload.len());
    data.push(kind);
    data.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    data.extend_from_slice(payload);
    Bytes::from(data)
}

struct Viewer {
    _permit: OwnedSemaphorePermit,
    video: watch::Receiver<Option<Arc<Frame>>>,
    cursor: watch::Receiver<Option<[u16; 2]>>,
    audio: broadcast::Receiver<Bytes>,
    stopped: watch::Receiver<bool>,
    heartbeat: tokio::time::Interval,
}

fn stream_response(feed: &Feed) -> Response {
    let Ok(permit) = feed.viewers.clone().try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let mut video = feed.video.subscribe();
    video.mark_changed();
    let mut cursor = feed.cursor.subscribe();
    cursor.mark_changed();
    let viewer = Viewer {
        _permit: permit,
        video,
        cursor,
        audio: feed.audio.subscribe(),
        stopped: feed.stopped.subscribe(),
        heartbeat: tokio::time::interval(Duration::from_secs(4)),
    };
    let bytes = stream::unfold(viewer, |mut viewer| async {
        while !*viewer.stopped.borrow() {
            let data = tokio::select! {
                biased;
                _ = viewer.stopped.changed() => return None,
                changed = viewer.video.changed() => {
                    changed.ok()?;
                    Some(viewer.video.borrow_and_update().as_ref().map_or_else(
                        || Bytes::from_static(&[3, 0, 0, 0, 0]),
                        |frame| frame.jpeg.clone(),
                    ))
                }
                changed = viewer.cursor.changed() => {
                    changed.ok()?;
                    Some(match *viewer.cursor.borrow_and_update() {
                        Some([x, y]) => {
                            let [x0, x1] = x.to_be_bytes();
                            let [y0, y1] = y.to_be_bytes();
                            packet(4, &[x0, x1, y0, y1])
                        }
                        None => Bytes::from_static(&[4, 0, 0, 0, 0]),
                    })
                }
                sound = viewer.audio.recv() => match sound {
                    Ok(data) => Some(data),
                    Err(broadcast::error::RecvError::Lagged(_)) => None,
                    Err(_) => return None,
                },
                _ = viewer.heartbeat.tick() => Some(Bytes::from_static(&[0, 0, 0, 0, 0])),
            };
            if let Some(data) = data {
                return Some((Ok::<_, Infallible>(data), viewer));
            }
        }
        None
    });
    (
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::CONTENT_ENCODING, "identity"),
        ],
        Body::from_stream(bytes),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::Config,
        server::{Log, Server},
    };
    use futures_util::StreamExt;
    use std::net::{Ipv4Addr, TcpListener};
    use tokio::runtime::Runtime;

    #[test]
    fn cloudflare_counts_ips_until_streams_disconnect_and_accepts_live_limit_changes() -> Result<()>
    {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port().to_string();
        drop(listener);
        let runtime = Runtime::new()?;
        let config: Config = serde_json::from_str(&format!(
            r#"{{"port":"{port}","user":"test","password":"test"}}"#
        ))?;
        assert_eq!(config.cloudflare_device_limit(), 10);
        let log = Log::default();
        let server = Server::start(&config, &runtime, log.clone(), None, Default::default())?;
        let origin = server.cloudflare_origin(&runtime, 0, 1)?;
        let (_, invitation) = server.screens.start(Scope::Internet, false)?;
        let public = format!("http://{}", origin.addr);
        let local = format!("http://{}", server.addr);

        runtime.block_on(async {
            let client = reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .build()?;
            let load = |base: &str, ip: &str| {
                client
                    .get(format!("{base}/"))
                    .basic_auth("test", Some("test"))
                    .header("cf-connecting-ip", ip)
                    .send()
            };
            let stream = client
                .get(format!("{public}{}stream", invitation.path()))
                .header("cf-connecting-ip", "192.0.2.1")
                .send()
                .await?;
            assert_eq!(stream.status(), StatusCode::OK);
            let denied = load(&public, "192.0.2.2").await?;
            assert_eq!(denied.status(), StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(denied.headers()[header::RETRY_AFTER], "1");
            assert_eq!(
                load(&public, "::ffff:192.0.2.1").await?.status(),
                StatusCode::OK
            );
            assert_eq!(load(&local, "192.0.2.2").await?.status(), StatusCode::OK);
            origin.set_device_limit(2);
            assert_eq!(load(&public, "192.0.2.2").await?.status(), StatusCode::OK);
            origin.set_device_limit(1);
            assert_eq!(
                load(&public, "192.0.2.2").await?.status(),
                StatusCode::TOO_MANY_REQUESTS
            );
            let entries = log.entries();
            let mut denials = entries.iter().filter(|entry| entry.contains("(429)"));
            assert!(denials.next().unwrap().contains("192.0.2.2"));
            assert!(denials.next().is_none());

            drop(stream);
            tokio::time::timeout(Duration::from_secs(2), async {
                loop {
                    if load(&public, "192.0.2.2").await?.status() == StatusCode::OK {
                        return Ok::<_, reqwest::Error>(());
                    }
                    tokio::time::sleep(Duration::from_millis(80)).await;
                }
            })
            .await??;
            Ok(())
        })
    }

    #[test]
    fn screens_are_scoped_to_the_chosen_network_until_the_share_stops() -> Result<()> {
        let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = socket.local_addr()?.port().to_string();
        drop(socket);
        let runtime = Runtime::new()?;
        let config = Config {
            port,
            user: "tester".into(),
            password: "test".into(),
            ..Default::default()
        };
        let log = Log::default();
        let server = Server::start(&config, &runtime, log.clone(), None, Default::default())?;
        let origin = server.cloudflare_origin(&runtime, 0, config.cloudflare_device_limit())?;
        let (feed, invitation) = server.screens.start(Scope::Internet, true)?;
        assert!(
            (599..=600).contains(
                &invitation
                    .expires
                    .saturating_duration_since(Instant::now())
                    .as_secs()
            )
        );
        let path = invitation.path();

        runtime.block_on(async {
            let client = reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(4))
                .build()?;
            let local = format!("http://{}{path}", server.addr);
            let external = format!("http://{}{path}", origin.addr);
            assert_eq!(client.get(&local).send().await?.status(), StatusCode::GONE);
            let page = client.get(&external).send().await?.error_for_status()?;
            assert_eq!(
                page.headers()[header::CACHE_CONTROL],
                "private, no-store, no-transform"
            );
            assert!(page.text().await?.contains("data-audio=\"yes\""));

            let photo = packet(1, b"frame");
            feed.video.send_replace(Some(Arc::new(Frame {
                #[cfg(windows)]
                size: [1, 1],
                #[cfg(windows)]
                rgb: vec![0, 0, 0],
                jpeg: photo.clone(),
            })));
            let mut viewer = client
                .get(format!("{external}stream"))
                .send()
                .await?
                .error_for_status()?
                .bytes_stream();
            assert_eq!(viewer.next().await.transpose()?.unwrap(), photo);

            server
                .screens
                .0
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .invitation
                .expires = Instant::now();
            assert_eq!(
                client.get(&external).send().await?.status(),
                StatusCode::GONE
            );
            let second = server.screens.renew()?;
            assert_ne!(path, second.path());
            let refreshed = format!("http://{}{}", origin.addr, second.path());
            assert_eq!(
                client.get(&refreshed).send().await?.status(),
                StatusCode::OK
            );
            assert_eq!(
                client.get(&external).send().await?.status(),
                StatusCode::GONE
            );
            server.screens.stop(Some(Scope::Lan));
            assert_eq!(
                client.get(&refreshed).send().await?.status(),
                StatusCode::OK
            );

            let audio = packet(2, b"audio");
            feed.audio.send(audio.clone())?;
            let next_sound = async {
                while let Some(data) = viewer.next().await.transpose()? {
                    if data == audio {
                        return Ok::<_, anyhow::Error>(true);
                    }
                }
                Ok(false)
            };
            assert!(tokio::time::timeout(Duration::from_secs(2), next_sound).await??);
            server.screens.stop(Some(Scope::Internet));
            assert!(
                tokio::time::timeout(Duration::from_secs(2), viewer.next())
                    .await?
                    .is_none()
            );
            assert_eq!(
                client.get(refreshed).send().await?.status(),
                StatusCode::GONE
            );
            assert!(!log.entries().join("\n").contains(&invitation.token));
            Ok(())
        })
    }
}
