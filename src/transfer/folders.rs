use super::{BAD_NAME, IO_ERROR, SharedFile, UploadError, valid_filename};
use anyhow::{Context, Result, ensure};
use axum::http::StatusCode;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};
use tempfile::{NamedTempFile, TempDir};
use zip::{ZipWriter, write::SimpleFileOptions};

pub(super) struct Staged {
    pub id: String,
    pub temp: Arc<TempDir>,
    name: String,
}

impl Staged {
    pub fn new(base: &Path, name: String) -> Result<Self, UploadError> {
        if fs::canonicalize(base).map_err(|_| IO_ERROR)? != base {
            return Err(IO_ERROR);
        }
        let mut random = [0; 12];
        getrandom::fill(&mut random).map_err(|_| IO_ERROR)?;
        let temp = tempfile::Builder::new()
            .prefix(".tranferit-folder-")
            .tempdir_in(base)
            .map_err(|_| IO_ERROR)?;
        Ok(Self {
            id: URL_SAFE_NO_PAD.encode(random),
            temp: Arc::new(temp),
            name,
        })
    }

    pub fn commit(&self, base: &Path) -> Result<PathBuf, UploadError> {
        if fs::canonicalize(base).map_err(|_| IO_ERROR)? != base {
            return Err(IO_ERROR);
        }
        let target = base.join(&self.name);
        let entries = fs::read_dir(self.temp.path())
            .map_err(|_| IO_ERROR)?
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<io::Result<Vec<_>>>()
            .map_err(|_| IO_ERROR)?;
        fs::create_dir(&target).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                (StatusCode::CONFLICT, "Nơi lưu đã có mục cùng tên thư mục.")
            } else {
                IO_ERROR
            }
        })?;
        for (index, entry) in entries.iter().enumerate() {
            if fs::rename(self.temp.path().join(entry), target.join(entry)).is_err() {
                for moved in &entries[..index] {
                    let _ = fs::rename(target.join(moved), self.temp.path().join(moved));
                }
                let _ = fs::remove_dir(&target);
                return Err(IO_ERROR);
            }
        }
        Ok(target)
    }
}

pub(super) fn relative(name: &str) -> Result<PathBuf, UploadError> {
    if name.len() > 3000 {
        return Err(BAD_NAME);
    }
    let mut path = PathBuf::new();
    for part in name.split('/') {
        if !valid_filename(part) {
            return Err(BAD_NAME);
        }
        path.push(part);
    }
    Ok(path)
}

pub(super) fn archive(path: &Path) -> Result<SharedFile> {
    let base = fs::canonicalize(path).context("Không mở được thư mục gửi")?;
    ensure!(base.is_dir(), "Hãy chọn thư mục gửi");
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| valid_filename(name))
        .context("Tên thư mục không hợp lệ")?;
    let mut temp = NamedTempFile::new()?;
    let mut zip = ZipWriter::new(temp.as_file_mut());
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.add_directory(format!("{name}/"), options)?;
    let mut pending = vec![base.clone()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory)? {
            let path = entry?.path();
            let metadata = fs::symlink_metadata(&path)?;
            if crate::server::is_link(&metadata) {
                continue;
            }
            let relative: Vec<_> = path
                .strip_prefix(&base)?
                .iter()
                .map(|part| {
                    part.to_str()
                        .filter(|part| valid_filename(part))
                        .context("Tên mục trong thư mục không hợp lệ")
                })
                .collect::<Result<_>>()?;
            let entry = format!("{name}/{}", relative.join("/"));
            if metadata.is_dir() {
                zip.add_directory(format!("{entry}/"), options)?;
                pending.push(path);
            } else if metadata.is_file() {
                zip.start_file(entry, options.large_file(metadata.len() > u32::MAX as u64))?;
                io::copy(&mut fs::File::open(path)?, &mut zip)?;
            }
        }
    }
    zip.finish()?;
    let size = temp.as_file().metadata()?.len();
    let archive = Arc::new(temp.into_temp_path());
    let path = fs::canonicalize(archive.as_ref())?;
    Ok(SharedFile {
        path,
        name: format!("{name}.zip"),
        size,
        archive: Some(archive),
    })
}
