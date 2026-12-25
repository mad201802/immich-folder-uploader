//! Local files in the app data folder. Nothing here is ever written to the source disk.

use crate::msg::Msg;
use crate::scan::MediaFile;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub address: String,
    /// "en", "de", or empty for the system language.
    pub language: String,
    /// Uploads at the same time, or 0 for the default.
    pub parallel: usize,
    /// Chosen together last time.
    pub last_folders: Vec<String>,
    /// Keyed by absolute folder path.
    pub folders: HashMap<String, FolderMemory>,
}

#[derive(Default, Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Album,
    /// Upload without album.
    None,
    Skip,
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderMemory {
    pub mode: Mode,
    pub name: String,
    /// Folders with the same group share one album. An equal name alone means nothing.
    pub group: String,
    /// The album in Immich, once it exists.
    pub album_id: Option<String>,
}

impl Settings {
    pub fn load(dir: &Path) -> Self {
        std::fs::read(dir.join("state.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> Result<(), Msg> {
        let write = || {
            std::fs::create_dir_all(dir)?;
            let temp = dir.join("state.json.tmp");
            std::fs::write(&temp, serde_json::to_vec_pretty(self)?)?;
            std::fs::rename(temp, dir.join("state.json"))
        };
        write().map_err(|e: std::io::Error| Msg::new("settings_not_saved", e))
    }
}

#[derive(Serialize, Deserialize)]
struct Line {
    path: String,
    size: u64,
    mtime: i128,
    sha1: String,
}

/// Append-only, so a crash costs at most the last line. Later lines win.
pub struct HashCache {
    file: PathBuf,
    known: HashMap<String, Line>,
}

fn mtime(file: &MediaFile) -> i128 {
    match file.mtime.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i128,
        Err(e) => -(e.duration().as_nanos() as i128),
    }
}

impl HashCache {
    pub fn load(dir: &Path) -> Self {
        let _ = std::fs::create_dir_all(dir);
        let file = dir.join("hashes.jsonl");
        let mut known = HashMap::new();
        if let Ok(f) = std::fs::File::open(&file) {
            for line in std::io::BufReader::new(f)
                .split(b'\n')
                .map_while(Result::ok)
            {
                if let Ok(line) = serde_json::from_slice::<Line>(&line) {
                    known.insert(line.path.clone(), line);
                }
            }
        }
        Self { file, known }
    }

    pub fn get(&self, file: &MediaFile) -> Option<String> {
        self.known
            .get(file.path.to_str()?)
            .filter(|l| l.size == file.size && l.mtime == mtime(file) && !l.sha1.is_empty())
            .map(|l| l.sha1.clone())
    }

    /// An empty hash means "forget". Losing the cache only costs time, so errors are ignored.
    pub fn put(&mut self, file: &MediaFile, sha1: &str) {
        // Two undecodable names could look the same, so those are never cached.
        let Some(path) = file.path.to_str() else {
            return;
        };
        let line = Line {
            path: path.to_string(),
            size: file.size,
            mtime: mtime(file),
            sha1: sha1.to_string(),
        };
        if let Ok(json) = serde_json::to_string(&line) {
            let _ = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.file)
                .and_then(|mut f| f.write_all(format!("{json}\n").as_bytes()));
        }
        self.known.insert(line.path.clone(), line);
    }
}
