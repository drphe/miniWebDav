use anyhow::Result;
use axum::{
    Router,
    body::Bytes,
    extract::State,
    http::header,
    response::{IntoResponse, Response},
    routing::get,
};
use axum_server::Handle;
use sha2::{Digest, Sha256};
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use tokio::runtime::Runtime;

pub(crate) const PAGE: &str = "/.tranferit-trust/";
pub(in crate::server) const CERT: &str = "/.tranferit-trust/TranferIt-Local-CA.cer";

#[derive(Clone)]
pub(in crate::server) struct PublicAuthority {
    der: Bytes,
    fingerprint: String,
}

impl PublicAuthority {
    pub(in crate::server) fn new(der: Vec<u8>) -> Self {
        Self {
            fingerprint: format!("{:X}", Sha256::digest(&der)),
            der: Bytes::from(der),
        }
    }

    pub(in crate::server) fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    pub(in crate::server) fn page(&self) -> Response {
        let fingerprint = &self.fingerprint;
        (
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (header::CACHE_CONTROL, "no-store"),
                (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            format!(
                r#"<!doctype html><html lang="vi"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1"><title>Tin cậy HTTPS · TranferIt</title>
<style>
:root{{color-scheme:light dark;font:16px/1.5 system-ui,sans-serif}}
body{{margin:0;background:Canvas;color:CanvasText}}
main{{box-sizing:border-box;max-width:660px;margin:36px auto;padding:26px}}
h1{{font-size:1.65rem;margin:0 0 12px}}
p{{margin:0 0 16px}}
a{{display:inline-block;padding:9px 14px;background:#0d6862;color:white;border-radius:6px;font-weight:700;text-decoration:none}}
code{{word-break:break-all;font-size:.9em}}
.fingerprint{{border:1px solid GrayText;border-radius:6px;padding:12px;margin:18px 0}}
.fingerprint code{{display:block;user-select:all;margin-top:5px}}
details{{margin-top:16px}}
summary{{cursor:pointer;font-weight:700}}
</style></head><body><main>
<h1>Tin cậy HTTPS cho TranferIt</h1>
<p>Tải chứng chỉ CA để thiết bị này xác minh máy chủ TranferIt trong mạng nội bộ.</p>
<a href="{CERT}" download>Tải chứng chỉ (.cer)</a>
<div class="fingerprint">SHA-256<code>{fingerprint}</code></div>
<p>Trước khi cài, đối chiếu mã SHA-256 của tệp vừa tải với mã trong tab <strong>Kết nối</strong> trên máy chủ TranferIt.</p>
<details open><summary>Windows</summary>
<ol><li>Tính mã của tệp bằng PowerShell với <code>Get-FileHash -Algorithm SHA256</code> và đường dẫn tệp.</li>
<li>Mở tệp <strong>TranferIt-Local-CA.cer</strong> rồi chọn <strong>Cài đặt chứng chỉ</strong>.</li>
<li>Chọn <strong>Người dùng hiện tại</strong> và kho <strong>Trusted Root Certification Authorities</strong>. Xác nhận rồi mở lại địa chỉ HTTPS nội bộ.</li></ol>
</details>
<details><summary>iPhone và iPad</summary>
<ol><li>Xác minh tệp rồi mở chứng chỉ để tải cấu hình. Cài cấu hình trong <strong>Cài đặt</strong>.</li>
<li>Vào <strong>Cài đặt chung → Giới thiệu → Cài đặt tin cậy chứng nhận</strong> và bật tin cậy cho CA TranferIt vừa cài.</li></ol>
</details></main></body></html>"#
            ),
        ).into_response()
    }

    pub(in crate::server) fn download(&self) -> Response {
        (
            [
                (header::CONTENT_TYPE, "application/x-x509-ca-cert"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=TranferIt-Local-CA.cer",
                ),
                (header::CACHE_CONTROL, "no-store"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            self.der.clone(),
        )
            .into_response()
    }

    #[cfg(windows)]
    pub(in crate::server) fn trust_on_windows(&self) -> Result<()> {
        use std::{io, ptr};
        use windows_sys::Win32::Security::Cryptography::{
            CERT_STORE_ADD_USE_EXISTING, CERT_STORE_PROV_SYSTEM_W, CERT_SYSTEM_STORE_CURRENT_USER,
            CertAddEncodedCertificateToStore, CertCloseStore, CertOpenStore, X509_ASN_ENCODING,
        };

        let root = [b'R' as u16, b'o' as u16, b'o' as u16, b't' as u16, 0];
        let len = u32::try_from(self.der.len())?;
        // The configured CA is added only to the interactive user's store.
        unsafe {
            let store = CertOpenStore(
                CERT_STORE_PROV_SYSTEM_W,
                0,
                0,
                CERT_SYSTEM_STORE_CURRENT_USER,
                root.as_ptr().cast(),
            );
            if store.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            let ok = CertAddEncodedCertificateToStore(
                store,
                X509_ASN_ENCODING,
                self.der.as_ptr(),
                len,
                CERT_STORE_ADD_USE_EXISTING,
                ptr::null_mut(),
            );
            let outcome = if ok != 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error().into())
            };
            CertCloseStore(store, 0);
            outcome
        }
    }
}

async fn page(State(authority): State<PublicAuthority>) -> Response {
    authority.page()
}

async fn download(State(authority): State<PublicAuthority>) -> Response {
    authority.download()
}

pub(in crate::server) struct Listener {
    pub(in crate::server) addr: SocketAddr,
    handle: Handle<SocketAddr>,
}

impl Listener {
    pub(in crate::server) fn start(
        ip: Ipv4Addr,
        preferred_port: u16,
        authority: PublicAuthority,
        runtime: &Runtime,
    ) -> Result<Self> {
        let socket =
            TcpListener::bind((ip, preferred_port)).or_else(|_| TcpListener::bind((ip, 0)))?;
        let addr = socket.local_addr()?;
        socket.set_nonblocking(true)?;
        let handle = Handle::new();
        let router = Router::new()
            .route("/", get(page))
            .route(PAGE, get(page))
            .route(CERT, get(download))
            .with_state(authority);
        let server = {
            let _entered = runtime.enter();
            axum_server::from_tcp(socket)?
                .acceptor(axum_server::accept::NoDelayAcceptor)
                .handle(handle.clone())
        };
        runtime.spawn(server.serve(router.into_make_service()));
        Ok(Self { addr, handle })
    }

    pub(in crate::server) fn stop(&self) {
        self.handle.shutdown();
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop();
    }
}
