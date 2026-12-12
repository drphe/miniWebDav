#![cfg_attr(windows, windows_subsystem = "windows")]

mod cloudflare;
mod config;
mod library;
mod screen;
mod secret;
mod server;
mod transfer;
#[cfg(windows)]
mod tray;
mod ui;

use anyhow::{Context, Result, ensure};
use std::{env, fs};
use tokio::runtime::Runtime;

const APP_NAME: &str = "TranferIt";

fn main() {
    if let Err(error) = run() {
        if cfg!(windows) {
            rfd::MessageDialog::new()
                .set_title(APP_NAME)
                .set_description(format!("{error:#}"))
                .set_level(rfd::MessageLevel::Error)
                .show();
        } else {
            eprintln!("{error:#}");
        }
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let Some(mode) = args.next() else {
        return launch_desktop(false);
    };
    if mode == "--tray" && cfg!(windows) {
        ensure!(args.next().is_none(), "--tray không nhận tham số");
        return launch_desktop(true);
    }
    ensure!(
        mode == "--serve",
        "Cách dùng: tranferit [--serve <config.json>]"
    );
    let path = args.next().context("Thiếu đường dẫn cấu hình JSON")?;
    ensure!(args.next().is_none(), "Chỉ cần một đường dẫn cấu hình");
    let config = serde_json::from_slice(&fs::read(path)?)?;
    let runtime = Runtime::new()?;
    let server = server::Server::start(
        &config,
        &runtime,
        server::Log::default(),
        None,
        library::index::Catalog::local(),
    )?;
    server.finished.recv()?
}

fn launch_desktop(in_tray: bool) -> Result<()> {
    let directory = config::data_dir()?;
    fs::create_dir_all(&directory)?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("desktop.lock"))?;
    let running = match lock.try_lock() {
        Ok(()) => false,
        Err(fs::TryLockError::WouldBlock) => true,
        Err(fs::TryLockError::Error(error)) => return Err(error.into()),
    };
    #[cfg(windows)]
    let running = running || tray::is_running();
    if running {
        let lang = config::Config::load()
            .map(|config| config.language)
            .unwrap_or_default();
        let message = if cfg!(windows) {
            lang.text(
                "TranferIt đang chạy. Hãy mở cửa sổ từ biểu tượng TranferIt trong khay hệ thống.",
                "TranferIt is already running. Open it from the TranferIt icon in the system tray.",
            )
        } else {
            lang.text("TranferIt đang chạy.", "TranferIt is already running.")
        };
        anyhow::bail!("{message}");
    }
    ui::launch(Runtime::new()?, in_tray)
}
