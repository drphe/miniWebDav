use super::{Mounted, checked_path};
use axum::{
    body::Body,
    extract::Request,
    http::{HeaderMap, Method, StatusCode, Uri, header},
    response::IntoResponse,
};
use futures_util::StreamExt;
use std::{io, path::PathBuf};
use tokio::io::AsyncWriteExt;

pub(super) const STAGING_PREFIX: &str = ".tranferit-upload-";

pub(super) async fn put(
    share: &Mounted,
    destination: PathBuf,
    request: Request,
) -> Result<(StatusCode, HeaderMap), StatusCode> {
    let (parts, body) = request.into_parts();
    let parent = destination.parent().ok_or(StatusCode::CONFLICT)?;
    let staging = tempfile::Builder::new()
        .prefix(STAGING_PREFIX)
        .tempfile_in(parent)
        .map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => StatusCode::CONFLICT,
            io::ErrorKind::PermissionDenied => StatusCode::FORBIDDEN,
            _ => StatusCode::INSUFFICIENT_STORAGE,
        })?;
    let file = tokio::fs::File::from_std(staging.reopen().map_err(|_| StatusCode::FORBIDDEN)?);
    let mut writer = tokio::io::BufWriter::with_capacity(256 * 1024, file);
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        writer
            .write_all(&chunk.map_err(|_| StatusCode::BAD_REQUEST)?)
            .await
            .map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
    }
    writer
        .flush()
        .await
        .map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
    writer
        .into_inner()
        .sync_all()
        .await
        .map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;

    let _guard = share.sync_writes.lock().await;
    if checked_path(share, parts.uri.path()).as_ref() != Some(&destination) {
        return Err(StatusCode::FORBIDDEN);
    }
    let exists = match tokio::fs::symlink_metadata(&destination).await {
        Ok(metadata) if metadata.is_file() => true,
        Ok(_) => return Err(StatusCode::CONFLICT),
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(_) => return Err(StatusCode::FORBIDDEN),
    };
    if parts.headers.contains_key(header::IF_MATCH)
        || parts.headers.contains_key(header::IF_NONE_MATCH)
    {
        let before = etag(share, &parts.uri).await;
        check_condition(&parts.headers, header::IF_MATCH, exists, before.as_ref())?;
        check_condition(
            &parts.headers,
            header::IF_NONE_MATCH,
            exists,
            before.as_ref(),
        )?;
    }

    let published = if exists {
        staging.persist(&destination)
    } else {
        staging.persist_noclobber(&destination)
    };
    if let Err(error) = published {
        return Err(match error.error.kind() {
            io::ErrorKind::AlreadyExists => StatusCode::PRECONDITION_FAILED,
            io::ErrorKind::PermissionDenied => StatusCode::FORBIDDEN,
            _ => StatusCode::INSUFFICIENT_STORAGE,
        });
    }
    let mut headers = HeaderMap::new();
    if let Some(value) = etag(share, &parts.uri).await {
        headers.insert(header::ETAG, value);
    }
    Ok((
        if exists {
            StatusCode::NO_CONTENT
        } else {
            StatusCode::CREATED
        },
        headers,
    ))
}

async fn etag(share: &Mounted, uri: &Uri) -> Option<header::HeaderValue> {
    let request = Request::builder()
        .method(Method::HEAD)
        .uri(uri)
        .body(Body::empty())
        .ok()?;
    share
        .dav
        .handle(request)
        .await
        .into_response()
        .headers()
        .get(header::ETAG)
        .cloned()
}

fn check_condition(
    headers: &HeaderMap,
    name: header::HeaderName,
    exists: bool,
    current: Option<&header::HeaderValue>,
) -> Result<(), StatusCode> {
    let Some(condition) = headers.get(&name) else {
        return Ok(());
    };
    let condition = condition.to_str().map_err(|_| StatusCode::BAD_REQUEST)?;
    let negate = name == header::IF_NONE_MATCH;
    let found = if condition == "*" {
        exists
    } else {
        let current = current.and_then(|value| value.to_str().ok());
        condition.split(',').map(str::trim).any(|tag| {
            let expected = if negate {
                tag.trim_start_matches("W/")
            } else {
                tag
            };
            current == Some(expected)
        })
    };
    if found == negate {
        Err(StatusCode::PRECONDITION_FAILED)
    } else {
        Ok(())
    }
}
