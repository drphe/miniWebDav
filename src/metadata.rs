use crate::catalog::{Catalog, Metadata};
use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    io::{BufReader, Read},
    path::{Component, Path},
    sync::atomic::{AtomicBool, Ordering},
};
use zip::ZipArchive;

pub const MAX_COVER: u64 = 8 * 1024 * 1024;

pub fn picture_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("webp")
    } else {
        None
    }
}

fn member(zip: &mut ZipArchive<BufReader<File>>, name: &str, limit: u64) -> Result<Vec<u8>> {
    let file = zip.by_name(name)?;
    ensure!(file.size() <= limit, "Phần dữ liệu EPUB quá lớn");
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "Phần dữ liệu EPUB quá lớn");
    Ok(bytes)
}

fn item_path(opf: &str, href: &str) -> Option<String> {
    if href.contains(['\\', ':']) {
        return None;
    }
    let mut bytes = Vec::new();
    let mut raw = href.split('#').next()?.bytes();
    while let Some(byte) = raw.next() {
        if byte == b'%' {
            let hex = |v: u8| (v as char).to_digit(16).map(|num| num as u8);
            bytes.push(hex(raw.next()?)? * 16 + hex(raw.next()?)?);
        } else {
            bytes.push(byte);
        }
    }
    let href = String::from_utf8(bytes).ok()?;
    if href.contains(['\\', ':']) {
        return None;
    }
    let full = Path::new(opf).parent()?.join(href);
    let mut parts = Vec::new();
    for part in full.components() {
        match part {
            Component::Normal(name) => parts.push(name.to_str()?),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            _ => return None,
        }
    }
    Some(parts.join("/"))
}

pub fn epub(path: &Path) -> Result<(Metadata, Option<Vec<u8>>)> {
    let mut zip = ZipArchive::new(BufReader::new(File::open(path)?))?;
    let container = String::from_utf8(member(&mut zip, "META-INF/container.xml", 1024 * 1024)?)?;
    let container = roxmltree::Document::parse(&container)?;
    let opf = container
        .descendants()
        .find(|node| node.has_tag_name("rootfile"))
        .and_then(|node| node.attribute("full-path"))
        .context("EPUB thiếu OPF")?;
    let xml = String::from_utf8(member(&mut zip, opf, 2 * 1024 * 1024)?)?;
    let doc = roxmltree::Document::parse(&xml)?;
    let meta = |tag| {
        doc.descendants()
            .find(|node| node.has_tag_name(tag))
            .and_then(|node| node.text())
            .unwrap_or("")
            .trim()
            .chars()
            .take(16_384)
            .collect::<String>()
    };
    let old_cover_id = doc
        .descendants()
        .find(|node| node.has_tag_name("meta") && node.attribute("name") == Some("cover"))
        .and_then(|node| node.attribute("content"));
    let candidates = doc.descendants().filter(|node| {
        node.has_tag_name("item")
            && node
                .attribute("media-type")
                .is_some_and(|mime| mime.starts_with("image/"))
    });
    let mut cover_paths = candidates
        .filter_map(|node| {
            let href = node.attribute("href")?;
            let matches = node
                .attribute("properties")
                .is_some_and(|value| value.split_whitespace().any(|p| p == "cover-image"))
                || old_cover_id.is_some_and(|id| node.attribute("id") == Some(id));
            let score = if matches {
                0
            } else if href.to_ascii_lowercase().contains("cover") {
                1
            } else {
                2
            };
            Some((score, item_path(opf, href)?))
        })
        .collect::<Vec<_>>();
    cover_paths.sort_by_key(|(score, _)| *score);
    let cover = cover_paths
        .into_iter()
        .take(8)
        .filter_map(|(_, name)| member(&mut zip, &name, MAX_COVER).ok())
        .find(|bytes| picture_type(bytes).is_some());
    Ok((
        Metadata {
            author: meta("creator"),
            publisher: meta("publisher"),
            publish_date: meta("date"),
            description: meta("description"),
            category: meta("subject"),
            ..Default::default()
        },
        cover,
    ))
}

pub fn run(catalog: &Catalog, stopping: &AtomicBool) -> Result<()> {
    while !stopping.load(Ordering::Relaxed) {
        let books = catalog.pending_metadata()?;
        if books.is_empty() {
            break;
        }
        let mut progress = false;
        for record in books {
            if stopping.load(Ordering::Relaxed) {
                break;
            }
            let extracted = catalog.disk_path(&record).and_then(|path| epub(&path));
            let (meta, cover) = match extracted {
                Ok(value) => value,
                Err(error) => {
                    eprintln!(
                        "Không đọc được metadata EPUB {}: {error:#}",
                        record.book.name
                    );
                    (Metadata::default(), None)
                }
            };
            let picture = cover
                .as_deref()
                .and_then(|bytes| picture_type(bytes).map(|suffix| (bytes, suffix)));
            match catalog.apply_metadata(&record, &meta, picture, true) {
                Ok(()) => progress = true,
                Err(error) => eprintln!("Không lưu được metadata {}: {error:#}", record.book.name),
            }
        }
        if !progress {
            break;
        }
    }
    Ok(())
}
