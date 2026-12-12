mod credential;

use crate::{
    config::{Config, TunnelMode},
    server::{CloudflareOrigin, Server},
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
};
use tokio::runtime::Runtime;

#[cfg(embedded_cloudflared)]
use {
    sha2::{Digest, Sha256},
    std::{fs, io, path::Path},
};

pub use credential::{has_token, save_token};

const ORIGIN_PORT: u16 = 53318;
pub const ORIGIN_URL: &str = "http://127.0.0.1:53318";
pub const DASHBOARD: &str = "https://one.dash.cloudflare.com/";

pub fn edge_addresses_unavailable(message: &str) -> bool {
    message.contains("there are no free edge addresses left to resolve to")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    pub url: String,
    pub protocol: String,
    pub location: String,
}

pub enum Event {
    State(Option<Connection>),
    Issue(String),
}

pub struct Tunnel {
    child: Child,
    #[cfg(windows)]
    _job: std::os::windows::io::OwnedHandle,
    origin: CloudflareOrigin,
    _files: tempfile::TempDir,
    events: mpsc::Receiver<Event>,
}

impl Tunnel {
    pub fn launch(
        server: &Server,
        runtime: &Runtime,
        config: &Config,
        recover_edge: bool,
    ) -> Result<Self> {
        let lang = config.language;
        let (port, public_url, token) = match config.tunnel_mode {
            TunnelMode::Quick => (0, None, None),
            TunnelMode::Named => (
                ORIGIN_PORT,
                Some(named_url(&config.tunnel_hostname).context(lang.text(
                    "Nhập tên miền HTTPS công khai của tunnel",
                    "Enter the tunnel’s public HTTPS hostname",
                ))?),
                Some(credential::load_token().context(lang.text(
                    "Lưu token từ Cloudflare Zero Trust trước khi bật tunnel tên miền",
                    "Save the Cloudflare Zero Trust token before starting a named tunnel",
                ))?),
            ),
        };
        let origin = server
            .cloudflare_origin(runtime, port, config.cloudflare_device_limit())
            .with_context(|| {
                lang.text(
                    "Không mở được cổng Cloudflare nội bộ",
                    "Could not open the local Cloudflare port",
                )
            })?;
        let files = tempfile::tempdir()?;
        let program = executable().context(lang.text(
            "Không chuẩn bị được tệp cloudflared",
            "Could not prepare the cloudflared executable",
        ))?;
        let empty_config = files.path().join("config.yml");
        std::fs::write(&empty_config, "{}\n")?;
        let mut command = Command::new(program);
        command
            .arg("tunnel")
            .arg("--config")
            .arg(empty_config)
            .args([
                "--no-autoupdate",
                "--output",
                "json",
                "--loglevel",
                "info",
                "--protocol",
                if recover_edge {
                    "http2"
                } else {
                    config.cloudflare_protocol.argument()
                },
                "--edge-ip-version",
                if recover_edge {
                    "auto"
                } else {
                    config.cloudflare_edge_ip_version()
                },
                "--metrics",
                "127.0.0.1:0",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .env_remove("TUNNEL_TOKEN")
            .env_remove("TUNNEL_TOKEN_FILE")
            .env_remove("TUNNEL_URL")
            .env_remove("TUNNEL_EDGE")
            .env_remove("TUNNEL_EDGE_BIND_ADDRESS");
        if let Some(token) = &token {
            command.arg("run").env("TUNNEL_TOKEN", token);
        } else {
            command.args(["--url", &format!("http://{}", origin.addr)]);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = command.spawn().context("Could not start cloudflared")?;
        #[cfg(windows)]
        let job = match job_for(&child) {
            Ok(job) => job,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error).context("Could not attach cloudflared to TranferIt");
            }
        };
        let stderr = child.stderr.take().expect("cloudflared stderr pipe");
        let (sender, events) = mpsc::channel();
        thread::spawn(move || {
            let mut state = TunnelLog {
                url: public_url,
                connections: BTreeMap::new(),
            };
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                for event in state.observe(&line, token.as_deref()) {
                    if sender.send(event).is_err() {
                        return;
                    }
                }
            }
        });
        Ok(Self {
            child,
            #[cfg(windows)]
            _job: job,
            origin,
            _files: files,
            events,
        })
    }

    pub fn next(&self) -> std::result::Result<Event, mpsc::TryRecvError> {
        self.events.try_recv()
    }

