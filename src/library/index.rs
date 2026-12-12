use super::{Entry, MAX_MATCHES, normalize};
use crate::config::{Share, ShareKind};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, BufReader, BufWriter, Write},
    path::{Component, Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    thread,
};

const FORMAT: u32 = 1;

#[derive(Clone, Default)]
pub(crate) struct Catalog(Arc<Registry>);

#[derive(Default)]
struct Registry {
    directory: Option<PathBuf>,
    indexes: Mutex<BTreeMap<PathBuf, Arc<Index>>>,
    disk: Arc<Mutex<()>>,
}

impl Drop for Registry {
    fn drop(&mut self) {
        for index in self.indexes.get_mut().unwrap().values() {
            index.cancel();
        }
    }
}

impl Catalog {
    pub(crate) fn local() -> Self {
        Self::with_directory(
            crate::config::data_dir()
                .ok()
                .map(|dir| dir.join("document-index")),
        )
    }

    fn with_directory(directory: Option<PathBuf>) -> Self {
        Self(Arc::new(Registry {
            directory,
            indexes: Mutex::default(),
            disk: Arc::default(),
        }))
    }

    pub(crate) fn sync(&self, shares: &[Share]) {
        let paths: BTreeSet<_> = shares
            .iter()
            .filter(|share| share.kind == ShareKind::Document)
            .map(|share| share.path.as_path())
            .collect();
        self.0.indexes.lock().unwrap().retain(|path, index| {
            if paths.contains(path.as_path()) {
                true
            } else {
                index.cancel();
                false
            }
        });
        for path in paths {
            self.ensure(path);
        }
    }

    pub(crate) fn ensure(&self, path: &Path) -> Arc<Index> {
        self.0
            .indexes
            .lock()
            .unwrap()
            .entry(path.to_path_buf())
            .or_insert_with(|| {
                let cache = self.0.directory.as_ref().map(|directory| {
                    let digest = Sha256::digest(path.as_os_str().as_encoded_bytes());
                    directory.join(format!("{digest:x}.json"))
                });
                let index = Arc::new(Index {
                    path: path.to_path_buf(),
                    cache,
                    disk: self.0.disk.clone(),
                    state: Mutex::default(),
                    resume: Condvar::new(),
                });
                index.start(true);
                index
            })
            .clone()
    }

