use crate::windows::{ansi_to_string, notify_folder, wide};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};
use windows_sys::Win32::Storage::FileSystem::*;

const PROFILE: &str = "desktop.ini";
const BACKUP: &str = ".ExtraIconFolder.restore.json";
const LOCK: &str = ".ExtraIconFolder.lock";
const ICON_PREFIX: &str = ".ExtraIconFolder-";
const INI_LIMIT: u64 = 256 * 1024;
const HIDDEN_SYSTEM: u32 = FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM;
const PROTECTED: u32 = FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM;
const FOLDER_CUSTOMIZATION: u32 = FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_SYSTEM;
const SETTABLE: u32 = PROTECTED
    | FILE_ATTRIBUTE_ARCHIVE
    | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED
    | FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_TEMPORARY;

#[derive(Default)]
struct Profile {
    lines: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Backup {
    version: u32,
    original_icon: Vec<String>,
    had_profile: bool,
    profile_visibility: u32,
    folder_flags: u32,
    #[serde(default)]
    reset_default: bool,
}

impl Profile {
    fn read(path: &Path) -> Result<Self> {
        let bytes = limited_file(path, INI_LIMIT)?;
        let text = if let Some(le) = bytes.strip_prefix(&[0xff, 0xfe]) {
            utf16_text(le, u16::from_le_bytes)?
        } else if let Some(be) = bytes.strip_prefix(&[0xfe, 0xff]) {
            utf16_text(be, u16::from_be_bytes)?
        } else {
            let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
            std::str::from_utf8(bytes)
                .map(str::to_owned)
                .or_else(|_| ansi_to_string(bytes))?
        };
        ensure!(
            !text.contains('\0'),
            "desktop.ini chứa dữ liệu không hợp lệ"
        );
        Ok(Self {
            lines: text.lines().map(str::to_owned).collect(),
        })
    }

    fn in_icon_section(&self) -> impl Iterator<Item = (usize, &str)> {
        let mut in_shell = false;
        self.lines
            .iter()
            .enumerate()
            .filter_map(move |(index, line)| {
                if let Some(section) = section_name(line) {
                    in_shell = section.eq_ignore_ascii_case(".ShellClassInfo");
                    return None;
                }
                in_shell.then_some((index, line.as_str()))
            })
    }

    fn icon_settings(&self) -> Vec<String> {
        self.in_icon_section()
            .filter_map(|(_, line)| icon_assignment(line).map(|_| line.to_owned()))
            .collect()
    }

