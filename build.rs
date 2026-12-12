use sha2::{Digest, Sha256};
use std::{fs::File, io::BufReader};

fn main() {
    println!("cargo:rustc-check-cfg=cfg(embedded_cloudflared)");
    println!("cargo:rerun-if-env-changed=TRANFERIT_CLOUDFLARED_GZIP");
    if let Some(helper) = std::env::var_os("TRANFERIT_CLOUDFLARED_GZIP") {
        let helper = std::fs::canonicalize(helper).expect("locate compressed cloudflared");
        let compressed = File::open(&helper).expect("open compressed cloudflared");
        let mut source = flate2::read::GzDecoder::new(BufReader::new(compressed));
        let mut digest = Sha256::new();
        std::io::copy(&mut source, &mut digest).expect("hash decompressed cloudflared");
        println!(
            "cargo:rustc-env=TRANFERIT_CLOUDFLARED_SHA256={:x}",
            digest.finalize()
        );
        println!("cargo:rerun-if-changed={}", helper.display());
        println!(
            "cargo:rustc-env=TRANFERIT_EMBEDDED_CLOUDFLARED={}",
            helper.display()
        );
        println!("cargo:rustc-cfg=embedded_cloudflared");
    }

    println!("cargo:rerun-if-changed=assets/tranferit.ico");
    println!("cargo:rerun-if-changed=tranferit.rc");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("tranferit.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embed Windows application icon");
    }
}
