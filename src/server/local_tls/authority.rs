use anyhow::{Context, Result};
use rcgen::{
    BasicConstraints, Certificate, CertificateParams, DnType, ExtendedKeyUsagePurpose,
    GeneralSubtree, IsCa, Issuer, KeyPair, KeyUsagePurpose, NameConstraints, PublicKeyData,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, io, path::Path};
use time::{Duration, OffsetDateTime};

#[derive(Serialize, Deserialize)]
pub(super) struct SavedAuthority {
    pub(super) certificate: Vec<u8>,
    protected_key: Vec<u8>,
}

impl SavedAuthority {
    pub(super) fn load_or_create(directory: &Path) -> Result<Self> {
        let path = directory.join("authority-v1.json");
        match fs::read(&path) {
            Ok(data) => return Ok(serde_json::from_slice(&data)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        let key = KeyPair::generate()?;
        let certificate = params(&key).self_signed(&key)?.der().to_vec();
        let protected_key = crate::secret::protect(&mut key.serialize_der(), true)?;
        let authority = Self {
            certificate,
            protected_key,
        };
        fs::create_dir_all(directory)?;
        let mut staging = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer(&mut staging, &authority)?;
        staging.as_file().sync_all()?;
        match staging.persist_noclobber(&path) {
            Ok(_) => Ok(authority),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                Ok(serde_json::from_slice(&fs::read(path)?)?)
            }
            Err(error) => Err(error.error.into()),
        }
    }

    pub(super) fn issue(&self, names: Vec<String>) -> Result<(Certificate, KeyPair)> {
        let mut key_der = crate::secret::protect(&mut self.protected_key.clone(), false)?;
        let authority_key = KeyPair::try_from(key_der.as_slice());
        key_der.fill(0);
        let authority_key = authority_key.context("Invalid local CA key")?;
        let issuer = Issuer::new(params(&authority_key), authority_key);
        let mut leaf = CertificateParams::new(names)?;
        leaf.distinguished_name
            .push(DnType::CommonName, "TranferIt LAN");
        let now = OffsetDateTime::now_utc();
        leaf.not_before = now - Duration::days(1);
        leaf.not_after = now + Duration::days(365);
        leaf.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        let key = KeyPair::generate()?;
        let cert = leaf.signed_by(&key, &issuer)?;
        Ok((cert, key))
    }
}

fn params(key: &KeyPair) -> CertificateParams {
    let mut params = CertificateParams::default();
    let digest = format!("{:X}", Sha256::digest(key.der_bytes()));
    params.distinguished_name.push(
        DnType::CommonName,
        format!("TranferIt Local HTTPS {}", &digest[..12]),
    );
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    params.name_constraints = Some(NameConstraints {
        permitted_subtrees: vec![
            GeneralSubtree::DnsName(".local".into()),
            GeneralSubtree::DnsName("localhost".into()),
        ],
        excluded_subtrees: Vec::new(),
    });
    let now = OffsetDateTime::now_utc();
    params.not_before = now - Duration::days(1);
    params.not_after = now + Duration::days(365 * 50);
    params
}
