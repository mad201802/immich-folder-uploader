//! Read-only walk over the chosen folders.

use crate::msg::Msg;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use walkdir::WalkDir;

#[derive(Clone, Debug)]
pub struct MediaFile {
    pub path: PathBuf,
    pub size: u64,
    pub mtime: SystemTime,
    pub sidecar: Option<PathBuf>,
}

#[derive(Debug)]
pub struct Folder {
    pub path: PathBuf,
    /// Joined, these make the proposed album name.
    pub parts: Vec<String>,
    pub files: Vec<MediaFile>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Issue {
    pub path: String,
    pub reason: Msg,
}

impl Issue {
    pub fn new(path: &Path, reason: impl Into<Msg>) -> Self {
        Self {
            path: path.display().to_string(),
            reason: reason.into(),
        }
    }
}

#[derive(Debug)]
pub struct Scan {
    pub roots: Vec<PathBuf>,
    pub folders: Vec<Folder>,
    pub unsupported: Vec<Issue>,
    pub unreadable: Vec<Issue>,
}

fn is_junk(name: &str) -> bool {
    let name = name.to_lowercase();
    name.starts_with("._")
        || matches!(
            name.as_str(),
            "$recycle.bin"
                | "recycler"
                | "recycled"
                | "system volume information"
                | "thumbs.db"
                | "desktop.ini"
                | ".ds_store"
        )
}

/// Lowercase extension including the dot, the format Immich uses.
fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_default()
}

/// Folder names below the chosen folder. Its own name counts only for files directly
/// in it, or to tell several chosen folders apart.
fn name_parts(root: &Path, folder: &Path, several: bool) -> Vec<String> {
    let below = folder
        .strip_prefix(root)
        .unwrap_or(folder)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().trim().to_string());
    let mut parts: Vec<_> = below.collect();
    if !parts.is_empty() && !several {
        return parts;
    }
    // A drive root such as E:\ has no name of its own.
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Photos".into());
    parts.insert(0, name);
    parts
}

const PREVIEWS: usize = 3;
const PREVIEW_BYTES: u64 = 20 << 20;

impl Folder {
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// A few images spread over the folder, in formats every webview can show.
    pub fn previews(&self) -> Vec<&Path> {
        let shown = [".jpg", ".jpeg", ".png", ".webp", ".gif", ".bmp"];
        let images: Vec<_> = self
            .files
            .iter()
            .filter(|f| f.size <= PREVIEW_BYTES && shown.contains(&extension(&f.path).as_str()))
            .collect();
        let count = images.len().min(PREVIEWS);
        (0..count)
            .map(|i| images[i * images.len() / count].path.as_path())
            .collect()
    }
}

/// Drops folders that lie in another chosen one, or their files would be listed twice.
fn outermost(mut roots: Vec<PathBuf>) -> Vec<PathBuf> {
    roots.sort();
    let mut kept: Vec<PathBuf> = Vec::new();
    for root in roots {
        if !kept.iter().any(|k| root.starts_with(k)) {
            kept.push(root);
        }
    }
    kept
}

