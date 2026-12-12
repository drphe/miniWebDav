use super::*;

async fn call(
    transfers: &Transfers,
    ticket: &Ticket,
    method: Method,
    suffix: &str,
    name: Option<&str>,
    text: impl Into<Body>,
) -> Response {
    let mut request = Request::builder()
        .method(method)
        .uri(format!("{}{suffix}", ticket.path));
    if let Some(name) = name {
        request = request
            .header("x-transfer-name", name)
            .header(header::CONTENT_LENGTH, 4);
    }
    transfers
        .respond(
            request.body(text.into()).unwrap(),
            &crate::server::Log::default(),
        )
        .await
        .unwrap()
}

#[test]
fn paired_notes_update_live_and_accept_clipboard_without_switching_type() -> Result<()> {
    tokio::runtime::Runtime::new()?.block_on(async {
        let transfer = Transfers::default();
        let inbound = transfer.issue(None, Language::Vietnamese)?;
        let outbound = transfer.offer(&[], Language::English)?;
        assert!(!transfer.snapshot(&inbound).unwrap().paired);
        assert_eq!(
            call(&transfer, &inbound, Method::GET, "/state", None, "")
                .await
                .status(),
            StatusCode::OK
        );
        assert!(transfer.snapshot(&inbound).unwrap().paired);
        assert_eq!(
            call(&transfer, &inbound, Method::PUT, "/kind", None, "note")
                .await
                .status(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            call(
                &transfer,
                &inbound,
                Method::PUT,
                "/note",
                None,
                "Ghi chú từ điện thoại"
            )
            .await
            .status(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            transfer.snapshot(&inbound).unwrap().text.as_deref(),
            Some("Ghi chú từ điện thoại")
        );
        let result = call(&transfer, &inbound, Method::PUT, "/note", None, "").await;
        assert_eq!(result.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            transfer.snapshot(&inbound).unwrap().text.as_deref(),
            Some("")
        );
        assert_eq!(
            call(
                &transfer,
                &inbound,
                Method::PUT,
                "/clipboard",
                None,
                "nội dung đã chép"
            )
            .await
            .status(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(transfer.snapshot(&inbound).unwrap().clipboard_revision, 1);
        assert_eq!(
            call(
                &transfer,
                &inbound,
                Method::PUT,
                "/clipboard",
                None,
                "nội dung đã chép"
            )
            .await
            .status(),
            StatusCode::NO_CONTENT
        );
        let copied = transfer.snapshot(&inbound).unwrap();
        assert_eq!(copied.clipboard_revision, 2);
        assert_eq!(copied.text.as_deref(), Some("nội dung đã chép"));
        assert_eq!(copied.clipboard.as_deref(), Some("nội dung đã chép"));
        let hidden = call(&transfer, &inbound, Method::GET, "/state", None, "").await;
        let hidden: serde_json::Value =
            serde_json::from_slice(&to_bytes(hidden.into_body(), 1024).await?)?;
        assert!(hidden["text"].is_null() && hidden["clipboard"].is_null());
        assert!(transfer.snapshot(&outbound).unwrap().text.is_none());
        transfer.set_kind(&outbound, Kind::Note);
        transfer.send_text(&outbound, false, "Ghi chú từ PC".into())?;
        let result = call(&transfer, &outbound, Method::GET, "/state", None, "").await;
        let data: serde_json::Value =
            serde_json::from_slice(&to_bytes(result.into_body(), 1024).await?)?;
        assert_eq!(data["text"], "Ghi chú từ PC");
        assert!(!data["upload"].as_bool().unwrap());
        transfer.revoke();
        assert!(transfer.snapshot(&inbound).is_none());
        Ok(())
    })
}

#[test]
fn transfers_a_folder_with_subdirectories_and_package_download() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (notify, received) = mpsc::channel();
    let transfer = Transfers::new(Some(notify));
    let ticket = transfer.issue(Some(root.path()), Language::Vietnamese)?;
    transfer.set_kind(&ticket, Kind::Folder);
    tokio::runtime::Runtime::new()?.block_on(async {
        let response = call(&transfer, &ticket, Method::POST, "/folder", None, "album").await;
        assert_eq!(response.status(), StatusCode::OK);
        let id = to_bytes(response.into_body(), 64).await?;
        let suffix = format!("/folder/{}", std::str::from_utf8(&id)?);
        let response = call(
            &transfer,
            &ticket,
            Method::PUT,
            &suffix,
            Some("nested%2F..%2Fmalformed"),
            "test",
        )
        .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let response = call(
            &transfer,
            &ticket,
            Method::PUT,
            &suffix,
            Some("nested%2Ftrack.txt"),
            "test",
        )
        .await;
        assert_eq!(response.status(), StatusCode::CREATED);
        assert!(!root.path().join("album").exists());
        let response = call(&transfer, &ticket, Method::POST, &suffix, None, "").await;
        assert_eq!(response.status(), StatusCode::CREATED);
        let directory = received.try_recv()?;
        assert_eq!(fs::read(directory.join("nested/track.txt"))?, b"test");

        let outgoing = transfer.offer(&[], Language::English)?;
        transfer.set_kind(&outgoing, Kind::Folder);
        transfer.set_folder(&outgoing, &directory)?;
        let response = call(&transfer, &outgoing, Method::GET, "/folder/0", None, "").await;
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), 4096).await?;
        let mut archive = zip::ZipArchive::new(io::Cursor::new(bytes))?;
        let mut contents = String::new();
        io::Read::read_to_string(
            &mut archive.by_name("album/nested/track.txt")?,
            &mut contents,
        )?;
        assert_eq!(contents, "test");
        Ok(())
    })
}
