use crate::config::{Library, hash_id};
use anyhow::{Context, Result, ensure};
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Row, Transaction, TransactionBehavior, params,
    params_from_iter, types::Value,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Component, Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, UNIX_EPOCH},
};
use unicode_normalization::UnicodeNormalization;
use walkdir::{DirEntry, WalkDir};

const PAGE_SIZE: u64 = 24;
const COLUMNS: &str = "id,library,rel,legacy_id,folder,name,ext,size_bytes,mtime,author,publisher,publish_date,description,category,keyword,page_count,download_count,cover,revision,coalesce(strftime('%d/%m/%Y %H:%M',mtime,'unixepoch','localtime'),'') AS date_str";
pub const FOLDER_META: &str = ".EbookServerData";

pub struct Catalog {
    db: PathBuf,
    pub data: PathBuf,
    pub libraries: Vec<Library>,
    readers: Mutex<Vec<Connection>>,
    writer: Mutex<()>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct ListQuery {
    pub page: u32,
    pub q: String,
    pub sort: String,
    pub lib: String,
    pub path: String,
    pub ids: String,
}

#[derive(Debug, Serialize)]
pub struct Book {
    pub id: String,
    pub name: String,
    pub ext: String,
    pub folder: String,
    pub path: String,
    pub size_bytes: u64,
    pub date_str: String,
    pub mtime: i64,
    pub author: String,
    pub publisher: String,
    pub publish_date: String,
    pub description: String,
    pub category: String,
    pub keyword: String,
    pub page_count: u64,
    pub download_count: u64,
    pub has_cover: bool,
}

pub struct Record {
    pub book: Book,
    pub library: String,
    pub legacy_id: String,
    pub cover: String,
    pub revision: i64,
}

#[derive(Default)]
pub struct Metadata {
    pub author: String,
    pub publisher: String,
    pub publish_date: String,
    pub description: String,
    pub category: String,
    pub keyword: String,
    pub page_count: i64,
    pub download_count: i64,
    pub tele_file_id: String,
    pub channel_id: String,
    pub message_id: i64,
}

struct Entry {
    rel: String,
    name: String,
    ext: String,
    folder: String,
    size: u64,
    mtime: u64,
}

pub fn normalized(value: &str) -> String {
    value
        .to_lowercase()
        .replace('đ', "d")
        .nfkd()
        .filter(char::is_ascii)
        .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn extension(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|part| part.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub fn supported(ext: &str) -> bool {
    matches!(
        ext,
        "epub" | "pdf" | "azw3" | "mobi" | "prc" | "zip" | "rar" | "cbz"
    )
}

pub fn safe_filename(name: &str) -> bool {
    let parts = Path::new(name).components().collect::<Vec<_>>();
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    !name.is_empty()
        && name.len() <= 240
        && !name.ends_with(['.', ' '])
        && name.chars().all(|c| {
            !c.is_control() && !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
        && !matches!(stem.as_str(), "CON" | "AUX" | "NUL" | "PRN")
        && !((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
        && matches!(&parts[..], [Component::Normal(_)])
}

fn legacy_id(rel: &str) -> String {
    hash_id(&rel.to_lowercase())[..16].to_owned()
}

fn entry(root: &Library, path: &Path, multi: bool) -> Result<Entry> {
    let name = path
        .file_name()
        .and_then(|v| v.to_str())
        .context("Tên tệp không phải Unicode")?
        .to_owned();
    let rel = path
        .strip_prefix(&root.path)?
        .to_str()
        .context("Đường dẫn không phải Unicode")?
        .replace('\\', "/");
    let folder = rel.rsplit_once('/').map_or("", |(parent, _)| parent);
    let folder = if multi && folder.is_empty() {
        root.name.clone()
    } else if multi {
        format!("{}/{folder}", root.name)
    } else {
        folder.to_owned()
    };
    let metadata = fs::metadata(path)?;
    let mtime = metadata
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    Ok(Entry {
        rel,
        ext: extension(&name),
        name,
        folder,
        size: metadata.len(),
        mtime,
    })
}

impl Record {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        let cover: String = row.get("cover")?;
        Ok(Self {
            book: Book {
                id: row.get("id")?,
                name: row.get("name")?,
                ext: row.get("ext")?,
                folder: row.get("folder")?,
                path: row.get("rel")?,
                size_bytes: row.get("size_bytes")?,
                date_str: row.get("date_str")?,
                mtime: row.get("mtime")?,
                author: row.get("author")?,
                publisher: row.get("publisher")?,
                publish_date: row.get("publish_date")?,
                description: row.get("description")?,
                category: row.get("category")?,
                keyword: row.get("keyword")?,
                page_count: row.get("page_count")?,
                download_count: row.get("download_count")?,
                has_cover: !cover.is_empty(),
            },
            library: row.get("library")?,
            legacy_id: row.get("legacy_id")?,
            revision: row.get("revision")?,
            cover,
        })
    }
}

impl Catalog {
    pub fn open(data: PathBuf, libraries: Vec<Library>) -> Result<Self> {
        let catalog = Self {
            db: data.join("catalog.sqlite3"),
            data,
            libraries,
            readers: Mutex::default(),
            writer: Mutex::default(),
        };
        let mut db = catalog.connect(false)?;
        db.execute_batch("PRAGMA journal_mode=WAL;")?;
        db.execute_batch(include_str!("catalog.sql"))?;
        // Only configured roots participate in this edition. Preserve their rows if re-enabled later.
        let tx = db.transaction()?;
        let ids = catalog
            .libraries
            .iter()
            .map(|lib| lib.id.as_str())
            .collect::<Vec<_>>();
        tx.execute(
            &format!(
                "UPDATE books SET deleted=1 WHERE deleted=0 AND library NOT IN ({})",
                placeholders(ids.len())
            ),
            params_from_iter(ids),
        )?;
        tx.commit()?;
        Ok(catalog)
    }

    fn connect(&self, read_only: bool) -> Result<Connection> {
        let flags = if read_only {
            OpenFlags::SQLITE_OPEN_READ_ONLY
        } else {
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
        };
        let conn = Connection::open_with_flags(&self.db, flags | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        conn.busy_timeout(Duration::from_secs(4))?;
        if !read_only {
            conn.execute_batch("PRAGMA synchronous=NORMAL;")?;
        }
        Ok(conn)
    }

    pub fn read<T>(&self, run: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let cached = self.readers.lock().expect("reader pool poisoned").pop();
        let db = match cached {
            Some(db) => db,
            None => self.connect(true)?,
        };
        let result = run(&db);
        let mut pool = self.readers.lock().expect("reader pool poisoned");
        if pool.len() < 12 {
            pool.push(db);
        }
        result
    }

    fn write<T>(&self, run: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        let _lock = self.writer.lock().expect("catalog writer poisoned");
        let mut db = self.connect(false)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = run(&tx)?;
        tx.commit()?;
        Ok(result)
    }

    pub fn library(&self, id: &str) -> Result<&Library> {
        self.libraries
            .iter()
            .find(|lib| lib.id == id)
            .context("Không tìm thấy tủ sách")
    }

    pub fn disk_path(&self, record: &Record) -> Result<PathBuf> {
        let lib = self.library(&record.library)?;
        let path = lib
            .path
            .join(&record.book.path)
            .canonicalize()
            .context("Không tìm thấy tệp sách")?;
        ensure!(
            path.is_file() && path.starts_with(&lib.path) && !path.starts_with(&self.data),
            "Đường dẫn sách không hợp lệ"
        );
        Ok(path)
    }

    pub fn cover_path(&self, record: &Record) -> Option<PathBuf> {
        let candidate = match record.cover.as_str() {
            "legacy" => {
                let lib = self.library(&record.library).ok()?;
                let path = lib
                    .path
                    .join(FOLDER_META)
                    .join("covers")
                    .join(format!("{}.jpg", record.legacy_id));
                let real = path.canonicalize().ok()?;
                (real.starts_with(&lib.path) && real.is_file()).then_some(real)?
            }
            name if matches!(name, "jpg" | "png" | "webp") => self
                .data
                .join("covers")
                .join(format!("{}.{name}", record.book.id)),
            _ => return None,
        };
        candidate.is_file().then_some(candidate)
    }

    pub fn scan(&self, stopping: &AtomicBool) -> Result<()> {
        let mut failed = Vec::new();
        for lib in &self.libraries {
            if stopping.load(Ordering::Relaxed) {
                break;
            }
            match self.scan_library(lib, stopping) {
                Ok(()) => (),
                Err(error) => {
                    eprintln!("Không cập nhật được tủ {}: {error:#}", lib.name);
                    failed.push(lib.name.as_str());
                }
            }
        }
        ensure!(failed.is_empty(), "Lỗi quét tủ sách: {}", failed.join(", "));
        Ok(())
    }

    fn scan_library(&self, lib: &Library, stopping: &AtomicBool) -> Result<()> {
        let mut conn = self.connect(false)?;
        conn.execute_batch("PRAGMA temp_store=FILE;")?;
        let revision = current_revision(&conn)?;
        let already_imported: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM books WHERE library=?1)",
            [&lib.id],
            |row| row.get(0),
        )?;
        let legacy_db = lib.path.join(FOLDER_META).join("ebook_index.db");
        let legacy = if !already_imported && legacy_db.is_file() {
            Some(Legacy::open(&legacy_db)?)
        } else {
            None
        };

        conn.execute_batch(
            "CREATE TEMP TABLE stage(
                id TEXT PRIMARY KEY, rel TEXT UNIQUE, legacy_id TEXT, folder TEXT, sort_name TEXT,
                name TEXT, name_search TEXT, folder_search TEXT, ext TEXT, size_bytes INTEGER, mtime INTEGER,
                author TEXT,publisher TEXT,publish_date TEXT,description TEXT,category TEXT,keyword TEXT,
                tag_search TEXT,page_count INTEGER,download_count INTEGER,tele_file_id TEXT,channel_id TEXT,
                message_id INTEGER,cover TEXT,processed INTEGER
            );"
        )?;
        // Only the staging table is touched during disk traversal. WAL readers keep the old catalogue.
        {
            let stage = conn.transaction()?;
            let mut insert = stage.prepare_cached(
                "INSERT INTO stage VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25)"
            )?;
            for item in WalkDir::new(&lib.path)
                .follow_links(false)
                .into_iter()
                .filter_entry(|item| allowed_entry(item, &self.data))
            {
                if stopping.load(Ordering::Relaxed) {
                    return Ok(());
                }
                let item = item?;
                if !item.file_type().is_file() {
                    continue;
                }
                let Some(name) = item.file_name().to_str() else {
                    continue;
                };
                if !supported(&extension(name)) {
                    continue;
                }
                let file = match entry(lib, item.path(), self.libraries.len() > 1) {
                    Ok(value) => value,
                    Err(error)
                        if error
                            .downcast_ref::<std::io::Error>()
                            .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound) =>
                    {
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                let old_id = legacy_id(&file.rel);
                let id = hash_id(&format!("{}/{}", lib.id, file.rel));
                let has_legacy_cover = lib
                    .path
                    .join(FOLDER_META)
                    .join("covers")
                    .join(format!("{old_id}.jpg"))
                    .is_file();
                let cover = if has_legacy_cover { "legacy" } else { "" };
                let metadata = if let Some(ref legacy) = legacy {
                    legacy.get(&old_id)?
                } else {
                    None
                };
                let processed = metadata.as_ref().is_some_and(|(_, done)| *done);
                let meta = metadata.map(|(meta, _)| meta).unwrap_or_default();
                let tags = normalized(&format!(
                    "{} {} {}",
                    meta.category, meta.keyword, meta.author
                ));
                insert.execute(params![
                    id,
                    file.rel,
                    old_id,
                    file.folder,
                    file.name.to_lowercase(),
                    file.name,
                    normalized(&file.name),
                    normalized(&file.folder),
                    file.ext,
                    file.size,
                    file.mtime,
                    meta.author,
                    meta.publisher,
                    meta.publish_date,
                    meta.description,
                    meta.category,
                    meta.keyword,
                    tags,
                    meta.page_count,
                    meta.download_count,
                    meta.tele_file_id,
                    meta.channel_id,
                    meta.message_id,
                    cover,
                    processed
                ])?;
            }
            drop(insert);
            stage.commit()?;
        }

        let _writer = self.writer.lock().expect("catalog writer poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO books(id,library,rel,legacy_id,folder,sort_name,name,name_search,folder_search,ext,
                  size_bytes,mtime,author,publisher,publish_date,description,category,keyword,tag_search,page_count,
                  download_count,tele_file_id,channel_id,message_id,cover,processed)
             SELECT CASE WHEN EXISTS(SELECT 1 FROM books old WHERE old.id=s.id AND old.rel<>s.rel)
                         THEN lower(hex(randomblob(16))) ELSE s.id END,
                  ?1,s.rel,s.legacy_id,s.folder,s.sort_name,s.name,s.name_search,s.folder_search,s.ext,
                  s.size_bytes,s.mtime,s.author,s.publisher,s.publish_date,s.description,s.category,s.keyword,s.tag_search,s.page_count,
                  s.download_count,s.tele_file_id,s.channel_id,s.message_id,s.cover,s.processed FROM stage s
             WHERE NOT EXISTS(SELECT 1 FROM books old WHERE old.id=s.id AND old.rel<>s.rel AND old.revision>?2)
             ON CONFLICT(library,rel) DO UPDATE SET
                folder=excluded.folder, folder_search=excluded.folder_search, size_bytes=excluded.size_bytes,
                mtime=excluded.mtime, deleted=0, cover=CASE WHEN books.cover='' THEN excluded.cover ELSE books.cover END
             WHERE books.revision<=?2 AND (
                books.deleted<>0 OR books.folder<>excluded.folder OR books.size_bytes<>excluded.size_bytes
                OR books.mtime<>excluded.mtime OR (books.cover='' AND excluded.cover<>'')
             )",
            params![lib.id, revision],
        )?;
        tx.execute(
            "UPDATE books SET deleted=1 WHERE deleted=0 AND library=?1 AND revision<=?2
                AND NOT EXISTS(SELECT 1 FROM stage WHERE stage.rel=books.rel)",
            params![lib.id, revision],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn upload(
        &self,
        temp: tempfile::NamedTempFile,
        dir: &Path,
        name: &str,
        size: u64,
    ) -> Result<Option<String>> {
        let lib = &self.libraries[0];
        let dest = dir.join(name);
        let mut published = false;
        let result = self.write(|db| {
            let duplicate: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM books WHERE library=?1 AND deleted=0 AND sort_name=?2 AND size_bytes=?3)",
                params![lib.id, name.to_lowercase(), size], |row| row.get(0))?;
            if duplicate { return Ok(None); }
            temp.persist_noclobber(&dest).with_context(|| format!("Không lưu được tệp {name} (tên có thể đã tồn tại)"))?;
            published = true;
            let file = entry(lib, &dest, self.libraries.len() > 1)?;
            let found: Option<String> = db.query_row(
                "SELECT id FROM books WHERE library=?1 AND rel=?2", params![lib.id, file.rel], |row| row.get(0)
            ).optional()?;
            let id = found.unwrap_or_else(|| format!("{:032x}",rand::random::<u128>()));
            let revision = next_revision(db)?;
            db.execute(
                "INSERT INTO books(id,library,rel,legacy_id,folder,sort_name,name,name_search,folder_search,
                     ext,size_bytes,mtime,revision) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
                 ON CONFLICT(library,rel) DO UPDATE SET size_bytes=excluded.size_bytes,mtime=excluded.mtime,
                     deleted=0,revision=excluded.revision,processed=0",
                params![id, lib.id, file.rel, legacy_id(&file.rel), file.folder, file.name.to_lowercase(),
                    file.name, normalized(&file.name), normalized(&file.folder), file.ext, file.size, file.mtime, revision],
            )?;
            Ok(Some(id))
        });
        if result.is_err() && published {
            if let Err(error) = fs::remove_file(&dest) {
                eprintln!("Không dọn được tệp tải lên {}: {error}", dest.display());
            }
        }
        result
    }

    pub fn apply_metadata(
        &self,
        record: &Record,
        meta: &Metadata,
        cover: Option<(&[u8], &str)>,
        automatic: bool,
    ) -> Result<()> {
        self.write(|db| self.write_metadata(db, record, meta, cover, automatic))
    }

    fn write_metadata(
        &self,
        db: &Connection,
        record: &Record,
        meta: &Metadata,
        cover: Option<(&[u8], &str)>,
        automatic: bool,
    ) -> Result<()> {
        let live = get_record(db, &record.book.id)?.context("Sách không còn trong tủ")?;
        ensure!(
            live.revision == record.revision,
            "Thông tin sách đã thay đổi. Mở lại sách và thử lại."
        );
        let revision = next_revision(db)?;
        let cover = if let Some((bytes, suffix)) = cover {
            if automatic && !live.cover.is_empty() {
                live.cover
            } else {
                use std::io::Write;
                let dir = self.data.join("covers");
                let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
                temp.write_all(bytes)?;
                temp.persist(dir.join(format!("{}.{suffix}", live.book.id)))?;
                suffix.to_owned()
            }
        } else {
            live.cover
        };
        let note = |new: &str, previous: &str| {
            if automatic && !previous.is_empty() {
                previous.to_owned()
            } else {
                new.to_owned()
            }
        };
        let author = note(&meta.author, &live.book.author);
        let category = note(&meta.category, &live.book.category);
        let keyword = note(&meta.keyword, &live.book.keyword);
        let tags = normalized(&format!("{category} {keyword} {author}"));
        let pages = if automatic && meta.page_count > 0 {
            meta.page_count
        } else {
            live.book.page_count as i64
        };
        db.execute(
            "UPDATE books SET author=?2,publisher=?3,publish_date=?4,description=?5,category=?6,keyword=?7,
                tag_search=?8,cover=?9,processed=1,revision=?10,page_count=?11 WHERE id=?1",
            params![live.book.id, author, note(&meta.publisher,&live.book.publisher),
                note(&meta.publish_date,&live.book.publish_date),note(&meta.description,&live.book.description),
                category,keyword,tags,cover,revision,pages],
        )?;
        Ok(())
    }

    pub fn edit(
        &self,
        record: &Record,
        meta: &Metadata,
        cover: Option<(&[u8], &str)>,
        filename: Option<&str>,
        title: Option<&str>,
    ) -> Result<()> {
        let mut moved = None;
        let result = self.write(|db| {
            let old_filename = Path::new(&record.book.path)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            let old_stem = Path::new(old_filename)
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            let mut final_filename = old_filename.to_owned();
            let mut rel = record.book.path.clone();
            if let Some(stem) = filename
                .map(str::trim)
                .filter(|stem| !stem.is_empty() && *stem != old_stem)
            {
                final_filename = format!("{stem}.{}", record.book.ext);
                ensure!(safe_filename(&final_filename), "Tên tệp mới không hợp lệ");
                let source = self.disk_path(record)?;
                let dest = source.with_file_name(&final_filename);
                // Reserve the new name before rename so a file already on disk cannot be overwritten.
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&dest)
                    .context("Không thể đổi tên: tên tệp mới đã có hoặc thư mục chỉ đọc")?;
                if let Err(error) = fs::rename(&source, &dest) {
                    let _ = fs::remove_file(&dest);
                    return Err(error.into());
                }
                moved = Some((dest, source));
                rel = match rel.rsplit_once('/') {
                    Some((prefix, _)) => format!("{prefix}/{final_filename}"),
                    None => final_filename.clone(),
                };
            }
            let mut title = title
                .filter(|value| !value.trim().is_empty())
                .unwrap_or(&record.book.name)
                .trim()
                .to_owned();
            if title == old_filename && final_filename != old_filename {
                title = final_filename;
            }
            ensure!(
                title.len() <= 1024 && !title.chars().any(char::is_control),
                "Tên hiển thị không hợp lệ"
            );
            if extension(&title) != record.book.ext {
                title.push('.');
                title.push_str(&record.book.ext);
            }
            self.write_metadata(db, record, meta, cover, false)?;
            db.execute(
                "UPDATE books SET rel=?2,name=?3,name_search=?4,sort_name=?5 WHERE id=?1",
                params![
                    record.book.id,
                    rel,
                    title,
                    normalized(&title),
                    title.to_lowercase()
                ],
            )?;
            Ok(())
        });
        if let (Err(_), Some((target, path))) = (&result, moved) {
            if let Err(error) = fs::rename(&target, &path) {
                eprintln!("Không khôi phục được tên cũ {}: {error}", path.display());
            }
        }
        result
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        let mut moved = None;
        let result = self.write(|db| {
            let record = get_record(db, id)?.context("Không tìm thấy sách")?;
            let path = self.disk_path(&record)?;
            let library = self.library(&record.library)?;
            let trash = library.path.join(FOLDER_META).join("rust-trash");
            fs::create_dir_all(&trash)?;
            let trash = trash.canonicalize()?;
            ensure!(
                trash.starts_with(&library.path),
                "Thư mục lưu tệp đã xóa không hợp lệ"
            );
            let target = trash.join(format!(
                "{}-{:016x}.{}",
                record.book.id,
                rand::random::<u64>(),
                record.book.ext
            ));
            fs::rename(&path, &target)?;
            moved = Some((target, path));
            db.execute(
                "UPDATE books SET deleted=1,revision=?2 WHERE id=?1",
                params![record.book.id, next_revision(db)?],
            )?;
            Ok(())
        });
        if let (Err(_), Some((target, path))) = (&result, moved) {
            if let Err(error) = fs::rename(&target, &path) {
                eprintln!("Không khôi phục được {}: {error}", path.display());
            }
        }
        result
    }

    pub fn pending_metadata(&self) -> Result<Vec<Record>> {
        self.read(|db| {
            let mut stmt = db.prepare(&format!("SELECT {COLUMNS} FROM books WHERE deleted=0 AND processed=0 AND ext='epub' LIMIT 32"))?;
            Ok(stmt.query_map([],Record::from_row)?.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    pub fn flush_downloads(&self, counts: &HashMap<String, u64>) -> Result<()> {
        if counts.is_empty() {
            return Ok(());
        }
        self.write(|db| {
            let mut stmt =
                db.prepare_cached("UPDATE books SET download_count=download_count+?2 WHERE id=?1")?;
            for (id, count) in counts {
                stmt.execute(params![id, count])?;
            }
            Ok(())
        })
    }
}

fn allowed_entry(entry: &DirEntry, data: &Path) -> bool {
    entry.depth() == 0 || (entry.file_name() != FOLDER_META && entry.path() != data)
}

fn current_revision(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT number FROM settings WHERE key='revision'",
        [],
        |row| row.get(0),
    )?)
}

fn next_revision(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row(
        "UPDATE settings SET number=number+1 WHERE key='revision' RETURNING number",
        [],
        |row| row.get(0),
    )?)
}

pub fn placeholders(length: usize) -> String {
    vec!["?"; length].join(",")
}

pub fn get_record(conn: &Connection, key: &str) -> Result<Option<Record>> {
    if key.len() == 32 && key.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Ok(conn
            .query_row(
                &format!("SELECT {COLUMNS} FROM books WHERE id=? AND deleted=0"),
                [key],
                Record::from_row,
            )
            .optional()?);
    }
    if key.len() != 16 || !key.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Ok(None);
    }
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM books WHERE legacy_id=? AND deleted=0 LIMIT 2"
    ))?;
    let mut rows = stmt.query([key])?;
    let first = rows.next()?.map(Record::from_row).transpose()?;
    // An ambiguous legacy link must never open the wrong book.
    Ok(if rows.next()?.is_some() { None } else { first })
}