    pub fn set_device_limit(&self, devices: u16) {
        self.origin.set_device_limit(devices);
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn named_url(value: &str) -> Result<String> {
    let value = value.trim();
    let url = if value.contains("://") {
        reqwest::Url::parse(value)?
    } else {
        reqwest::Url::parse(&format!("https://{value}"))?
    };
    ensure!(
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url
                .host_str()
                .is_some_and(|host| host.contains('.') && !host.ends_with(".local"))
            && url.domain().is_some()
            && url.port().is_none()
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none(),
        "Expected a public HTTPS hostname"
    );
    Ok(url.to_string())
}

fn quick_url(message: &str) -> Option<String> {
    // cloudflared prints the assigned URL between table borders.
    message
        .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '/')))
        .find_map(|part| {
            let url = reqwest::Url::parse(part).ok()?;
            let domain = url.host_str()?;
            (url.scheme() == "https"
                && url.port().is_none()
                && url.path() == "/"
                && domain
                    .strip_suffix(".trycloudflare.com")
                    .is_some_and(|prefix| !prefix.is_empty()))
            .then(|| url.to_string())
        })
}

#[derive(Deserialize)]
struct LogLine {
    #[serde(default)]
    level: String,
    message: String,
    error: Option<String>,
    #[serde(rename = "connIndex")]
    connection: Option<u8>,
    protocol: Option<String>,
    location: Option<String>,
}

struct TunnelLog {
    url: Option<String>,
    connections: BTreeMap<u8, (String, String)>,
}

impl TunnelLog {
    fn connected(&self) -> Option<Connection> {
        let ((protocol, location), url) = (self.connections.values().next()?, self.url.as_ref()?);
        Some(Connection {
            url: url.clone(),
            protocol: protocol.clone(),
            location: location.clone(),
        })
    }

    fn observe(&mut self, line: &str, token: Option<&str>) -> Vec<Event> {
        let Ok(entry) = serde_json::from_str::<LogLine>(line) else {
            // Early CLI failures can occur before cloudflared starts its JSON logger.
            let line = line.trim();
            return if line.starts_with("failed to request quick Tunnel")
                || line.starts_with("Provided tunnel token is not valid")
                || line.starts_with("The tunnel token is invalid")
            {
                vec![Event::Issue(safe_issue(line, token))]
            } else {
                Vec::new()
            };
        };
        let mut events = Vec::new();
        let previous = self.connected();
        if self.url.is_none() {
            self.url = quick_url(&entry.message);
        }
        if let Some(index) = entry.connection {
            match entry.message.as_str() {
                "Registered tunnel connection" => {
                    self.connections.insert(
                        index,
                        (
                            entry.protocol.unwrap_or_default(),
                            entry.location.unwrap_or_default(),
                        ),
                    );
                }
                "Unregistered tunnel connection" | "Connection terminated" => {
                    self.connections.remove(&index);
                }
                _ => {}
            }
        }
        let current = self.connected();
        if previous != current {
            events.push(Event::State(current));
        }
        if matches!(entry.level.as_str(), "error" | "fatal") {
            let message = if let Some(detail) = entry.error {
                format!("{} · {detail}", entry.message)
            } else {
                entry.message
            };
            events.push(Event::Issue(safe_issue(&message, token)));
        }
        events
    }
}

fn safe_issue(text: &str, token: Option<&str>) -> String {
    let text = token
        .map(|token| text.replace(token, "[ẩn]"))
        .unwrap_or_else(|| text.to_owned());
    text.chars().filter(|c| !c.is_control()).take(260).collect()
}

fn executable() -> Result<PathBuf> {
    let name = if cfg!(windows) {
        "cloudflared.exe"
    } else {
        "cloudflared"
    };
    #[cfg(embedded_cloudflared)]
    {
        install_embedded_connector(&crate::config::data_dir()?.join("cloudflare").join(name))
    }
    #[cfg(not(embedded_cloudflared))]
    {
        let next_to_app = std::env::current_exe()?.with_file_name(name);
        Ok(if next_to_app.is_file() {
            next_to_app
        } else {
            PathBuf::from(name)
        })
    }
}