/// `media` holds the extensions the server accepts, e.g. ".jpg".
pub fn scan(roots: Vec<PathBuf>, media: &HashSet<String>) -> Result<Scan, Msg> {
    let roots = outermost(roots);
    for root in &roots {
        std::fs::read_dir(root)
            .map_err(|e| Msg::new("folder_unreadable", format!("{}: {e}", root.display())))?;
    }

    let mut by_folder: BTreeMap<PathBuf, Vec<MediaFile>> = BTreeMap::new();
    // Lowercase path -> real path, because old Windows disks mix .XMP and .xmp.
    let mut sidecars: HashMap<String, PathBuf> = HashMap::new();
    let mut unsupported = Vec::new();
    let mut unreadable = Vec::new();

    let walk = roots.iter().flat_map(|root| {
        WalkDir::new(root)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| e.depth() == 0 || !is_junk(&e.file_name().to_string_lossy()))
            .map(move |entry| (root, entry))
    });
    for (root, entry) in walk {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                unreadable.push(Issue::new(e.path().unwrap_or(root), "unreadable"));
                continue;
            }
        };
        let path = entry.path();
        if entry.file_type().is_dir() {
            continue;
        }
        if !entry.file_type().is_file() {
            unsupported.push(Issue::new(path, "link"));
            continue;
        }
        let ext = extension(path);
        if ext == ".xmp" {
            sidecars.insert(path.to_string_lossy().to_lowercase(), path.to_path_buf());
            continue;
        }
        if !media.contains(&ext) {
            unsupported.push(Issue::new(path, "unsupported"));
            continue;
        }
        let stat = entry
            .metadata()
            .map_err(|e| e.to_string())
            .and_then(|m| Ok((m.len(), m.modified().map_err(|e| e.to_string())?)));
        match stat {
            Ok((0, _)) => unreadable.push(Issue::new(path, "empty")),
            Ok((size, mtime)) => by_folder
                .entry(path.parent().unwrap_or(root).to_path_buf())
                .or_default()
                .push(MediaFile {
                    path: path.to_path_buf(),
                    size,
                    mtime,
                    sidecar: None,
                }),
            Err(_) => unreadable.push(Issue::new(path, "unreadable")),
        }
    }

    let mut used = HashSet::new();
    for file in by_folder.values_mut().flatten() {
        let full = format!("{}.xmp", file.path.to_string_lossy()).to_lowercase();
        let short = file
            .path
            .with_extension("xmp")
            .to_string_lossy()
            .to_lowercase();
        if let Some(key) = [full, short].into_iter().find(|k| sidecars.contains_key(k)) {
            file.sidecar = sidecars.get(&key).cloned();
            used.insert(key);
        }
    }
    for (key, path) in &sidecars {
        if !used.contains(key) {
            unsupported.push(Issue::new(path, "orphan_sidecar"));
        }
    }
    unsupported.sort_by(|a, b| a.path.cmp(&b.path));

    let folders = by_folder
        .into_iter()
        .map(|(path, files)| Folder {
            parts: roots
                .iter()
                .find(|root| path.starts_with(root))
                .map(|root| name_parts(root, &path, roots.len() > 1))
                .unwrap_or_default(),
            path,
            files,
        })
        .collect();
    Ok(Scan {
        roots,
        folders,
        unsupported,
        unreadable,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_names_and_sorts_out_files() {
        let root = std::env::temp_dir().join(format!("immich-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (path, content) in [
            ("oben.JPG", "a"),
            ("2003/Weihnachten/Müller.jpg", "b"),
            ("2003/Weihnachten/Müller.jpg.xmp", "x"),
            ("2003/Weihnachten/Müller.xmp", "y"),
            ("2003/Weihnachten/Thumbs.db", "junk"),
            ("2004/Weihnachten/film.avi", "c"),
            ("2004/Weihnachten/FILM.XMP", "z"),
            ("2004/kassette.dv", "d"),
            ("2004/leer.jpg", ""),
            ("$RECYCLE.BIN/weg.jpg", "e"),
            ("RECYCLER/S-1-5-21/weg.jpg", "f"),
        ] {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        let media = [".jpg", ".avi"].map(String::from).into();
        let result = scan(vec![root.clone()], &media).unwrap();
        let picked = ["2004", "2003", "2004/Weihnachten", "2003"].map(|p| root.join(p));
        let several = scan(picked.to_vec(), &media).unwrap();
        std::fs::remove_dir_all(&root).unwrap();

        let names: Vec<_> = result.folders.iter().map(|f| f.parts.join(" - ")).collect();
        let root_name = root.file_name().unwrap().to_string_lossy().to_string();
        assert_eq!(
            names,
            [
                root_name.as_str(),
                "2003 - Weihnachten",
                "2004 - Weihnachten"
            ]
        );

        assert_eq!(several.roots, [root.join("2003"), root.join("2004")]);
        let names: Vec<_> = several
            .folders
            .iter()
            .map(|f| f.parts.join(" - "))
            .collect();
        assert_eq!(names, ["2003 - Weihnachten", "2004 - Weihnachten"]);

        let sidecar = |i: usize| {
            let path = result.folders[i].files[0].sidecar.as_ref()?;
            Some(path.file_name()?.to_string_lossy().to_string())
        };
        assert_eq!(sidecar(0), None);
        assert_eq!(sidecar(1).unwrap(), "Müller.jpg.xmp");
        assert_eq!(sidecar(2).unwrap(), "FILM.XMP");

        let unsupported: Vec<_> = result.unsupported.iter().map(|i| &i.path).collect();
        assert_eq!(unsupported.len(), 2, "{unsupported:?}");
        assert!(unsupported[0].ends_with("Müller.xmp"));
        assert!(unsupported[1].ends_with("kassette.dv"));
        assert_eq!(result.unreadable.len(), 1);
    }
}
