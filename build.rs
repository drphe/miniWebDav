fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        for file in [
            "assets/ExtraIconFolder.rc",
            "assets/app.ico",
            "assets/restore.ico",
            "assets/refresh.ico",
            "assets/app.manifest",
        ] {
            println!("cargo:rerun-if-changed={file}");
        }
        embed_resource::compile("assets/ExtraIconFolder.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embed Windows icon and manifest");
    }
}
