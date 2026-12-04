use crate::appearance::{Accent, Theme};
use anyhow::{Context, Result, ensure};
use ico::{IconDir, IconDirEntry, IconImage, ResourceType};
use image::{DynamicImage, ImageReader, Limits, RgbaImage, imageops};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

const MAX_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Clone)]
pub enum Source {
    Builtin(&'static [u8]),
    File(PathBuf),
    Generated(Arc<[u8]>),
}

#[derive(Clone)]
pub struct Item {
    pub name: String,
    pub source: Source,
}

pub struct Group {
    pub title: String,
    pub icons: Vec<Item>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub icon_directory: Option<PathBuf>,
    pub theme: Theme,
    pub accent: Accent,
}

impl Settings {
    fn file() -> Result<PathBuf> {
        let root = std::env::var_os("LOCALAPPDATA").context("Không tìm thấy LocalAppData")?;
        Ok(PathBuf::from(root)
            .join("ExtraIconFolder")
            .join("settings.json"))
    }

    pub fn load() -> Result<Self> {
        match fs::read(Self::file()?) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).context("Cấu hình thư mục icon không hợp lệ")
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(err.into()),
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::file()?;
        let dir = path.parent().context("Đường dẫn cấu hình không hợp lệ")?;
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut file, self)?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    }
}

macro_rules! artwork {
    ($name:literal) => {
        include_bytes!(concat!("../assets/icons/", $name, ".ico"))
    };
}

pub const DEFAULT_ICON: Source = Source::Builtin(artwork!("Hổ phách"));
pub const PALETTE: [(&str, u32, &[u8]); 8] = [
    ("Hổ phách", 0xf0b54e, artwork!("Hổ phách")),
    ("Xanh ngọc", 0x41ab91, artwork!("Xanh ngọc")),
    ("Xanh dương", 0x6299e2, artwork!("Xanh dương")),
    ("Tím", 0xa482d6, artwork!("Tím")),
    ("Hồng", 0xe590a7, artwork!("Hồng")),
    ("Cam", 0xe68156, artwork!("Cam")),
    ("Xám lam", 0x809eb6, artwork!("Xám lam")),
    ("Xanh lá", 0x86b664, artwork!("Xanh lá")),
];

pub const STICKERS: [(&str, Option<&[u8]>); 10] = [
    ("Không có", None),
    (
        "Hoàn tất",
        Some(include_bytes!("../assets/stickers/check.png")),
    ),
    (
        "Yêu thích",
        Some(include_bytes!("../assets/stickers/star.png")),
    ),
    (
        "Tải xuống",
        Some(include_bytes!("../assets/stickers/arrow.png")),
    ),
    (
        "Bảo mật",
        Some(include_bytes!("../assets/stickers/lock.png")),
    ),
    (
        "Ưu tiên",
        Some(include_bytes!("../assets/stickers/flag.png")),
    ),
    (
        "Mã nguồn",
        Some(include_bytes!("../assets/stickers/code.png")),
    ),
    (
        "Hình ảnh",
        Some(include_bytes!("../assets/stickers/picture.png")),
    ),
    ("Sách", Some(include_bytes!("../assets/stickers/book.png"))),
    (
        "Âm nhạc",
        Some(include_bytes!("../assets/stickers/music.png")),
    ),
];

#[derive(Clone, Default)]
pub struct Design {
    pub color: usize,
    pub cover: Option<PathBuf>,
    pub sticker: usize,
}

pub fn search_key(text: &str) -> String {
    use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
    text.nfd()
        .filter(|ch| !is_combining_mark(*ch))
        .flat_map(char::to_lowercase)
        .map(|ch| if ch == 'đ' { 'd' } else { ch })
        .collect()
}

pub fn builtin() -> Vec<Group> {
    fn icon(name: &str, bytes: &'static [u8]) -> Item {
        Item {
            name: name.into(),
            source: Source::Builtin(bytes),
        }
    }
    macro_rules! item {
        ($name:literal) => {
            icon($name, artwork!($name))
        };
    }
    let colors = PALETTE
        .iter()
        .map(|&(name, _, bytes)| icon(name, bytes))
        .collect::<Vec<_>>();
    let work = vec![
        item!("Công việc"),
        item!("Tài liệu"),
        item!("Học tập"),
        item!("Mã nguồn"),
        item!("Lịch"),
        item!("Ưu tiên"),
        item!("Tài chính"),
        item!("Hoàn tất"),
    ];
    let utilities = vec![
        item!("Ảnh"),
        item!("Video"),
        item!("Âm nhạc"),
        item!("Lưu trữ"),
        item!("Bảo mật"),
        item!("Tải xuống"),
        item!("Yêu thích"),
        item!("Đám mây"),
    ];
    vec![
        Group {
            title: "Mẫu có sẵn".into(),
            icons: colors
                .iter()
                .chain(&work)
                .chain(&utilities)
                .cloned()
                .collect(),
        },
        Group {
            title: "Màu thư mục".into(),
            icons: colors,
        },
        Group {
            title: "Công việc và học tập".into(),
            icons: work,
        },
        Group {
            title: "Tiện ích".into(),
            icons: utilities,
        },
    ]
}