struct Legacy {
    conn: Connection,
    select: String,
}

impl Legacy {
    fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.busy_timeout(Duration::from_secs(3))?;
        let names = {
            let mut columns = conn.prepare("PRAGMA table_info(books)")?;
            columns
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        ensure!(
            names.iter().any(|name| name == "id"),
            "Chỉ mục cũ không có bảng sách hợp lệ"
        );
        let columns = [
            "author",
            "publisher",
            "publish_date",
            "description",
            "category",
            "keyword",
            "page_count",
            "download_count",
            "tele_file_id",
            "channel_id",
            "message_id",
            "info_extracted",
        ];
        let select = columns
            .iter()
            .map(|name| {
                let default = if matches!(
                    *name,
                    "page_count" | "download_count" | "message_id" | "info_extracted"
                ) {
                    "0"
                } else {
                    "''"
                };
                if names.iter().any(|column| column == name) {
                    format!("coalesce({name},{default})")
                } else {
                    default.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(",");
        Ok(Self {
            conn,
            select: format!("SELECT {select} FROM books WHERE id=?1"),
        })
    }
    fn get(&self, id: &str) -> Result<Option<(Metadata, bool)>> {
        let mut stmt = self.conn.prepare_cached(&self.select)?;
        Ok(stmt
            .query_row([id], |row| {
                Ok((
                    Metadata {
                        author: row.get(0)?,
                        publisher: row.get(1)?,
                        publish_date: row.get(2)?,
                        description: row.get(3)?,
                        category: row.get(4)?,
                        keyword: row.get(5)?,
                        page_count: row.get(6)?,
                        download_count: row.get(7)?,
                        tele_file_id: row.get(8)?,
                        channel_id: row.get(9)?,
                        message_id: row.get(10)?,
                    },
                    row.get(11)?,
                ))
            })
            .optional()?)
    }
}

pub fn list(
    conn: &Connection,
    input: ListQuery,
    folders: bool,
    explicit_ids: Vec<String>,
) -> Result<serde_json::Value> {
    let page = input.page.max(1);
    let terms = normalized(&input.q.chars().take(256).collect::<String>());
    let mut filters = vec!["books.deleted=0".to_owned()];
    let mut args: Vec<Value> = Vec::new();
    let from = if terms.is_empty() {
        " FROM books"
    } else {
        filters.push("books_fts MATCH ?".into());
        args.push(
            terms
                .split_whitespace()
                .take(20)
                .map(|term| format!("\"{term}\"*"))
                .collect::<Vec<_>>()
                .join(" AND ")
                .into(),
        );
        " FROM books_fts JOIN books ON books.rowid=books_fts.rowid"
    };

    let mut valid_ids = Vec::new();
    let ids = if explicit_ids.is_empty() && !input.ids.is_empty() {
        input
            .ids
            .split(',')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect()
    } else {
        explicit_ids
    };
    if !ids.is_empty() {
        let mut resolved = Vec::new();
        for id in ids.into_iter().take(400) {
            if let Some(record) = get_record(conn, &id)? {
                valid_ids.push(record.book.id.clone());
                resolved.push(record.book.id);
            }
        }
        if resolved.is_empty() {
            filters.push("0".into());
        } else {
            filters.push(format!("books.id IN ({})", placeholders(resolved.len())));
            args.extend(resolved.into_iter().map(Value::from));
        }
    } else if !input.lib.is_empty() {
        filters.push("books.library=?".into());
        args.push(input.lib.into());
    }

    let path = input.path.replace('\\', "/");
    let prefix = if path.is_empty() {
        String::new()
    } else {
        format!("{path}/")
    };
    let mut children = Vec::new();
    if folders {
        if page == 1 {
            let mut child_args: Vec<Value> = vec![((prefix.chars().count() + 1) as i64).into()];
            child_args.extend(args.iter().cloned());
            let mut child_filters = filters.clone();
            if path.is_empty() {
                child_filters.push("books.folder>''".into());
            } else {
                child_filters.push("books.folder>=? AND books.folder<?".into());
                child_args.extend([prefix.clone().into(), format!("{path}0").into()]);
            }
            let query = format!(
                "SELECT DISTINCT CASE WHEN instr(tail,'/')>0 THEN substr(tail,1,instr(tail,'/')-1) ELSE tail END
                 FROM (SELECT substr(books.folder,?) AS tail{from} WHERE {}) ORDER BY 1",
                child_filters.join(" AND ")
            );
            let mut stmt = conn.prepare(&query)?;
            for name in
                stmt.query_map(params_from_iter(child_args), |row| row.get::<_, String>(0))?
            {
                children.push(format!("{prefix}{}", name?));
            }
        }
        if terms.is_empty() {
            filters.push("books.folder=?".into());
            args.push(path.into());
        } else if !path.is_empty() {
            filters.push("(books.folder=? OR (books.folder>=? AND books.folder<?))".into());
            args.extend([
                path.clone().into(),
                prefix.into(),
                format!("{path}0").into(),
            ]);
        }
    }

    let tail = format!("{from} WHERE {}", filters.join(" AND "));
    let count: u64 = conn.query_row(
        &format!("SELECT count(*){tail}"),
        params_from_iter(args.iter()),
        |row| row.get(0),
    )?;
    let order = match input.sort.as_str() {
        "za" => "sort_name DESC, id DESC",
        "oldest" => "mtime,id",
        "newest" => "mtime DESC,id DESC",
        "downloads" => "download_count DESC,mtime DESC,id",
        "relevance" if !terms.is_empty() => "bm25(books_fts,5,2,1),sort_name,id",
        _ => "sort_name,id",
    };
    args.extend([
        Value::from(PAGE_SIZE as i64),
        Value::from(i64::from(page - 1) * PAGE_SIZE as i64),
    ]);
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS}{tail} ORDER BY {order} LIMIT ? OFFSET ?"
    ))?;
    let books = stmt
        .query_map(params_from_iter(args), Record::from_row)?
        .map(|row| row.map(|record| record.book))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let total_pages = count.div_ceil(PAGE_SIZE).max(1);
    Ok(if folders {
        serde_json::json!({"folders":children,"books":books,"total_books":count,"total_pages":total_pages,"current_page":page})
    } else {
        serde_json::json!({"books":books,"total":count,"total_pages":total_pages,"current_page":page,"valid_ids":valid_ids})
    })
}
