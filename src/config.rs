use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env, fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

pub const MAX_CLOUDFLARE_DEVICES: u16 = 100;

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    pub port: String,
    pub lan: bool,
    pub local_name: String,
    pub prevent_sleep: bool,
    pub theme: Theme,
    pub language: Language,
    #[serde(default)]
    pub start_server_on_launch: Option<bool>,
    pub https: bool,
    pub cloudflare_sharing: bool,
    pub cloudflare_max_devices: u16,
    pub cloudflare_protocol: CloudflareProtocol,
    pub cloudflare_ipv4_only: bool,
    pub tunnel_mode: TunnelMode,
    pub tunnel_hostname: String,
    pub user: String,
    pub password: String,
    pub transfer_dir: PathBuf,
    pub local_send_devices: BTreeMap<String, String>,
    pub folders: Vec<Share>,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CloudflareProtocol {
    Http2,
    #[default]
    #[serde(other)]
    Auto,
}

impl CloudflareProtocol {
    pub fn argument(self) -> &'static str {
        match self {
            Self::Http2 => "http2",
            Self::Auto => "auto",
        }
    }
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TunnelMode {
    #[default]
    Quick,
    Named,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum Language {
    #[serde(rename = "en")]
    English,
    #[default]
    #[serde(rename = "vi", other)]
    Vietnamese,
}

impl Language {
    pub fn text<'a>(self, vietnamese: &'a str, english: &'a str) -> &'a str {
        match self {
            Self::Vietnamese => vietnamese,
            Self::English => english,
        }
    }
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Light,
    Dark,
    #[default]
    #[serde(other)]
    System,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ShareKind {
    #[default]
    Media,
    Document,
    Sync,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Share {
    pub name: String,
    pub path: PathBuf,
    pub readonly: bool,
    pub kind: ShareKind,
    pub paused: bool,
}

impl Share {
    pub fn is_readonly(&self) -> bool {
        self.kind != ShareKind::Sync && self.readonly
    }
}

impl Default for Share {
    fn default() -> Self {
        Self {
            name: String::new(),
            path: PathBuf::new(),
            readonly: true,
            kind: ShareKind::Media,
            paused: false,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            port: "5005".into(),
            lan: false,
            local_name: "bs-phe".into(),
            prevent_sleep: false,
            theme: Theme::System,
            language: Language::default(),
            start_server_on_launch: Some(false),
            https: false,
            cloudflare_sharing: false,
            cloudflare_max_devices: 10,
            cloudflare_protocol: CloudflareProtocol::default(),
            cloudflare_ipv4_only: true,
            tunnel_mode: TunnelMode::Quick,
            tunnel_hostname: String::new(),
            user: "admin".into(),
            password: String::new(),
            transfer_dir: PathBuf::new(),
            local_send_devices: BTreeMap::new(),
            folders: Vec::new(),
        }
    }
}

pub(crate) fn data_dir() -> Result<PathBuf> {
    let base = if cfg!(windows) {
        env::var_os("LOCALAPPDATA").or_else(|| env::var_os("APPDATA"))
    } else {
        env::var_os("XDG_CONFIG_HOME")
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config").into()))
    };
    let base = PathBuf::from(base.context("Không tìm thấy thư mục cấu hình hệ điều hành")?);
    migrate_data_dir(&base).context("Không chuyển được dữ liệu sang thư mục Tranferit")
}

fn migrate_data_dir(base: &Path) -> Result<PathBuf> {
    let target = base.join("Tranferit");
    let legacy = base.join("MiniWebDAV");
    if target.is_dir() || !legacy.try_exists()? {
        return Ok(target);
    }

    // Publish a complete copy while leaving the old installation's files available.
    let staging = tempfile::tempdir_in(base)?;
    for name in [
        "settings-rust.json",
        "config_v3.json",
        "cloudflare-token.dat",
    ] {
        match fs::copy(legacy.join(name), staging.path().join(name)) {
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error).with_context(|| format!("Sao chép {name}")),
        }
    }
    let certificates = legacy.join("local-https");
    if certificates.try_exists()? {
        for entry in fs::read_dir(certificates)? {
            let entry = entry?;
            let source = entry.path();
            if !entry.file_type()?.is_dir()
                || !source.join("cert.pem").is_file()
                || !source.join("key.pem").is_file()
            {
                continue;
            }
            let destination = staging.path().join("local-https").join(entry.file_name());
            fs::create_dir_all(&destination)?;
            for name in ["cert.pem", "key.pem"] {
                fs::copy(source.join(name), destination.join(name))?;
            }
        }
    }
    match fs::rename(staging.path(), &target) {
        Ok(()) => {}
        Err(_) if target.is_dir() => {}
        Err(error) => return Err(error.into()),
    }
    Ok(target)
}

impl Config {
    pub fn cloudflare_edge_ip_version(&self) -> &'static str {
        if self.cloudflare_ipv4_only {
            "4"
        } else {
            "auto"
        }
    }

    pub fn cloudflare_device_limit(&self) -> u16 {
        self.cloudflare_max_devices.clamp(1, MAX_CLOUDFLARE_DEVICES)
    }

    pub fn hostname(&self) -> Result<Option<String>> {
        if !self.lan {
            return Ok(None);
        }
        let raw = self.local_name.trim().to_ascii_lowercase();
        let raw = if raw.is_empty() { "bs-phe" } else { &raw };
        let name = raw.strip_suffix('.').unwrap_or(raw);
        let label = name.strip_suffix(".local").unwrap_or(name);
        ensure!(
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-'),
            "{}",
            self.language.text(
                "Tên .local chỉ dùng chữ cái ASCII, số và gạch ngang (ví dụ bs-phe)",
                "A .local name uses ASCII letters, digits, and hyphens (for example, bs-phe)",
            )
        );
        Ok(Some(format!("{label}.local")))
    }

    pub fn load() -> Result<Self> {
        let target = data_dir()?.join("settings-rust.json");
        match fs::read(&target) {
            Ok(data) => return serde_json::from_slice(&data).context("Cấu hình Rust không hợp lệ"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).context("Không đọc được cấu hình"),
        }
        if cfg!(windows) {
            match fs::read(target.with_file_name("config_v3.json")) {
                Ok(data) => {
                    let mut legacy: serde_json::Value = serde_json::from_slice(&data)?;
                    let https = legacy["protocol"]
                        .as_str()
                        .is_some_and(|s| s.contains("HTTPS"));
                    legacy["https"] = serde_json::Value::Bool(https);
                    return serde_json::from_value(legacy).context("Cấu hình Python không hợp lệ");
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).context("Không đọc được cấu hình Python"),
            }
        }
        Ok(Self::default())
    }

    pub fn save(&self) -> Result<()> {
        let target = data_dir()?.join("settings-rust.json");
        let directory = target.parent().context(
            self.language
                .text("Đường dẫn cấu hình không hợp lệ", "Invalid settings path"),
        )?;
        fs::create_dir_all(directory)?;
        let mut temp = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer_pretty(&mut temp, self)?;
        temp.as_file().sync_all()?;
        temp.persist(target).context(
            self.language
                .text("Không lưu được cấu hình", "Could not save settings"),
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_remote_sharing_setting_does_not_publish_a_cloudflare_tunnel() -> Result<()> {
        let legacy: Config = serde_json::from_str(r#"{"remote_sharing":true}"#)?;
        assert!(!legacy.cloudflare_sharing);
        assert!(legacy.tunnel_mode == TunnelMode::Quick);
        assert_eq!(legacy.cloudflare_protocol.argument(), "auto");
        assert_eq!(legacy.cloudflare_edge_ip_version(), "4");
        let manual: Config = serde_json::from_str(
            r#"{"cloudflare_protocol":"http2","cloudflare_ipv4_only":false}"#,
        )?;
        assert_eq!(manual.cloudflare_protocol.argument(), "http2");
        assert_eq!(manual.cloudflare_edge_ip_version(), "auto");
        Ok(())
    }

    #[test]
    fn migrates_settings_token_and_local_identity_to_tranferit_once() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let legacy = fixture.path().join("MiniWebDAV");
        let certificate = legacy.join("local-https").join("localhost");
        fs::create_dir_all(&certificate)?;
        fs::write(
            legacy.join("settings-rust.json"),
            br#"{"port":"5500","folders":[{}]}"#,
        )?;
        fs::write(legacy.join("config_v3.json"), b"{}")?;
        fs::write(legacy.join("cloudflare-token.dat"), b"encrypted fixture")?;
        fs::write(certificate.join("cert.pem"), b"existing certificate")?;
        fs::write(certificate.join("key.pem"), b"existing key")?;
        fs::create_dir(legacy.join("old-connector"))?;

        let target = migrate_data_dir(fixture.path())?;
        assert_eq!(target, fixture.path().join("Tranferit"));
        let settings = target.join("settings-rust.json");
        let migrated: Config = serde_json::from_slice(&fs::read(&settings)?)?;
        assert_eq!(migrated.port, "5500");
        assert!(!migrated.folders[0].paused);
        assert_eq!(fs::read(target.join("config_v3.json"))?, b"{}");
        assert_eq!(
            fs::read(target.join("cloudflare-token.dat"))?,
            b"encrypted fixture"
        );
        let migrated_identity = target.join("local-https").join("localhost");
        assert_eq!(
            fs::read(migrated_identity.join("cert.pem"))?,
            b"existing certificate"
        );
        assert_eq!(
            fs::read(migrated_identity.join("key.pem"))?,
            b"existing key"
        );
        assert!(!target.join("old-connector").exists());
        assert!(certificate.join("key.pem").is_file());

        fs::write(&settings, b"new settings")?;
        assert_eq!(migrate_data_dir(fixture.path())?, target);
        assert_eq!(fs::read(settings)?, b"new settings");
        Ok(())
    }

    #[test]
    fn language_defaults_to_vietnamese_and_persists_english() -> Result<()> {
        let old: Config = serde_json::from_str(r#"{"port":"8080"}"#)?;
        assert_eq!(old.port, "8080");
        assert!(old.language == Language::Vietnamese);
        let changed = Config {
            language: Language::English,
            ..old
        };
        let saved = serde_json::to_string(&changed)?;
        let reloaded: Config = serde_json::from_str(&saved)?;
        assert!(reloaded.language == Language::English);
        Ok(())
    }
}