fn saved_directory() -> Result<PathBuf> {
    Ok(Settings::file()?.with_file_name("Custom Icons"))
}

pub fn saved_group() -> Result<Option<Group>> {
    let directory = saved_directory()?;
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    let mut icons = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_file() && extension(&path) == "ico" {
            icons.push(Item {
                name: path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                source: Source::File(path),
            });
        }
    }
    icons.sort_by_cached_key(|item| search_key(&item.name));
    Ok((!icons.is_empty()).then(|| Group {
        title: "Mẫu đã lưu".into(),
        icons,
    }))
}

pub fn save_design(bytes: &[u8], design: &Design) -> Result<PathBuf> {
    let directory = saved_directory()?;
    fs::create_dir_all(&directory)?;
    let mut temp = tempfile::NamedTempFile::new_in(&directory)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    let color = PALETTE[design.color].0;
    for number in 1..=9999 {
        let path = directory.join(format!("{color} {number:02}.ico"));
        match temp.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(err) if err.error.kind() == std::io::ErrorKind::AlreadyExists => temp = err.file,
            Err(err) => return Err(err.into()),
        }
    }
    anyhow::bail!("Đã hết tên trống trong thư viện")
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub fn user_groups(root: &Path) -> Result<Vec<Group>> {
    let root = root
        .canonicalize()
        .context("Không mở được thư mục icon đã chọn")?;
    ensure!(root.is_dir(), "Đường dẫn icon không phải thư mục");
    let mut groups = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        let mut icons = Vec::new();
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) if dir != root && err.kind() == std::io::ErrorKind::PermissionDenied => {
                continue;
            }
            Err(err) => return Err(err.into()),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            let kind = entry.file_type()?;
            use std::os::windows::fs::MetadataExt;
            let meta = entry.metadata()?;
            if meta.file_attributes()
                & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                != 0
            {
                continue;
            }
            if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file()
                && matches!(extension(&path).as_str(), "ico" | "png" | "jpg" | "jpeg")
            {
                let name = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                icons.push(Item {
                    name,
                    source: Source::File(path),
                });
            }
        }
        if !icons.is_empty() {
            icons.sort_by_cached_key(|icon| icon.name.to_lowercase());
            let relative = dir.strip_prefix(&root)?;
            let title = if relative.as_os_str().is_empty() {
                "Cá nhân  /  Thư mục gốc".into()
            } else {
                format!(
                    "Cá nhân  /  {}",
                    relative.to_string_lossy().replace('\\', "  /  ")
                )
            };
            groups.push(Group { title, icons });
        }
    }
    groups.sort_by_cached_key(|group| group.title.to_lowercase());
    if groups.len() > 1 {
        let all = groups
            .iter()
            .flat_map(|group| group.icons.iter().cloned())
            .collect();
        groups.insert(
            0,
            Group {
                title: "Cá nhân  /  Tất cả".into(),
                icons: all,
            },
        );
    }
    Ok(groups)
}

fn read_source(path: &Path) -> Result<Vec<u8>> {
    let mut file = File::open(path)
        .context("Không mở được tệp icon")?
        .take(MAX_BYTES + 1);
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_BYTES, "Tệp icon lớn hơn 32 MiB");
    Ok(bytes)
}

fn ico(bytes: &[u8]) -> Result<IconDir> {
    // Bound both the number and total size of entries, even when file offsets overlap.
    let entries = bytes
        .get(4..6)
        .and_then(|value| value.try_into().ok())
        .map(u16::from_le_bytes)
        .context("Tệp ICO không hợp lệ")? as usize;
    ensure!(
        (1..=64).contains(&entries) && bytes.len() >= 6 + 16 * entries,
        "Tệp ICO không hợp lệ"
    );
    let total: u64 = bytes[6..6 + 16 * entries]
        .chunks_exact(16)
        .map(|entry| u32::from_le_bytes(entry[8..12].try_into().expect("entry size")) as u64)
        .sum();
    ensure!(total <= MAX_BYTES, "Tệp ICO quá lớn");
    let dir = IconDir::read(Cursor::new(bytes)).context("Không đọc được tệp ICO")?;
    ensure!(
        dir.resource_type() == ResourceType::Icon
            && dir.entries().iter().all(|entry| entry.width() <= 1024
                && entry.height() <= 1024
                && entry.width() > 0
                && entry.height() > 0),
        "Tệp ICO không hợp lệ"
    );
    Ok(dir)
}

