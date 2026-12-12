use std::{collections::HashMap, path::PathBuf, sync::Mutex};

#[derive(Clone, Debug)]
pub(crate) struct SharedTarget {
    pub share_name: String,
    pub rel_path: PathBuf,
    pub is_dir: bool,
}

#[derive(Default)]
pub(crate) struct Store {
    inner: Mutex<StoreInner>,
}

#[derive(Default)]
struct StoreInner {
    by_token: HashMap<String, SharedTarget>,
    by_target: HashMap<(String, PathBuf, bool), String>,
}

impl Store {
    pub fn get_or_create(
        &self,
        share_name: String,
        rel_path: PathBuf,
        is_dir: bool,
    ) -> Result<String, ()> {
        let mut guard = self.inner.lock().unwrap();
        let key = (share_name.clone(), rel_path.clone(), is_dir);
        if let Some(existing) = guard.by_target.get(&key) {
            return Ok(existing.clone());
        }
        for _ in 0..8 {
            let token = generate_token()?;
            if !guard.by_token.contains_key(&token) {
                guard.by_target.insert(key, token.clone());
                guard.by_token.insert(
                    token.clone(),
                    SharedTarget {
                        share_name,
                        rel_path,
                        is_dir,
                    },
                );
                return Ok(token);
            }
        }
        Err(())
    }

    pub fn lookup(&self, token: &str) -> Option<SharedTarget> {
        self.inner.lock().unwrap().by_token.get(token).cloned()
    }
}

fn generate_token() -> Result<String, ()> {
    const ALPHABET: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut bytes = [0u8; 12];
    getrandom::fill(&mut bytes).map_err(|_| ())?;
    Ok(bytes
        .into_iter()
        .map(|byte| ALPHABET[(byte as usize) % ALPHABET.len()] as char)
        .collect())
}