    fn managed_icon(&self) -> Option<String> {
        self.in_icon_section().find_map(|(_, line)| {
            let (key, value) = icon_assignment(line)?;
            if !key.eq_ignore_ascii_case("IconResource") {
                return None;
            }
            let (name, index) = value.rsplit_once(',')?;
            let suffix = name
                .trim()
                .strip_prefix(ICON_PREFIX)?
                .strip_suffix(".ico")?;
            (index.trim() == "0"
                && (1..=64).contains(&suffix.len())
                && suffix
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-'))
            .then(|| name.trim().to_owned())
        })
    }

    fn replace_icon(&mut self, replacement: &[String]) {
        let remove = self
            .in_icon_section()
            .map(|(index, line)| (index, icon_assignment(line).is_some()))
            .filter_map(|(index, remove)| remove.then_some(index))
            .collect::<Vec<_>>();
        for index in remove.into_iter().rev() {
            self.lines.remove(index);
        }
        if replacement.is_empty() {
            return;
        }

        let header = self.lines.iter().position(|line| {
            section_name(line)
                .is_some_and(|section| section.eq_ignore_ascii_case(".ShellClassInfo"))
        });
        let header = header.unwrap_or_else(|| {
            if self
                .lines
                .last()
                .is_some_and(|line| !line.trim().is_empty())
            {
                self.lines.push(String::new());
            }
            self.lines.push("[.ShellClassInfo]".into());
            self.lines.len() - 1
        });
        self.lines
            .splice(header + 1..header + 1, replacement.iter().cloned());
    }

    fn only_shell_header(&self) -> bool {
        self.lines.iter().all(|line| {
            line.trim().is_empty()
                || section_name(line)
                    .is_some_and(|section| section.eq_ignore_ascii_case(".ShellClassInfo"))
        })
    }

    fn encode(&self) -> Vec<u8> {
        let mut bytes = vec![0xff, 0xfe];
        let mut content = self.lines.join("\r\n");
        if !content.is_empty() {
            content.push_str("\r\n");
        }
        bytes.extend(content.encode_utf16().flat_map(u16::to_le_bytes));
        bytes
    }
}

fn section_name(line: &str) -> Option<&str> {
    let line = line.trim().strip_prefix('[')?;
    let (name, _) = line.split_once(']')?;
    Some(name.trim())
}

fn icon_assignment(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once('=')?;
    let key = key.trim();
    ["IconResource", "IconFile", "IconIndex"]
        .iter()
        .any(|name| key.eq_ignore_ascii_case(name))
        .then_some((key, value.trim()))
}

fn utf16_text(bytes: &[u8], parse: fn([u8; 2]) -> u16) -> Result<String> {
    ensure!(
        bytes.len().is_multiple_of(2),
        "desktop.ini có UTF-16 không hợp lệ"
    );
    let data: Vec<_> = bytes
        .chunks_exact(2)
        .map(|pair| parse([pair[0], pair[1]]))
        .collect();
    Ok(String::from_utf16(&data)?)
}

fn basic_attributes(path: &Path, flags: u32) -> io::Result<()> {
    let flags = flags & SETTABLE;
    let new_flags = if flags == 0 {
        FILE_ATTRIBUTE_NORMAL
    } else {
        flags
    };
    if unsafe { SetFileAttributesW(wide(path.as_os_str()).as_ptr(), new_flags) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn existing(path: &Path) -> Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.is_file()
                    && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
                "Tệp {} không phải tệp thông thường",
                path.file_name().unwrap_or_default().to_string_lossy()
            );
            Ok(Some(metadata))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn limited_file(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "Tệp cấu hình thư mục quá lớn");
    Ok(bytes)
}

fn hidden_temp(folder: &Path, suffix: &str) -> Result<tempfile::NamedTempFile> {
    Ok(tempfile::Builder::new()
        .prefix(ICON_PREFIX)
        .suffix(suffix)
        .make_in(folder, |path| {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .attributes(HIDDEN_SYSTEM | FILE_ATTRIBUTE_TEMPORARY)
                .open(path)
        })?)
}

fn write_profile(
    path: &Path,
    contents: &[u8],
    old_flags: Option<u32>,
    new_flags: u32,
) -> Result<()> {
    let mut temp = hidden_temp(
        path.parent().context("Không tìm thấy thư mục đích")?,
        ".tmp",
    )?;
    temp.write_all(contents)?;
    temp.as_file().sync_all()?;
    let temp = temp.into_temp_path();
    basic_attributes(&temp, new_flags)?;

    if let Some(flags) = old_flags.filter(|flags| flags & FILE_ATTRIBUTE_READONLY != 0) {
        basic_attributes(path, flags & !FILE_ATTRIBUTE_READONLY)?;
    }
    // tempfile::persist clears Windows file attributes before renaming.
    // Moving within the same directory keeps the attributes set on our staging file.
    let flags = if old_flags.is_some() {
        MOVEFILE_REPLACE_EXISTING
    } else {
        0
    };
    if unsafe {
        MoveFileExW(
            wide(temp.as_os_str()).as_ptr(),
            wide(path.as_os_str()).as_ptr(),
            flags,
        )
    } == 0
    {
        let error = io::Error::last_os_error();
        if let Some(flags) = old_flags {
            let _ = basic_attributes(path, flags);
        }
        let _ = basic_attributes(&temp, new_flags & !FILE_ATTRIBUTE_READONLY);
        return Err(error.into());
    }
    Ok(())
}

fn write_backup(path: &Path, state: &Backup) -> Result<()> {
    let old_flags = existing(path)?.map(|meta| meta.file_attributes());
    write_profile(path, &serde_json::to_vec(state)?, old_flags, HIDDEN_SYSTEM)
}

fn snapshot(profile: &Profile, ini_flags: Option<u32>, folder_flags: u32) -> Backup {
    Backup {
        version: 1,
        original_icon: profile.icon_settings(),
        had_profile: ini_flags.is_some(),
        profile_visibility: ini_flags.unwrap_or(0)
            & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM),
        folder_flags: folder_flags & FOLDER_CUSTOMIZATION,
        reset_default: false,
    }
}

fn load_backup(path: &Path) -> Result<Option<Backup>> {
    if existing(path)?.is_none() {
        return Ok(None);
    }
    let backup: Backup = serde_json::from_slice(&limited_file(path, INI_LIMIT)?)
        .context("Không đọc được bản lưu icon cũ")?;
    ensure!(
        backup.version == 1
            && backup.original_icon.iter().all(|line| {
                !line.contains(['\r', '\n', '\0']) && icon_assignment(line).is_some()
            }),
        "Bản lưu icon cũ không hợp lệ"
    );
    Ok(Some(backup))
}

fn cleanup(path: &Path) -> Result<()> {
    if let Some(metadata) = existing(path)? {
        let flags = metadata.file_attributes();
        basic_attributes(path, flags & !FILE_ATTRIBUTE_READONLY)?;
        if let Err(err) = fs::remove_file(path) {
            let _ = basic_attributes(path, flags);
            return Err(err.into());
        }
    }
    Ok(())
}

fn lock(folder: &Path) -> Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .attributes(HIDDEN_SYSTEM | FILE_ATTRIBUTE_TEMPORARY)
        .open(folder.join(LOCK))
        .context("Không thể mở khóa thư mục để đổi icon")
}