fn image(bytes: &[u8]) -> Result<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    reader
        .decode()
        .context("Không đọc được ảnh hoặc ảnh vượt kích thước 4096 px")
}

fn resized(image: &DynamicImage, px: u32) -> Result<IconDirEntry> {
    let resized = image
        .resize(px, px, imageops::FilterType::Lanczos3)
        .into_rgba8();
    let mut canvas = RgbaImage::new(px, px);
    imageops::overlay(
        &mut canvas,
        &resized,
        i64::from((px - resized.width()) / 2),
        i64::from((px - resized.height()) / 2),
    );
    let icon = IconImage::from_rgba_data(px, px, canvas.into_raw());
    Ok(IconDirEntry::encode(&icon)?)
}

pub fn preview(source: &Source, px: u32) -> Result<Vec<u8>> {
    fn closest(dir: IconDir, px: u32) -> Result<Vec<u8>> {
        let entry = dir
            .entries()
            .iter()
            .min_by_key(|entry| {
                let side = entry.width().max(entry.height());
                (side < px, side.abs_diff(px))
            })
            .context("Tệp ICO không có ảnh xem trước")?;
        Ok(entry.data().to_vec())
    }
    match source {
        Source::Builtin(bytes) => closest(ico(bytes)?, px),
        Source::Generated(bytes) => closest(ico(bytes)?, px),
        Source::File(path) if extension(path) == "ico" => closest(ico(&read_source(path)?)?, px),
        Source::File(path) => Ok(resized(&image(&read_source(path)?)?, px)?.data().to_vec()),
    }
}

pub fn folder_icon(source: &Source) -> Result<Vec<u8>> {
    match source {
        Source::Builtin(bytes) => Ok(bytes.to_vec()),
        Source::Generated(bytes) => Ok(bytes.to_vec()),
        Source::File(path) if extension(path) == "ico" => {
            let bytes = read_source(path)?;
            let dir = ico(&bytes)?;
            ensure!(
                dir.entries().iter().any(|entry| entry.decode().is_ok()),
                "Tệp ICO không có ảnh hợp lệ"
            );
            Ok(bytes)
        }
        Source::File(path) => encode(&image(&read_source(path)?)?),
    }
}

fn encode(image: &DynamicImage) -> Result<Vec<u8>> {
    let mut dir = IconDir::new(ResourceType::Icon);
    for px in [16, 24, 32, 48, 64, 128, 256] {
        dir.add_entry(resized(image, px)?);
    }
    let mut bytes = Vec::new();
    dir.write(&mut bytes)?;
    Ok(bytes)
}

pub fn compose(design: &Design) -> Result<Arc<[u8]>> {
    let base = ico(PALETTE[design.color].2)?;
    let decoded = base
        .entries()
        .iter()
        .max_by_key(|entry| entry.width())
        .context("Không đọc được mẫu thư mục")?
        .decode()?;
    let mut canvas = RgbaImage::from_raw(
        decoded.width(),
        decoded.height(),
        decoded.rgba_data().to_vec(),
    )
    .context("Mẫu thư mục không hợp lệ")?;
    if let Some(cover) = &design.cover {
        let image = image(&read_source(cover)?)?
            .resize_to_fill(153, 79, imageops::FilterType::Lanczos3)
            .into_rgba8();
        let frame = RgbaImage::from_pixel(159, 85, image::Rgba([255, 255, 255, 230]));
        imageops::overlay(&mut canvas, &frame, 46, 105);
        imageops::overlay(&mut canvas, &image, 49, 108);
    }
    if let Some(sticker) = STICKERS[design.sticker].1 {
        let size = if design.cover.is_some() { 84 } else { 120 };
        let sticker = image(sticker)?
            .resize(size, size, imageops::FilterType::Lanczos3)
            .into_rgba8();
        let position = if design.cover.is_some() {
            (150, 122)
        } else {
            (92, 84)
        };
        imageops::overlay(&mut canvas, &sticker, position.0, position.1);
    }
    Ok(Arc::from(encode(&DynamicImage::ImageRgba8(canvas))?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composes_multisize_icon_from_color_cover_and_sticker() -> Result<()> {
        let temp = tempfile::NamedTempFile::new()?;
        std::fs::write(temp.path(), STICKERS[2].1.unwrap())?;
        let bytes = compose(&Design {
            color: 2,
            cover: Some(temp.path().to_path_buf()),
            sticker: 1,
        })?;
        let dir = ico(&bytes)?;
        assert_eq!(
            dir.entries()
                .iter()
                .map(IconDirEntry::width)
                .collect::<Vec<_>>(),
            [16, 24, 32, 48, 64, 128, 256]
        );
        assert!(dir.entries().last().unwrap().decode().is_ok());
        assert_eq!(search_key("Ảnh & ĐÁM MÂY"), "anh & dam may");
        Ok(())
    }
}