#[cfg(embedded_cloudflared)]
fn install_embedded_connector(path: &Path) -> Result<PathBuf> {
    if connector_matches(path)? {
        return Ok(path.to_path_buf());
    }
    let directory = path.parent().context("Invalid cloudflared path")?;
    fs::create_dir_all(directory)?;
    let mut output = tempfile::NamedTempFile::new_in(directory)?;
    let mut source = flate2::read::GzDecoder::new(
        include_bytes!(env!("TRANFERIT_EMBEDDED_CLOUDFLARED")).as_slice(),
    );
    io::copy(&mut source, &mut output)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        output
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o700))?;
    }
    output.as_file().sync_all()?;
    output.persist(path).map_err(|error| error.error)?;
    Ok(path.to_path_buf())
}

#[cfg(embedded_cloudflared)]
fn connector_matches(path: &Path) -> io::Result<bool> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if !metadata.is_file() || crate::server::is_link(&metadata) {
        return Ok(false);
    }
    let mut source = BufReader::with_capacity(128 * 1024, fs::File::open(path)?);
    let mut digest = Sha256::new();
    io::copy(&mut source, &mut digest)?;
    Ok(format!("{:x}", digest.finalize()) == env!("TRANFERIT_CLOUDFLARED_SHA256"))
}

#[cfg(windows)]
fn job_for(child: &Child) -> std::io::Result<std::os::windows::io::OwnedHandle> {
    use std::{
        mem::size_of,
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        ptr,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    // Keep the connector's lifetime tied to TranferIt even if Windows ends the app.
    unsafe {
        let raw = CreateJobObjectW(ptr::null(), ptr::null());
        if raw.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(raw);
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            raw,
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ) == 0
            || AssignProcessToJobObject(raw, child.as_raw_handle()) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(job)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(embedded_cloudflared)]
    #[test]
    fn embedded_connector_keeps_its_path_and_replaces_a_corrupt_copy() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("cloudflare").join("cloudflared.exe");
        assert_eq!(install_embedded_connector(&path)?, path);
        assert!(connector_matches(&path)?);
        let timestamp = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        fs::File::options()
            .write(true)
            .open(&path)?
            .set_times(fs::FileTimes::new().set_modified(timestamp))?;
        assert_eq!(install_embedded_connector(&path)?, path);
        assert_eq!(fs::metadata(&path)?.modified()?, timestamp);

        fs::write(&path, b"damaged")?;
        assert_eq!(install_embedded_connector(&path)?, path);
        assert!(connector_matches(&path)?);
        Ok(())
    }

    #[test]
    fn connects_only_after_an_edge_registration_and_reports_reconnect() {
        let mut log = TunnelLog {
            url: None,
            connections: BTreeMap::new(),
        };
        let event = log.observe(
            r#"{"level":"info","message":"| https://demo-abcd.trycloudflare.com |"}"#,
            None,
        );
        assert!(event.is_empty());
        let event = log.observe(r#"{"level":"info","message":"Registered tunnel connection","connIndex":0,"protocol":"quic","location":"sgn01"}"#, None);
        assert!(matches!(event.as_slice(), [Event::State(Some(connection))]
            if connection.url == "https://demo-abcd.trycloudflare.com/"
            && connection.protocol == "quic" && connection.location == "sgn01"));
        assert!(matches!(
            log.observe(
                r#"{"level":"info","message":"Unregistered tunnel connection","connIndex":0}"#,
                None
            )
            .as_slice(),
            [Event::State(None)]
        ));
        assert!(matches!(
            log.observe(r#"{"level":"info","message":"Registered tunnel connection","connIndex":0,"protocol":"http2","location":"han01"}"#, None).as_slice(),
            [Event::State(Some(connection))] if connection.protocol == "http2"
        ));
    }

    #[test]
    fn validates_fixed_hosts_and_redacts_errors() -> Result<()> {
        assert_eq!(
            named_url("share.example.com")?,
            "https://share.example.com/"
        );
        assert!(named_url("http://example.com").is_err());
        assert!(named_url("https://127.0.0.1:53318").is_err());
        assert!(named_url("https://example.com/path").is_err());
        assert!(quick_url("https://demo.trycloudflare.com.example.net").is_none());
        let mut log = TunnelLog {
            url: None,
            connections: BTreeMap::new(),
        };
        let issue = log.observe(r#"{"level":"error","message":"connection failed","error":"token test-secret rejected"}"#, Some("test-secret"));
        assert!(
            matches!(issue.as_slice(), [Event::Issue(error)] if error.contains("[ẩn]") && !error.contains("test-secret"))
        );
        let plain = log.observe("failed to request quick Tunnel: connection refused", None);
        assert!(
            matches!(plain.as_slice(), [Event::Issue(error)] if error.contains("connection refused"))
        );
        Ok(())
    }
}
