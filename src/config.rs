use anyhow::{Context, Result, bail, ensure};
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    io::{self, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
};

#[derive(Clone, Deserialize, Serialize)]
pub struct Library {
    pub name: String,
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
}

#[derive(Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    pub listen: SocketAddr,
    pub libraries: Vec<Library>,
    pub password: String,
    pub open_browser: bool,
    pub tts_url: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            listen: ([127, 0, 0, 1], 8780).into(),
            libraries: Vec::new(),
            password: String::new(),
            open_browser: true,
            tts_url: None,
        }
    }
}

pub struct Installation {
    pub config: Config,
    pub data: PathBuf,
    pub web: PathBuf,
}

pub fn hash_id(text: &str) -> String {
    format!(
        "{:032x}",
        u128::from_be_bytes(Md5::digest(text.as_bytes()).into())
    )
}

pub fn path_key(path: &Path) -> String {
    let value = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        value.to_lowercase()
    } else {
        value
    }
}

fn library(path: PathBuf) -> Library {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Tủ sách".into());
    Library {
        name,
        path,
        id: String::new(),
    }
}

pub fn load() -> Result<Option<Installation>> {
    let executable = std::env::current_exe()?;
    let program = executable
        .parent()
        .context("Không xác định được thư mục chương trình")?;
    let mut file = program.join("ebookserver.json");
    let mut web = program.join("web");
    let mut extra = Vec::new();
    let mut open = None;
    let mut listen = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let next = |value: Option<OsString>| value.context("Thiếu giá trị cho tham số");
        match arg.to_str() {
            Some("--config") => file = PathBuf::from(next(args.next())?),
            Some("--web") => web = PathBuf::from(next(args.next())?),
            Some("--library") => extra.push(library(PathBuf::from(next(args.next())?))),
            Some("--listen") => listen = Some(next(args.next())?.to_string_lossy().parse()?),
            Some("--lan") => listen = Some(([0, 0, 0, 0], 8780).into()),
            Some("--no-open") => open = Some(false),
            Some("--help" | "-h") => {
                println!(
                    "EbookServer Rust {}
  --library <thư mục>       Thêm tủ sách, có thể dùng nhiều lần
  --config <tệp JSON>       Chọn tệp cấu hình
  --listen <IP:cổng>        Địa chỉ và cổng HTTP
  --lan                    Cho phép truy cập LAN trên cổng 8780
  --no-open                Không tự mở trình duyệt
  --web <thư mục>           Chỉ định thư mục giao diện",
                    env!("CARGO_PKG_VERSION")
                );
                return Ok(None);
            }
            Some("--version" | "-V") => {
                println!("EbookServer Rust {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            _ => bail!("Tham số không hợp lệ: {}", arg.to_string_lossy()),
        }
    }

    if file.is_relative() {
        file = std::env::current_dir()?.join(file);
    }
    let parent = file.parent().context("Đường dẫn cấu hình không hợp lệ")?;
    let (mut config, mut save): (Config, bool) = match std::fs::read(&file) {
        Ok(raw) => (
            serde_json::from_slice(&raw).with_context(|| format!("Lỗi đọc {}", file.display()))?,
            false,
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound => (Config::default(), true),
        Err(error) => return Err(error.into()),
    };
    if config.libraries.is_empty() && extra.is_empty() {
        println!("EbookServer Rust — thiết lập lần đầu");
        print!("Nhập đường dẫn thư mục chứa sách: ");
        io::stdout().flush()?;
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        let path = line.trim().trim_matches('"');
        ensure!(
            !path.is_empty(),
            "Chưa chọn thư mục sách. Dùng --library <thư mục>."
        );
        extra.push(library(path.into()));
    }

    let normalise_root = |lib: &mut Library| -> Result<()> {
        if lib.path.is_relative() {
            lib.path = parent.join(&lib.path);
        }
        lib.path = lib
            .path
            .canonicalize()
            .with_context(|| format!("Không mở được tủ sách {}", lib.path.display()))?;
        ensure!(
            lib.path.is_dir(),
            "{} không phải thư mục",
            lib.path.display()
        );
        ensure!(
            !lib.name.trim().is_empty() && !lib.name.contains(['/', '\\']),
            "Tên tủ sách không hợp lệ: {}",
            lib.name
        );
        if lib.id.is_empty() {
            // Hash the path once. The saved ID stays the same when the user moves a library.
            lib.id = hash_id(&path_key(&lib.path));
        }
        ensure!(
            lib.id.len() <= 64
                && lib
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "ID tủ sách không hợp lệ"
        );
        Ok(())
    };
    for lib in &mut config.libraries {
        save |= lib.id.is_empty();
        normalise_root(lib)?;
    }
    for mut lib in extra {
        normalise_root(&mut lib)?;
        if !config.libraries.iter().any(|other| other.path == lib.path) {
            config.libraries.push(lib);
            save = true;
        }
    }
    for (index, lib) in config.libraries.iter().enumerate() {
        ensure!(
            !config.libraries[..index].iter().any(|other| other
                .name
                .eq_ignore_ascii_case(&lib.name)
                || other.id == lib.id
                || lib.path.starts_with(&other.path)
                || other.path.starts_with(&lib.path)),
            "Tên hoặc thư mục tủ sách bị trùng hay lồng nhau: {}",
            lib.name
        );
    }

    let data = parent.join("data");
    std::fs::create_dir_all(data.join("covers"))?;
    let data = data.canonicalize()?;
    ensure!(
        web.join("pages/index.html").is_file(),
        "Thiếu thư mục giao diện {}. Giải nén toàn bộ ZIP.",
        web.display()
    );
    if save {
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(&mut temp, &config)?;
        writeln!(&mut temp)?;
        temp.persist(&file)
            .with_context(|| format!("Không lưu được {}", file.display()))?;
    }
    // CLI options are runtime overrides, while paths and library IDs are persistent.
    if let Some(listen) = listen {
        config.listen = listen;
    }
    if let Some(open) = open {
        config.open_browser = open;
    }
    if let Some(ref tts) = config.tts_url {
        let uri: axum::http::Uri = tts.parse().context("tts_url không hợp lệ")?;
        ensure!(
            matches!(uri.scheme_str(), Some("https" | "http"))
                && uri.host().is_some()
                && uri.query().is_none(),
            "tts_url phải là URL HTTP(S) không có truy vấn"
        );
    }
    Ok(Some(Installation { config, data, web }))
}