    pub(crate) fn get(&self, path: &Path) -> Option<Arc<Index>> {
        self.0.indexes.lock().unwrap().get(path).cloned()
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Counts {
    pub(crate) files: usize,
    pub(crate) folders: usize,
}

impl Counts {
    pub(super) fn add(&mut self, folder: bool) {
        self.folders += usize::from(folder);
        self.files += usize::from(!folder);
    }
}

#[derive(Clone, Default)]
pub(crate) enum Progress {
    #[default]
    Idle,
    Working {
        count: Counts,
        paused: bool,
    },
    Ready {
        count: Counts,
        cache_failed: bool,
    },
    Failed(String),
}

#[derive(Default)]
struct State {
    progress: Progress,
    snapshot: Option<Arc<Snapshot>>,
    cancelled: bool,
}

pub(crate) struct Index {
    path: PathBuf,
    cache: Option<PathBuf>,
    disk: Arc<Mutex<()>>,
    state: Mutex<State>,
    resume: Condvar,
}

impl Index {
    pub(crate) fn progress(&self) -> (Progress, bool) {
        let state = self.state.lock().unwrap();
        (state.progress.clone(), state.snapshot.is_some())
    }

    pub(super) fn lookup(&self, base: &Path) -> (Option<Arc<Snapshot>>, Progress) {
        let state = self.state.lock().unwrap();
        (
            state
                .snapshot
                .as_ref()
                .filter(|data| !state.cancelled && data.root == base)
                .cloned(),
            state.progress.clone(),
        )
    }

    pub(crate) fn refresh(self: &Arc<Self>) {
        self.start(false);
    }

    pub(crate) fn set_paused(&self, paused: bool) {
        if let Progress::Working { paused: value, .. } = &mut self.state.lock().unwrap().progress {
            *value = paused;
            self.resume.notify_all();
        }
    }

    fn cancel(&self) {
        self.state.lock().unwrap().cancelled = true;
        self.resume.notify_all();
    }

    fn start(self: &Arc<Self>, reuse: bool) {
        {
            let mut state = self.state.lock().unwrap();
            if state.cancelled || matches!(state.progress, Progress::Working { .. }) {
                return;
            }
            state.progress = Progress::Working {
                count: Counts::default(),
                paused: false,
            };
        }
        let index = self.clone();
        if let Err(error) = thread::Builder::new()
            .name("document-index".into())
            .spawn(move || {
                if let Err(error) = index.run(reuse) {
                    let mut state = index.state.lock().unwrap();
                    if !state.cancelled {
                        state.progress = Progress::Failed(error.to_string());
                    }
                }
            })
        {
            self.state.lock().unwrap().progress = Progress::Failed(error.to_string());
        }
    }

    fn checkpoint(&self) -> io::Result<()> {
        let mut state = self.state.lock().unwrap();
        while !state.cancelled && matches!(state.progress, Progress::Working { paused: true, .. }) {
            state = self.resume.wait(state).unwrap();
        }
        if state.cancelled {
            Err(io::ErrorKind::Interrupted.into())
        } else {
            Ok(())
        }
    }

    fn run(&self, reuse: bool) -> io::Result<()> {
        self.checkpoint()?;
        let root = fs::canonicalize(&self.path)?;
        if !root.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        if reuse && let Some(cache) = &self.cache {
            let cached = {
                let _disk = self.disk.lock().unwrap();
                Snapshot::load(cache, &root)
            };
            if let Ok(snapshot) = cached {
                return self.publish(snapshot, false);
            }
        }

        let mut directories = vec![fs::read_dir(&root)?];
        let mut snapshot = Snapshot::new(root);
        let mut count = Counts::default();
        while !directories.is_empty() {
            self.checkpoint()?;
            {
                let _disk = self.disk.lock().unwrap();
                for _ in 0..128 {
                    let Some(directory) = directories.last_mut() else {
                        break;
                    };
                    let Some(item) = directory.next() else {
                        directories.pop();
                        continue;
                    };
                    let Ok(item) = item else { continue };
                    let path = item.path();
                    let Some(entry) = Entry::read(&path, &snapshot.root) else {
                        continue;
                    };
                    if entry.folder
                        && let Ok(child) = fs::read_dir(&path)
                    {
                        directories.push(child);
                    }
                    count.add(entry.folder);
                    snapshot.entries.push(IndexedEntry {
                        normalized: normalize(&entry.name),
                        entry,
                    });
                }
            }
            if let Progress::Working {
                count: progress, ..
            } = &mut self.state.lock().unwrap().progress
            {
                *progress = count;
            }
        }
        snapshot.prepare();
        self.checkpoint()?;
        let cache_failed = self
            .cache
            .as_ref()
            .is_some_and(|path| self.save(path, &snapshot).is_err());
        self.publish(snapshot, cache_failed)
    }

    fn save(&self, path: &Path, snapshot: &Snapshot) -> io::Result<()> {
        let directory = path.parent().unwrap();
        let _disk = self.disk.lock().unwrap();
        fs::create_dir_all(directory)?;
        let mut staging = tempfile::NamedTempFile::new_in(directory)?;
        {
            let mut writer = BufWriter::new(staging.as_file_mut());
            serde_json::to_writer(&mut writer, snapshot)?;
            writer.flush()?;
        }
        staging.as_file().sync_all()?;
        let state = self.state.lock().unwrap();
        if state.cancelled {
            return Err(io::ErrorKind::Interrupted.into());
        }
        staging.persist(path).map_err(|error| error.error)?;
        Ok(())
    }

    fn publish(&self, snapshot: Snapshot, cache_failed: bool) -> io::Result<()> {
        self.checkpoint()?;
        let mut state = self.state.lock().unwrap();
        if !state.cancelled {
            state.progress = Progress::Ready {
                count: snapshot.total,
                cache_failed,
            };
            state.snapshot = Some(Arc::new(snapshot));
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct IndexedEntry {
    normalized: String,
    entry: Entry,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Snapshot {
    version: u32,
    root: PathBuf,
    entries: Vec<IndexedEntry>,
    #[serde(skip)]
    folders: BTreeMap<PathBuf, Counts>,
    #[serde(skip)]
    total: Counts,
}

impl Snapshot {
    fn new(root: PathBuf) -> Self {
        Self {
            version: FORMAT,
            root,
            entries: Vec::new(),
            folders: BTreeMap::new(),
            total: Counts::default(),
        }
    }

    fn load(cache: &Path, root: &Path) -> io::Result<Self> {
        let mut snapshot: Self = serde_json::from_reader(BufReader::new(fs::File::open(cache)?))?;
        if snapshot.version != FORMAT
            || snapshot.root != root
            || snapshot.entries.iter().any(|item| {
                let path = &item.entry.path;
                path.file_name().is_none()
                    || path
                        .components()
                        .any(|part| !matches!(part, Component::Normal(_)))
            })
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        snapshot.prepare();
        Ok(snapshot)
    }

    fn prepare(&mut self) {
        self.entries
            .sort_unstable_by(|a, b| a.entry.path.cmp(&b.entry.path));
        for item in &self.entries {
            let entry = &item.entry;
            let parent = entry.path.parent().unwrap();
            self.folders
                .entry(parent.to_path_buf())
                .or_default()
                .add(entry.folder);
            self.total.add(entry.folder);
        }
    }

    pub(super) fn counts(&self, path: &Path) -> Counts {
        self.folders.get(path).copied().unwrap_or_default()
    }

    pub(super) fn search(&self, path: &Path, terms: &[&str]) -> (Vec<Entry>, bool) {
        let start = self
            .entries
            .partition_point(|item| item.entry.path.as_path() <= path);
        let mut matches: Vec<_> = self.entries[start..]
            .iter()
            .take_while(|item| item.entry.path.starts_with(path))
            .filter(|item| terms.iter().all(|term| item.normalized.contains(term)))
            .take(MAX_MATCHES + 1)
            .map(|item| item.entry.clone())
            .collect();
        let limited = matches.len() > MAX_MATCHES;
        matches.truncate(MAX_MATCHES);
        (matches, limited)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait_ready(index: &Index) -> io::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            match index.progress().0 {
                Progress::Ready {
                    cache_failed: false,
                    ..
                } => return Ok(()),
                Progress::Ready {
                    cache_failed: true, ..
                } => {
                    return Err(io::Error::other("Could not save the index"));
                }
                Progress::Failed(error) => return Err(io::Error::other(error)),
                _ if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                _ => return Err(io::Error::from(io::ErrorKind::TimedOut)),
            }
        }
    }

    #[test]
    fn saved_index_scopes_searches_and_refreshes_the_snapshot() -> io::Result<()> {
        let folder = tempfile::tempdir()?;
        let cache = tempfile::tempdir()?;
        let catalog = Catalog::with_directory(Some(cache.path().into()));
        let root = fs::canonicalize(folder.path())?;
        fs::create_dir_all(root.join("books").join("extra"))?;
        fs::create_dir(root.join("books-old"))?;
        fs::write(root.join("books").join("Đề cương.pdf"), b"file")?;
        fs::write(
            root.join("books").join("extra").join("De cuong 2.txt"),
            b"another",
        )?;
        fs::write(
            root.join("books-old").join("De cuong outside.txt"),
            b"other folder",
        )?;
        fs::write(root.join("books").join(".de cuong hidden"), b"hidden")?;
        let first = catalog.ensure(&root);
        wait_ready(&first)?;

        let snapshot = first.lookup(&root).0.unwrap();
        let scope = Path::new("books");
        let (found, limited) = snapshot.search(scope, &["de", "cuong"]);
        assert!(!limited);
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|entry| entry.path.starts_with(scope)));
        assert_eq!(snapshot.counts(scope).files, 1);
        assert_eq!(snapshot.counts(scope).folders, 1);
        assert_eq!(snapshot.search(Path::new(""), &["cuong"]).0.len(), 3);
        assert_eq!(
            found
                .iter()
                .find(|entry| entry.name.ends_with(".pdf"))
                .unwrap()
                .size,
            4
        );

        fs::write(root.join("books").join("De cuong moi.txt"), b"new file")?;
        let reopened_catalog = Catalog::with_directory(Some(cache.path().into()));
        let reopened = reopened_catalog.ensure(&root);
        wait_ready(&reopened)?;
        assert_eq!(
            reopened
                .lookup(&root)
                .0
                .unwrap()
                .search(scope, &["cuong"])
                .0
                .len(),
            2
        );
        reopened.refresh();
        wait_ready(&reopened)?;
        assert_eq!(
            reopened
                .lookup(&root)
                .0
                .unwrap()
                .search(scope, &["cuong"])
                .0
                .len(),
            3
        );
        Ok(())
    }

    #[test]
    fn paused_index_keeps_its_job_until_resumed() -> io::Result<()> {
        let folder = tempfile::tempdir()?;
        let catalog = Catalog::default();
        let disk = catalog.0.disk.lock().unwrap();
        fs::write(folder.path().join("fixture.txt"), b"contents")?;
        let index = catalog.ensure(folder.path());
        index.set_paused(true);
        drop(disk);
        let root = fs::canonicalize(folder.path())?;
        assert!(matches!(
            index.progress().0,
            Progress::Working { paused: true, .. }
        ));
        assert!(index.lookup(&root).0.is_none());
        index.set_paused(false);
        wait_ready(&index)?;
        assert_eq!(index.lookup(&root).0.unwrap().total.files, 1);
        Ok(())
    }
}
