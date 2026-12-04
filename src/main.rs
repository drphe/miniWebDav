mod catalog;
mod config;
mod metadata;
mod web;

use anyhow::{Context, Result};
use catalog::Catalog;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Notify, Semaphore};

pub struct State {
    catalog: Arc<Catalog>,
    settings: config::Config,
    templates: web::Templates,
    url: String,
    server_id: String,
    session: String,
    admin: Arc<Semaphore>,
    transfers: Arc<Semaphore>,
    uploads: Arc<Semaphore>,
    reads: Arc<Semaphore>,
    counts: Mutex<HashMap<String, u64>>,
    indexing: AtomicBool,
    stopping: AtomicBool,
    metadata_wake: Notify,
    scan_error: Mutex<Option<String>>,
}

impl State {
    fn index(self: &Arc<Self>) -> bool {
        if self.indexing.swap(true, Ordering::AcqRel) {
            return false;
        }
        let state = self.clone();
        tokio::spawn(async move {
            let worker = state.clone();
            let result =
                tokio::task::spawn_blocking(move || worker.catalog.scan(&worker.stopping)).await;
            let error = match result {
                Ok(Ok(())) => None,
                Ok(Err(error)) => Some(error.to_string()),
                Err(error) => Some(error.to_string()),
            };
            *state.scan_error.lock().expect("scan state poisoned") = error;
            state.indexing.store(false, Ordering::Release);
            state.metadata_wake.notify_one();
        });
        true
    }

    fn record_download(&self, id: String) {
        *self
            .counts
            .lock()
            .expect("download counts poisoned")
            .entry(id)
            .or_default() += 1;
    }

    async fn flush_counts(self: &Arc<Self>) {
        let counts = std::mem::take(&mut *self.counts.lock().expect("download counts poisoned"));
        if counts.is_empty() {
            return;
        }
        let worker = self.clone();
        let result = tokio::task::spawn_blocking(move || {
            let result = worker.catalog.flush_downloads(&counts);
            (counts, result)
        })
        .await;
        if let Ok((counts, Err(error))) = result {
            eprintln!("Lỗi ghi lượt tải: {error:#}");
            let mut pending = self.counts.lock().expect("download counts poisoned");
            for (id, count) in counts {
                *pending.entry(id).or_default() += count;
            }
        }
    }
}

fn open_browser(url: &str) {
    #[cfg(windows)]
    let result = std::process::Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
    #[cfg(not(windows))]
    let result = std::process::Command::new("xdg-open").arg(url).spawn();
    if let Err(error) = result {
        eprintln!("Không mở được trình duyệt: {error}");
    }
}

async fn run() -> Result<()> {
    let Some(installation) = config::load()? else {
        return Ok(());
    };
    let web_path: PathBuf = installation.web;
    let templates = web::Templates::load(&web_path)?;
    let cat = Catalog::open(installation.data, installation.config.libraries.clone())?;
    let listener = tokio::net::TcpListener::bind(installation.config.listen)
        .await
        .with_context(|| format!("Không mở được cổng HTTP {}", installation.config.listen))?;
    let local = listener.local_addr()?;
    let address = if local.ip().is_unspecified() {
        if local.is_ipv4() {
            std::net::SocketAddr::from(([127, 0, 0, 1], local.port()))
        } else {
            std::net::SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, local.port()))
        }
    } else {
        local
    };
    let url = format!("http://{address}");
    let state = Arc::new(State {
        catalog: Arc::new(cat),
        templates,
        url: url.clone(),
        server_id: config::hash_id(&url),
        session: format!(
            "{:032x}{:032x}",
            rand::random::<u128>(),
            rand::random::<u128>()
        ),
        settings: installation.config,
        admin: Arc::new(Semaphore::new(1)),
        reads: Arc::new(Semaphore::new(12)),
        uploads: Arc::new(Semaphore::new(2)),
        transfers: Arc::new(Semaphore::new(12)),
        counts: Mutex::default(),
        indexing: AtomicBool::new(false),
        stopping: AtomicBool::new(false),
        metadata_wake: Notify::new(),
        scan_error: Mutex::default(),
    });

    let metadata = state.clone();
    let metadata_task = tokio::spawn(async move {
        loop {
            metadata.metadata_wake.notified().await;
            if metadata.stopping.load(Ordering::Relaxed) {
                break;
            }
            let worker = metadata.clone();
            match tokio::task::spawn_blocking(move || {
                crate::metadata::run(&worker.catalog, &worker.stopping)
            })
            .await
            {
                Ok(Ok(())) => {}
                Ok(Err(error)) => eprintln!("Lỗi xử lý metadata: {error:#}"),
                Err(error) => eprintln!("Lỗi luồng metadata: {error}"),
            }
        }
    });
    let metrics = state.clone();
    let counts_task = tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        while !metrics.stopping.load(Ordering::Relaxed) {
            tick.tick().await;
            metrics.flush_counts().await;
        }
    });

    state.index();
    println!("EbookServer Rust {} — {url}", env!("CARGO_PKG_VERSION"));
    for lib in &state.catalog.libraries {
        println!("  {}  {}", lib.name, lib.path.display());
    }
    if local.ip().is_unspecified() {
        println!("LAN: http://<IP của máy tính>:{}", local.port());
    }
    println!("Nhấn Ctrl+C để dừng.");
    if state.settings.open_browser {
        open_browser(&url);
    }
    let signal = state.clone();
    let result = axum::serve(
        listener,
        web::router(state.clone(), &web_path)
            .into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        let _ = tokio::signal::ctrl_c().await;
        signal.stopping.store(true, Ordering::Release);
        signal.metadata_wake.notify_one();
    })
    .await;
    state.stopping.store(true, Ordering::Release);
    state.metadata_wake.notify_one();
    let _ = counts_task.await;
    state.flush_counts().await;
    let _ = metadata_task.await;
    result?;
    Ok(())
}

#[tokio::main]
async fn main() {
    if let Err(error) = run().await {
        eprintln!("EbookServer: {error:#}");
        if cfg!(windows) && std::env::args_os().len() == 1 {
            eprintln!("Nhấn Enter để thoát.");
            let _ = std::io::stdin().read_line(&mut String::new());
        }
        std::process::exit(1);
    }
}
