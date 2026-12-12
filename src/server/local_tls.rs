mod authority;
pub(super) mod setup;

use anyhow::Result;
use authority::SavedAuthority;
use rcgen::{CertificateParams, KeyPair};
use rustls::{
    RootCertStore,
    client::{WebPkiServerVerifier, danger::ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use setup::PublicAuthority;
use std::{
    fs,
    io::Write,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::Arc,
};
use time::{Duration, OffsetDateTime};

pub(super) fn issue(
    ips: &[Ipv4Addr],
    hostname: Option<&str>,
) -> Result<(Vec<u8>, Vec<u8>, PublicAuthority)> {
    let mut names = vec![
        "localhost".to_owned(),
        "127.0.0.1".to_owned(),
        "::1".to_owned(),
    ];
    names.extend(ips.iter().map(Ipv4Addr::to_string));
    if let Some(hostname) = hostname {
        names.push(hostname.to_owned());
    }
    let cache = crate::config::data_dir()?.join("local-https");
    let authority = SavedAuthority::load_or_create(&cache)?;
    let (cert, key) = verified_identity(&authority, names)?;
    Ok((cert, key, PublicAuthority::new(authority.certificate)))
}

fn verified_identity(authority: &SavedAuthority, names: Vec<String>) -> Result<(Vec<u8>, Vec<u8>)> {
    let (cert, key) = authority.issue(names)?;
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from(authority.certificate.as_slice()))?;
    let verifier = WebPkiServerVerifier::builder_with_provider(
        Arc::new(roots),
        Arc::new(rustls::crypto::ring::default_provider()),
    )
    .build()?;
    // Check that the certificate offered for installation can verify the active HTTPS identity.
    verifier.verify_server_cert(
        cert.der(),
        &[],
        &ServerName::try_from("localhost")?,
        &[],
        UnixTime::now(),
    )?;
    Ok((cert.pem().into_bytes(), key.serialize_pem().into_bytes()))
}

pub(crate) fn identity(
    cache: &Path,
    cache_key: &str,
    mut params: CertificateParams,
) -> Result<(PathBuf, PathBuf)> {
    let directory = cache.join(cache_key);
    let cert = directory.join("cert.pem");
    let key = directory.join("key.pem");
    if cert.is_file() && key.is_file() {
        return Ok((cert, key));
    }

    fs::create_dir_all(cache)?;
    let staging = tempfile::tempdir_in(cache)?;
    let now = OffsetDateTime::now_utc();
    params.not_before = now - Duration::days(1);
    params.not_after = now + Duration::days(365 * 50);
    let private_key = KeyPair::generate()?;
    let certificate = params.self_signed(&private_key)?;
    for (name, pem) in [
        ("cert.pem", certificate.pem()),
        ("key.pem", private_key.serialize_pem()),
    ] {
        let mut file = tempfile::NamedTempFile::new_in(staging.path())?;
        file.write_all(pem.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist(staging.path().join(name))?;
    }
    // Remove a prior incomplete pair and publish both PEM files in one rename.
    match fs::remove_dir(&directory) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) if error.kind() == std::io::ErrorKind::DirectoryNotEmpty => {
            if cert.is_file() && key.is_file() {
                return Ok((cert, key));
            }
            return Err(error.into());
        }
        Err(error) => return Err(error.into()),
    }
    if let Err(error) = fs::rename(staging.path(), &directory) {
        if !(cert.is_file() && key.is_file()) {
            return Err(error.into());
        }
    }
    Ok((cert, key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, routing::get};
    use axum_server::tls_rustls::RustlsConfig;
    use sha2::Digest;
    use std::{
        net::{Ipv4Addr, TcpListener},
        time::Duration,
    };
    use tokio::runtime::Runtime;

    #[test]
    fn setup_download_matches_the_stable_ca_and_verifies_the_local_tls_endpoint() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let initial = SavedAuthority::load_or_create(directory.path())?;
        let restored = SavedAuthority::load_or_create(directory.path())?;
        assert_eq!(initial.certificate, restored.certificate);
        let (certificate, key) = verified_identity(
            &restored,
            vec![
                "localhost".into(),
                "127.0.0.1".into(),
                "new-name.local".into(),
            ],
        )?;
        let _ = rustls::crypto::ring::default_provider().install_default();
        let runtime = Runtime::new()?;
        let setup = setup::Listener::start(
            Ipv4Addr::LOCALHOST,
            0,
            PublicAuthority::new(initial.certificate.clone()),
            &runtime,
        )?;
        let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        socket.set_nonblocking(true)?;
        let address = socket.local_addr()?;
        runtime.block_on(async {
            let tls = RustlsConfig::from_pem(certificate, key).await?;
            let router = Router::new().route("/", get(|| async { "TLS fixture" }));
            tokio::spawn(
                axum_server::from_tcp_rustls(socket, tls)?.serve(router.into_make_service()),
            );
            let plain = reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .build()?;
            let base = format!("http://{}", setup.addr);
            let page = plain
                .get(format!("{base}/"))
                .send()
                .await?
                .error_for_status()?
                .text()
                .await?;
            assert!(page.contains(&format!("{:X}", sha2::Sha256::digest(&initial.certificate))));
            assert_eq!(
                plain
                    .get(format!("{base}/documents/"))
                    .send()
                    .await?
                    .status(),
                404
            );
            let download = plain
                .get(format!("{base}{}", setup::CERT))
                .send()
                .await?
                .error_for_status()?
                .bytes()
                .await?;
            assert_eq!(download.as_ref(), initial.certificate);
            assert!(
                plain
                    .get(format!("https://{address}/"))
                    .send()
                    .await
                    .is_err()
            );
            let trusted = reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .add_root_certificate(reqwest::Certificate::from_der(&download)?)
                .resolve("new-name.local", address)
                .build()?;
            for host in ["127.0.0.1", "new-name.local"] {
                let url = format!("https://{host}:{}/", address.port());
                assert_eq!(
                    trusted
                        .get(url)
                        .send()
                        .await?
                        .error_for_status()?
                        .text()
                        .await?,
                    "TLS fixture"
                );
            }
            Ok(())
        })
    }
}