pub fn can_restore(folder: &Path) -> bool {
    folder.join(BACKUP).is_file()
}

pub fn apply(folder: &Path, bytes: &[u8]) -> Result<()> {
    let folder = folder
        .canonicalize()
        .context("Không mở được thư mục đã chọn")?;
    let _guard = lock(&folder)?;
    let flags = fs::metadata(&folder)?.file_attributes();
    let ini = folder.join(PROFILE);
    let backup_path = folder.join(BACKUP);
    let original_flags = existing(&ini)?.map(|meta| meta.file_attributes());
    let mut profile = if original_flags.is_some() {
        Profile::read(&ini)?
    } else {
        Profile::default()
    };
    let previous = load_backup(&backup_path)?;
    let old_icon = previous.as_ref().and_then(|_| profile.managed_icon());
    let backup = snapshot(&profile, original_flags, flags);

    if previous.is_some() {
        mark_hidden(&backup_path)?;
    }
    let mut icon = hidden_temp(&folder, ".ico").context("Không lưu được tệp icon trong thư mục")?;
    icon.write_all(bytes)?;
    icon.as_file().sync_all()?;
    basic_attributes(icon.path(), HIDDEN_SYSTEM)?;
    let mut temp_icon = icon.into_temp_path();
    let icon = temp_icon.to_path_buf();
    // TempPath::keep also resets Hidden and System on Windows.
    temp_icon.disable_cleanup(true);
    drop(temp_icon);
    let mut created_backup = false;
    let result = (|| -> Result<()> {
        if previous.is_none() {
            write_backup(&backup_path, &backup)?;
            created_backup = true;
        }
        let name = icon
            .file_name()
            .context("Tên icon không hợp lệ")?
            .to_string_lossy();
        profile.replace_icon(&[format!("IconResource={name},0")]);
        if flags & FOLDER_CUSTOMIZATION == 0 {
            basic_attributes(&folder, flags | FILE_ATTRIBUTE_READONLY)?;
            // Some filesystems accept the read-only call without storing that flag on directories.
            if fs::metadata(&folder)?.file_attributes() & FOLDER_CUSTOMIZATION == 0 {
                basic_attributes(&folder, flags | FILE_ATTRIBUTE_SYSTEM)?;
                ensure!(
                    fs::metadata(&folder)?.file_attributes() & FOLDER_CUSTOMIZATION != 0,
                    "Ổ đĩa của thư mục không lưu được thuộc tính icon Windows"
                );
            }
        }
        write_profile(
            &ini,
            &profile.encode(),
            original_flags,
            original_flags.unwrap_or(0) | HIDDEN_SYSTEM,
        )
        .context("Không cập nhật được desktop.ini")?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = cleanup(&icon);
        if created_backup {
            let _ = cleanup(&backup_path);
        }
        let _ = basic_attributes(&folder, flags);
        return Err(error);
    }
    if let Some(old_icon) = old_icon {
        let _ = cleanup(&folder.join(old_icon));
    }
    notify_folder(&folder);
    Ok(())
}

pub fn reset_default(folder: &Path) -> Result<()> {
    let folder = folder
        .canonicalize()
        .context("Không mở được thư mục đã chọn")?;
    let _guard = lock(&folder)?;
    let ini = folder.join(PROFILE);
    let Some(meta) = existing(&ini)? else {
        return refresh_locked(&folder);
    };
    let mut profile = Profile::read(&ini)?;
    if profile.icon_settings().is_empty() {
        return refresh_locked(&folder);
    }

    let path = folder.join(BACKUP);
    let previous = load_backup(&path)?;
    let managed = profile.managed_icon();
    let flags = meta.file_attributes();
    let mut backup = if managed.is_some() {
        previous.unwrap_or(snapshot(
            &profile,
            Some(flags),
            fs::metadata(&folder)?.file_attributes(),
        ))
    } else {
        snapshot(
            &profile,
            Some(flags),
            fs::metadata(&folder)?.file_attributes(),
        )
    };
    let before = existing(&path)?
        .map(|_| limited_file(&path, INI_LIMIT))
        .transpose()?;
    backup.reset_default = true;
    write_backup(&path, &backup)?;
    profile.replace_icon(&[]);
    if let Err(error) = write_profile(&ini, &profile.encode(), Some(flags), flags | HIDDEN_SYSTEM) {
        if let Some(before) = before {
            let backup_flags = FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM;
            let _ = write_profile(&path, &before, Some(backup_flags), backup_flags);
        } else {
            let _ = cleanup(&path);
        }
        return Err(error).context("Không đặt lại được desktop.ini");
    }
    if before.is_some() {
        if let Some(name) = managed {
            let _ = cleanup(&folder.join(name));
        }
    }
    refresh_locked(&folder)
}

fn mark_hidden(path: &Path) -> Result<()> {
    if let Some(metadata) = existing(path)? {
        let flags = metadata.file_attributes();
        if flags & HIDDEN_SYSTEM != HIDDEN_SYSTEM {
            basic_attributes(path, flags | HIDDEN_SYSTEM)
                .with_context(|| format!("Không ẩn được {}", path.display()))?;
        }
    }
    Ok(())
}

fn refresh_locked(folder: &Path) -> Result<()> {
    let backup_path = folder.join(BACKUP);
    if let Some(backup) = load_backup(&backup_path)? {
        mark_hidden(&backup_path)?;
        let ini = folder.join(PROFILE);
        if existing(&ini)?.is_some() {
            let profile = Profile::read(&ini)?;
            if let Some(icon) = profile.managed_icon() {
                mark_hidden(&folder.join(icon))?;
                mark_hidden(&ini)?;
            } else if backup.reset_default && profile.icon_settings().is_empty() {
                mark_hidden(&ini)?;
            }
        }
    }
    notify_folder(folder);
    Ok(())
}

pub fn refresh(folder: &Path) -> Result<()> {
    let folder = folder
        .canonicalize()
        .context("Không mở được thư mục đã chọn")?;
    ensure!(folder.is_dir(), "Đường dẫn không phải thư mục");
    if folder.join(BACKUP).exists() {
        let _guard = lock(&folder)?;
        refresh_locked(&folder)
    } else {
        notify_folder(&folder);
        Ok(())
    }
}

pub fn restore(folder: &Path) -> Result<()> {
    let folder = folder
        .canonicalize()
        .context("Không mở được thư mục đã chọn")?;
    let _guard = lock(&folder)?;
    let backup_path = folder.join(BACKUP);
    let original = load_backup(&backup_path)?.context("Thư mục này chưa có bản lưu icon")?;
    let ini = folder.join(PROFILE);
    let ini_meta = existing(&ini)?.context("desktop.ini đã bị thay đổi bên ngoài ứng dụng")?;
    let mut profile = Profile::read(&ini)?;
    let managed = profile.managed_icon();
    ensure!(
        managed.is_some() || original.reset_default && profile.icon_settings().is_empty(),
        "Icon thư mục đã bị thay đổi bên ngoài ứng dụng"
    );
    let folder_flags = fs::metadata(&folder)?.file_attributes();
    let restore_flags =
        (folder_flags & !FOLDER_CUSTOMIZATION) | (original.folder_flags & FOLDER_CUSTOMIZATION);

    profile.replace_icon(&original.original_icon);
    basic_attributes(&folder, restore_flags).context("Không khôi phục được thuộc tính thư mục")?;
    let result = if !original.had_profile && profile.only_shell_header() {
        cleanup(&ini)
    } else {
        let flags = ini_meta.file_attributes();
        let visibility = (flags & !(FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM))
            | original.profile_visibility;
        write_profile(&ini, &profile.encode(), Some(flags), visibility)
    };
    if let Err(error) = result {
        let _ = basic_attributes(&folder, folder_flags);
        return Err(error).context("Không khôi phục được desktop.ini");
    }
    notify_folder(&folder);
    if let Some(managed) = managed {
        let _ = cleanup(&folder.join(managed));
    }
    cleanup(&backup_path).context("Đã khôi phục icon nhưng chưa xoá được bản lưu")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_generated_files_and_repairs_legacy_visibility() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let folder = dir.path().canonicalize()?;
        let ini = folder.join(PROFILE);
        fs::write(&ini, b"[.ShellClassInfo]\r\nIconResource=Other.ico,0\r\n")?;
        let unrelated = folder.join(".ExtraIconFolder-unrelated.ico");
        fs::write(&unrelated, b"unrelated file")?;
        apply(&folder, include_bytes!("../assets/icons/Hồng.ico"))?;
        let icon = folder.join(Profile::read(&ini)?.managed_icon().unwrap());
        let backup = folder.join(BACKUP);
        let generated = [&ini, &backup, &icon];
        for path in generated {
            assert_eq!(
                fs::metadata(path)?.file_attributes() & HIDDEN_SYSTEM,
                HIDDEN_SYSTEM,
                "{path:?}"
            );
            basic_attributes(path, FILE_ATTRIBUTE_NORMAL)?;
        }
        refresh(&folder)?;
        for path in generated {
            assert_eq!(
                fs::metadata(path)?.file_attributes() & HIDDEN_SYSTEM,
                HIDDEN_SYSTEM,
                "{path:?}"
            );
        }
        assert_eq!(
            fs::metadata(&unrelated)?.file_attributes() & HIDDEN_SYSTEM,
            0
        );
        restore(&folder)?;
        assert_eq!(fs::metadata(&ini)?.file_attributes() & HIDDEN_SYSTEM, 0);
        assert_eq!(fs::read(&unrelated)?, b"unrelated file");
        Ok(())
    }

    #[test]
    fn default_preserves_external_icon_for_later_restore() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let ini = dir.path().join(PROFILE);
        fs::write(
            &ini,
            b"[.ShellClassInfo]\r\nIconResource=Other.ico,-3\r\nInfoTip=Keep me\r\n",
        )?;
        reset_default(dir.path())?;
        let reset = Profile::read(&ini)?;
        assert!(reset.icon_settings().is_empty());
        assert!(reset.lines.contains(&"InfoTip=Keep me".to_owned()));
        restore(dir.path())?;
        assert_eq!(
            Profile::read(&ini)?.icon_settings(),
            ["IconResource=Other.ico,-3"]
        );
        assert!(!can_restore(dir.path()));
        Ok(())
    }

    #[test]
    fn restore_works_after_apply_then_default() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let ico = include_bytes!("../assets/icons/Hồng.ico");
        apply(dir.path(), ico)?;
        reset_default(dir.path())?;
        let ini = dir.path().join(PROFILE);
        assert!(Profile::read(&ini)?.icon_settings().is_empty());
        restore(dir.path())?;
        assert!(!ini.exists());
        assert!(!can_restore(dir.path()));
        Ok(())
    }

    #[test]
    fn preserves_other_desktop_ini_entries_and_original_icon() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let folder = dir.path();
        let profile = folder.join(PROFILE);
        fs::write(&profile,b"; Keep this\r\n[.shellclassinfo]\r\nInfoTip=Original\r\nIconFile=old.ico\r\nIconIndex=3\r\n[ViewState]\r\nFolderType=Pictures\r\n")?;
        let data = include_bytes!("../assets/icons/Hồng.ico");
        apply(folder, data)?;
        let old = Profile::read(&profile)?
            .managed_icon()
            .context("custom icon path missing")?;
        assert_eq!(fs::read(folder.join(&old))?, data);
        assert_ne!(
            fs::metadata(folder)?.file_attributes() & FOLDER_CUSTOMIZATION,
            0
        );
        apply(folder, data)?;
        assert!(!folder.join(old).exists());
        let after = Profile::read(&profile)?;
        let current = after.managed_icon().context("custom icon path missing")?;
        assert!(after.lines.iter().any(|line| line == "InfoTip=Original"));
        assert!(after.lines.iter().any(|line| line == "FolderType=Pictures"));
        restore(folder)?;
        assert!(!folder.join(current).exists());
        assert!(!can_restore(folder));
        let restored = Profile::read(&profile)?;
        assert_eq!(
            restored.icon_settings(),
            vec!["IconFile=old.ico", "IconIndex=3"]
        );
        assert!(restored.lines.iter().any(|line| line == "InfoTip=Original"));
        assert_eq!(
            fs::metadata(folder)?.file_attributes() & FOLDER_CUSTOMIZATION,
            0
        );
        Ok(())
    }

    #[test]
    fn icon_and_recovery_follow_the_folder() -> Result<()> {
        let root = tempfile::tempdir()?;
        let from = root.path().join("Thư mục nguồn");
        let to = root.path().join("Thư mục đích");
        fs::create_dir(&from)?;
        apply(&from, include_bytes!("../assets/icons/Tím.ico"))?;
        fs::rename(&from, &to)?;
        restore(&to)?;
        assert!(!to.join(PROFILE).exists());
        assert!(!can_restore(&to));
        assert_eq!(fs::read_dir(&to)?.count(), 0);
        Ok(())
    }
}
