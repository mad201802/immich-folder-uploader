//! Folder by folder: hash, check, upload, verify, add to album.

use crate::api::{Api, ApiError};
use crate::eta::{Phase, Rate, Sample};
use crate::msg::Msg;
use crate::scan::{Folder, Issue, MediaFile, Scan};
use crate::store::HashCache;
use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use serde::Serialize;
use sha1::{Digest, Sha1};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

/// Old hard disks slow down badly when many files are read at once.
pub const PARALLEL_UPLOADS: usize = 2;
pub const MAX_PARALLEL_UPLOADS: usize = 8;
const TRIES: u32 = 3;
/// Consecutive files refused by the server (disk full, quota) before giving up.
const MAX_REFUSED: u32 = 10;
/// Upper limit per step when the connection drops again and again.
const TRIES_WITH_OUTAGES: u32 = 10;
/// A batch ends at whichever limit comes first, so results show up early.
const BATCH_FILES: usize = 200;
const BATCH_BYTES: u64 = 2 << 30;

#[derive(Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub uploaded: Vec<String>,
    pub existing: Vec<String>,
    pub trashed: Vec<String>,
    pub failed: Vec<Issue>,
    pub unsupported: Vec<Issue>,
    /// `path` is the album name here.
    pub album_errors: Vec<Issue>,
    /// Folders left out on purpose.
    pub skipped: Vec<Skipped>,
    /// Files the run never got to.
    pub pending: usize,
    pub stopped: bool,
    pub error: Option<Msg>,
    pub all_safe: bool,
}

#[derive(Clone, Serialize)]
pub struct Skipped {
    pub path: String,
    pub files: usize,
}

impl Summary {
    pub fn finish(&mut self, total: usize) {
        let seen =
            self.uploaded.len() + self.existing.len() + self.trashed.len() + self.failed.len();
        self.pending = total.saturating_sub(seen);
        self.all_safe = self.trashed.is_empty()
            && self.failed.is_empty()
            && self.unsupported.is_empty()
            && self.album_errors.is_empty()
            && self.pending == 0
            && !self.stopped
            && self.error.is_none();
    }
}

/// Every file counts twice: once for reading, once for sending.
#[derive(Default)]
pub struct Progress {
    done: AtomicU64,
    /// Bytes really read and really sent, without skipped ones.
    read: Arc<AtomicU64>,
    sent: Arc<AtomicU64>,
    work: Mutex<Work>,
    batch_start: AtomicU64,
    batch_worked: AtomicU64,
    pub offline: AtomicBool,
    /// Index of the folder and name of the file being read.
    pub current: Mutex<(usize, String)>,
    active: Mutex<Vec<Active>>,
}

/// A file being read or on its way to the server.
struct Active {
    path: PathBuf,
    size: u64,
    /// Bytes read or sent, counted from `start`.
    moved: Arc<AtomicU64>,
    start: u64,
    rate: Rate,
}

/// What the estimate of the remaining time needs to know.
#[derive(Default)]
struct Work {
    phase: Phase,
    /// Bytes of all files without a remembered checksum.
    to_read: u64,
    /// Bytes of all files whose batch is not finished.
    open: u64,
    /// Bytes of the current batch that need no sending.
    spared: u64,
    /// While sending: how much, and `sent` at the start.
    sending: Option<(u64, u64)>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    done: u64,
    total: u64,
    /// Shortest and longest likely remaining time in seconds, if there is a basis for it.
    eta: Option<[u64; 2]>,
    offline: bool,
    step: Phase,
    folder: usize,
    file: String,
    /// Bytes per second of the current step, all files together.
    speed: u64,
    active: Vec<ActiveView>,
}

#[derive(Clone, Serialize)]
pub struct ActiveView {
    name: String,
    /// Bytes read or sent, depending on the step.
    moved: u64,
    size: u64,
    /// Bytes per second.
    speed: u64,
}

impl Progress {
    fn track(&self, file: &MediaFile, moved: Arc<AtomicU64>) {
        self.active.lock().unwrap().push(Active {
            path: file.path.clone(),
            size: file.size,
            start: moved.load(Relaxed),
            moved,
            rate: Rate::default(),
        });
    }

    fn untrack(&self, file: &MediaFile) {
        self.active.lock().unwrap().retain(|a| a.path != file.path);
    }

    pub fn worked(&self) -> u64 {
        self.read.load(Relaxed) + self.sent.load(Relaxed)
    }

    pub fn sample(&self) -> Sample {
        let work = self.work.lock().unwrap();
        let (read, sent) = (self.read.load(Relaxed), self.sent.load(Relaxed));
        // Retries send bytes twice, hence the limit.
        let under_way = work
            .sending
            .map_or(0, |(bytes, start)| bytes.min(sent.saturating_sub(start)));
        Sample {
            phase: work.phase,
            offline: self.offline.load(Relaxed),
            read,
            sent,
            unread: work.to_read.saturating_sub(read),
            unsent: work.open.saturating_sub(work.spared + under_way),
        }
    }

    fn phase(&self, phase: Phase) {
        self.work.lock().unwrap().phase = phase;
    }

    /// The server lacks only `bytes` of a batch with `batch` bytes.
    fn start_sending(&self, bytes: u64, batch: u64) {
        let mut work = self.work.lock().unwrap();
        work.phase = Phase::Sending;
        work.spared = batch.saturating_sub(bytes);
        work.sending = Some((bytes, self.sent.load(Relaxed)));
    }

    fn end_batch(&self, bytes: u64) {
        let mut work = self.work.lock().unwrap();
        *work = Work {
            to_read: work.to_read,
            open: work.open.saturating_sub(bytes),
            ..Default::default()
        };
    }

    /// `passed` is the time since the last call.
    pub fn snapshot(
        &self,
        total: u64,
        eta: Option<[u64; 2]>,
        speed: u64,
        passed: Duration,
    ) -> Snapshot {
        let worked = self.worked();
        let in_batch = worked.saturating_sub(self.batch_worked.load(Relaxed));
        let done = (self.batch_start.load(Relaxed) + in_batch).min(self.done.load(Relaxed));
        let (folder, file) = self.current.lock().unwrap().clone();
        let mut active = self.active.lock().unwrap();
        let active = active.iter_mut().map(|a| {
            let moved = a.moved.load(Relaxed).saturating_sub(a.start);
            ActiveView {
                name: file_name(&a.path),
                moved,
                size: a.size,
                speed: a.rate.update(moved, passed),
            }
        });
        Snapshot {
            done: done.min(total),
            total,
            eta,
            offline: self.offline.load(Relaxed),
            step: self.work.lock().unwrap().phase,
            folder,
            file,
            speed,
            active: active.collect(),
        }
    }

    /// `done` caps the display at the end of the batch, as retries send bytes twice.
    fn start_batch(&self, bytes: u64) {
        let start = self.done.load(Relaxed);
        self.batch_start.store(start, Relaxed);
        self.batch_worked.store(self.worked(), Relaxed);
        self.done.store(start + bytes, Relaxed);
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    /// Index into `Job::albums`.
    Album(usize),
    NoAlbum,
    Skip,
}

pub struct Target {
    pub name: String,
    /// None: create it.
    pub id: Option<String>,
}

/// `Run` ends everything (disk gone, key rejected), `Step` only the current step.
enum Fail {
    Run(Msg),
    Step(ApiError),
}

type OnAlbum = Box<dyn Fn(usize, &str) + Send + Sync>;

pub struct Job {
    pub api: Api,
    pub scan: Arc<Scan>,
    /// Same order as `scan.folders`.
    pub places: Vec<Place>,
    pub albums: Vec<Target>,
    /// Ids of all albums before the run, to tell a new album from an older namesake.
    pub known_albums: HashSet<String>,
    pub cache: Mutex<HashCache>,
    pub stop: CancellationToken,
    pub progress: Progress,
    pub summary: Mutex<Summary>,
    /// Called when an album was created: (index in `albums`, id).
    pub on_album: OnAlbum,
    pub refused: AtomicU32,
    /// Uploads at the same time. May change during the run.
    pub parallel: watch::Receiver<usize>,
}

impl Job {
    fn folders(&self) -> impl Iterator<Item = (usize, &Folder, Place)> {
        let folders = self.scan.folders.iter().zip(&self.places);
        folders.enumerate().map(|(i, (f, place))| (i, f, *place))
    }

    pub fn total_bytes(&self) -> u64 {
        self.folders()
            .filter(|(_, _, place)| *place != Place::Skip)
            .map(|(_, folder, _)| folder.bytes() * 2)
            .sum()
    }

    pub async fn run(&self) -> Summary {
        let mut files = 0;
        {
            let mut summary = self.summary.lock().unwrap();
            let mut left_out = HashSet::new();
            for (_, folder, place) in self.folders() {
                if place == Place::Skip {
                    left_out.insert(folder.path.as_path());
                    summary.skipped.push(Skipped {
                        path: folder.path.display().to_string(),
                        files: folder.files.len(),
                    });
                } else {
                    files += folder.files.len();
                }
            }
            // Broken files in a folder nobody wants are no problem worth reporting.
            let wanted = |issue: &&Issue| {
                let folder = Path::new(&issue.path).parent();
                !folder.is_some_and(|f| left_out.contains(f))
            };
            let pick = |list: &[Issue]| list.iter().filter(wanted).cloned().collect::<Vec<_>>();
            summary.unsupported = pick(&self.scan.unsupported);
            summary.failed = pick(&self.scan.unreadable);
            files += summary.failed.len();
        }
        {
            let wanted = self.folders().filter(|(_, _, place)| *place != Place::Skip);
            let files: Vec<_> = wanted.flat_map(|(_, folder, _)| &folder.files).collect();
            let cache = self.cache.lock().unwrap();
            let new = files.iter().filter(|f| cache.get(f).is_none());
            let mut work = self.progress.work.lock().unwrap();
            work.to_read = new.map(|f| f.size).sum();
            work.open = files.iter().map(|f| f.size).sum();
        }
        let result = tokio::select! {
            // Stop first, or an aborted read would be listed as a broken file.
            biased;
            _ = self.stop.cancelled() => None,
            r = self.all_folders() => Some(r),
        };
        let mut summary = self.summary.lock().unwrap().clone();
        match result {
            None => summary.stopped = true,
            Some(Err(Fail::Run(e))) => summary.error = Some(e),
            Some(Err(Fail::Step(e))) => summary.error = Some(e.into()),
            Some(Ok(())) => {}
        }
        summary.finish(files);
        summary
    }

    async fn all_folders(&self) -> Result<(), Fail> {
        let mut ids: Vec<_> = self.albums.iter().map(|a| a.id.clone()).collect();
        for (index, folder, place) in self.folders() {
            if place == Place::Skip {
                continue;
            }
            self.progress.current.lock().unwrap().0 = index;
            for batch in batches(&folder.files) {
                let bytes = batch.iter().map(|f| f.size).sum();
                self.progress.start_batch(bytes * 2);
                let assets = self.batch(batch).await?;
                self.progress.end_batch(bytes);
                let Place::Album(album) = place else { continue };
                if assets.is_empty() {
                    continue;
                }
                self.progress.phase(Phase::Album);
                match self.fill_album(album, &mut ids[album], &assets).await {
                    Err(Fail::Step(e)) => {
                        let issue = Issue {
                            path: self.albums[album].name.clone(),
                            reason: e.into(),
                        };
                        let mut summary = self.summary.lock().unwrap();
                        let same = |i: &Issue| i.path == issue.path && i.reason == issue.reason;
                        if !summary.album_errors.iter().any(same) {
                            summary.album_errors.push(issue);
                        }
                    }
                    other => other?,
                }
            }
        }
        Ok(())
    }

    /// Returns the asset ids that belong in the folder's album.
    async fn batch(&self, files: &[MediaFile]) -> Result<Vec<String>, Fail> {
        let mut hashed: Vec<(&MediaFile, String)> = Vec::new();
        self.progress.phase(Phase::Reading);
        for file in files {
            self.show(file);
            match self.hash(file).await {
                Ok(hash) => hashed.push((file, hash)),
                Err(e) => {
                    self.check_disk()?;
                    self.failed(file, e);
                }
            }
        }

        self.progress.phase(Phase::Checking);
        let mut assets = Vec::new();
        let mut missing = Vec::new();
        for ((file, hash), answer) in hashed.iter().zip(self.known(&hashed).await?) {
            match answer {
                Err(e) => self.failed(file, e),
                Ok(Some(known)) => self.found(file, known, false, &mut assets),
                Ok(None) => missing.push((*file, hash.clone())),
            }
        }
        if missing.is_empty() {
            return Ok(assets);
        }

        // The same photo may lie in the folder twice; send it once, with its sidecar if any.
        missing.sort_by_key(|(file, _)| file.sidecar.is_none());
        let mut seen = HashSet::new();
        let first: Vec<&MediaFile> = missing
            .iter()
            .filter(|(_, hash)| seen.insert(hash.as_str()))
            .map(|(file, _)| *file)
            .collect();
        let size = |files: &mut dyn Iterator<Item = &MediaFile>| files.map(|f| f.size).sum();
        self.progress
            .start_sending(size(&mut first.iter().copied()), size(&mut files.iter()));
        let mut errors: HashMap<&Path, Msg> = HashMap::new();
        let uploads: Vec<_> = first.iter().map(|file| self.upload(file)).collect();
        let handle = |(path, result)| {
            match result {
                Ok(()) => self.refused.store(0, Relaxed),
                Err(Fail::Step(e)) => {
                    let by_server = !matches!(e, ApiError::File(_));
                    if by_server && self.refused.fetch_add(1, Relaxed) + 1 >= MAX_REFUSED {
                        return Err(Fail::Run(Msg::new("server_refuses", Msg::from(e))));
                    }
                    errors.insert(path, e.into());
                }
                other => other?,
            }
            Ok(())
        };
        run_parallel(uploads, self.parallel.clone(), handle).await?;

        self.progress.phase(Phase::Confirming);
        // Trust only what the server confirms for the hash of the local file.
        let sent: HashSet<&Path> = first.iter().map(|f| f.path.as_path()).collect();
        for ((file, _), answer) in missing.iter().zip(self.known(&missing).await?) {
            match answer {
                Err(e) => self.failed(file, Msg::new("unverified", e)),
                Ok(Some(known)) => {
                    let new = sent.contains(file.path.as_path());
                    self.found(file, known, new, &mut assets);
                }
                Ok(None) => {
                    self.cache.lock().unwrap().put(file, "");
                    let reason = errors.remove(file.path.as_path());
                    self.failed(file, reason.unwrap_or_else(|| "incomplete".into()));
                }
            }
        }
        Ok(assets)
    }

    async fn upload<'a>(&self, file: &'a MediaFile) -> (&'a Path, Result<(), Fail>) {
        let (all, sent) = (&self.progress.sent, Arc::new(AtomicU64::new(0)));
        self.progress.track(file, sent.clone());
        let send = || self.api.upload(file, all.clone(), sent.clone());
        let result = self.retry(send).await;
        self.progress.untrack(file);
        (&file.path, result)
    }

    /// Per file: Some((asset id, in trash)) if the server has it, else None.
    async fn known(&self, files: &[(&MediaFile, String)]) -> Result<Vec<Known>, Fail> {
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let items: Vec<_> = files
            .iter()
            .enumerate()
            .map(|(i, (_, hash))| (i.to_string(), hash.clone()))
            .collect();
        let answers = match self.retry(|| self.api.check(&items)).await {
            Ok(answers) => answers,
            Err(Fail::Step(e)) => return Ok(vec![Err(e.into()); files.len()]),
            Err(e) => return Err(e),
        };
        let mut by_id: HashMap<_, _> = answers.into_iter().map(|a| (a.id.clone(), a)).collect();
        Ok(items
            .iter()
            .map(|(id, _)| match by_id.remove(id) {
                Some(a) if a.action == "accept" => Ok(None),
                Some(a) => a
                    .asset_id
                    .map(|asset| Some((asset, a.is_trashed.unwrap_or(false))))
                    .ok_or_else(|| "rejected".into()),
                None => Err("no_file_answer".into()),
            })
            .collect())
    }

    async fn fill_album(
        &self,
        album: usize,
        id: &mut Option<String>,
        assets: &[String],
    ) -> Result<(), Fail> {
        let name = &self.albums[album].name;
        let id = match id {
            Some(id) if self.albums[album].id.is_some() && !self.known_albums.contains(id) => {
                return Err(Fail::Step(ApiError::Other("album_gone".into())));
            }
            Some(id) => id,
            None => {
                // Look first on every try: a lost answer must not create the album twice.
                let new = self
                    .retry(|| async {
                        let albums = self.api.albums().await?;
                        let is_new = |id: &String| !self.known_albums.contains(id);
                        match albums
                            .into_iter()
                            .find(|a| &a.name == name && is_new(&a.id))
                        {
                            Some(album) => Ok(album.id),
                            None => self.api.create_album(name).await,
                        }
                    })
                    .await?;
                (self.on_album)(album, &new);
                id.insert(new)
            }
        };
        match self.retry(|| self.api.add_to_album(id, assets)).await? {
            0 => Ok(()),
            n => Err(Fail::Step(ApiError::Other(Msg::new("not_added", n)))),
        }
    }

    async fn retry<T, F, Fut>(&self, step: F) -> Result<T, Fail>
    where
        F: Fn() -> Fut,
        Fut: Future<Output = Result<T, ApiError>>,
    {
        let mut tries = 0;
        let mut outages = 0;
        loop {
            let error = match step().await {
                Ok(value) => return Ok(value),
                Err(ApiError::Auth(e)) => return Err(Fail::Run(e)),
                Err(e) => e,
            };
            if matches!(error, ApiError::File(_)) {
                self.check_disk()?;
            }
            if self.wait_online().await {
                outages += 1;
            } else {
                tries += 1;
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            if tries >= TRIES || outages >= TRIES_WITH_OUTAGES {
                return Err(Fail::Step(error));
            }
        }
    }

    /// Waits as long as it takes. Returns true if the server was away.
    async fn wait_online(&self) -> bool {
        let mut pause = 2;
        let mut away = false;
        while self.api.ping().await.is_err() {
            away = true;
            self.progress.offline.store(true, Relaxed);
            tokio::time::sleep(Duration::from_secs(pause)).await;
            pause = (pause * 2).min(30);
        }
        self.progress.offline.store(false, Relaxed);
        away
    }

    fn check_disk(&self) -> Result<(), Fail> {
        let gone = |root| std::fs::read_dir(root).is_err();
        match self.scan.roots.iter().any(gone) {
            false => Ok(()),
            true => Err(Fail::Run("disk_gone".into())),
        }
    }

    async fn hash(&self, file: &MediaFile) -> Result<String, Msg> {
        if let Some(hash) = self.cache.lock().unwrap().get(file) {
            return Ok(hash);
        }
        let (path, worked, stop) = (
            file.path.clone(),
            self.progress.read.clone(),
            self.stop.clone(),
        );
        self.progress.track(file, worked.clone());
        let hash = tokio::task::spawn_blocking(move || sha1_file(path, &worked, &stop)).await;
        self.progress.untrack(file);
        let hash = hash
            .map_err(|e| Msg::new("internal", e))?
            .map_err(|e| Msg::new("unreadable", e))?;
        self.cache.lock().unwrap().put(file, &hash);
        Ok(hash)
    }

    fn show(&self, file: &MediaFile) {
        self.progress.current.lock().unwrap().1 = file_name(&file.path);
    }

    fn failed(&self, file: &MediaFile, reason: Msg) {
        let issue = Issue::new(&file.path, reason);
        self.summary.lock().unwrap().failed.push(issue);
    }

    fn found(
        &self,
        file: &MediaFile,
        (asset, trashed): (String, bool),
        new: bool,
        assets: &mut Vec<String>,
    ) {
        let mut summary = self.summary.lock().unwrap();
        let list = match (trashed, new) {
            (true, _) => &mut summary.trashed,
            (false, true) => &mut summary.uploaded,
            (false, false) => &mut summary.existing,
        };
        list.push(file.path.display().to_string());
        if !trashed && !assets.contains(&asset) {
            assets.push(asset);
        }
    }
}

type Known = Result<Option<(String, bool)>, Msg>;

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().to_string()
}

/// Runs at most `limit` tasks at once. A higher limit starts more right away, a lower
/// one lets running tasks finish. Ends at the first error of `handle`.
async fn run_parallel<F: Future, E>(
    tasks: Vec<F>,
    mut limit: watch::Receiver<usize>,
    mut handle: impl FnMut(F::Output) -> Result<(), E>,
) -> Result<(), E> {
    let mut waiting = tasks.into_iter();
    let mut active = FuturesUnordered::new();
    loop {
        let free = limit.borrow_and_update().saturating_sub(active.len());
        active.extend(waiting.by_ref().take(free));
        tokio::select! {
            Ok(()) = limit.changed() => {}
            done = active.next() => match done {
                Some(output) => handle(output)?,
                None => return Ok(()),
            }
        }
    }
}

fn batches(files: &[MediaFile]) -> Vec<&[MediaFile]> {
    let mut result = Vec::new();
    let (mut start, mut bytes) = (0, 0);
    for (i, file) in files.iter().enumerate() {
        bytes += file.size;
        if bytes >= BATCH_BYTES || i + 1 - start == BATCH_FILES || i + 1 == files.len() {
            result.push(&files[start..=i]);
            (start, bytes) = (i + 1, 0);
        }
    }
    result
}

fn sha1_file(
    path: PathBuf,
    worked: &AtomicU64,
    stop: &CancellationToken,
) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha1::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        if stop.is_cancelled() {
            return Err(std::io::Error::other("stopped"));
        }
        match file.read(&mut buffer)? {
            0 => break,
            n => {
                hasher.update(&buffer[..n]);
                worked.fetch_add(n as u64, Relaxed);
            }
        }
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    #[test]
    fn all_safe_only_without_any_gap() {
        let issue = || vec![Issue::new(Path::new("a"), "unreadable")];
        let ok = || Summary {
            uploaded: vec!["a".into()],
            ..Default::default()
        };
        let safe = |mut s: Summary, total| {
            s.finish(total);
            s.all_safe
        };
        assert!(safe(ok(), 1));
        assert!(!safe(ok(), 2), "pending");
        assert!(!safe(
            Summary {
                failed: issue(),
                ..ok()
            },
            2
        ));
        assert!(!safe(
            Summary {
                unsupported: issue(),
                ..ok()
            },
            1
        ));
        assert!(!safe(
            Summary {
                trashed: vec!["t".into()],
                ..ok()
            },
            2
        ));
        assert!(!safe(
            Summary {
                album_errors: issue(),
                ..ok()
            },
            1
        ));
        assert!(!safe(
            Summary {
                stopped: true,
                ..ok()
            },
            1
        ));
        assert!(!safe(
            Summary {
                error: Some("internal".into()),
                ..ok()
            },
            1
        ));
    }

    #[test]
    fn batches_cover_every_file_once() {
        let file = |size| MediaFile {
            path: "x".into(),
            size,
            mtime: SystemTime::UNIX_EPOCH,
            sidecar: None,
        };
        let mut files = vec![file(1); 450];
        files[10].size = BATCH_BYTES;
        let sizes: Vec<_> = batches(&files).iter().map(|b| b.len()).collect();
        assert_eq!(sizes, [11, 200, 200, 39]);
        assert!(batches(&[]).is_empty());
    }

    #[test]
    fn reading_shows_each_file_from_zero() {
        let progress = Progress::default();
        progress.phase(Phase::Reading);
        progress.read.store(500, Relaxed);
        let file = MediaFile {
            path: "x".into(),
            size: 100,
            mtime: SystemTime::UNIX_EPOCH,
            sidecar: None,
        };
        let look = || progress.snapshot(1000, None, 0, Duration::from_secs(1));
        progress.track(&file, progress.read.clone());
        progress.read.fetch_add(40, Relaxed);
        let shown = look();
        assert_eq!((shown.active[0].moved, shown.active[0].speed), (40, 40));
        assert_eq!(serde_json::to_value(shown.step).unwrap(), "reading");
        progress.untrack(&file);
        assert!(look().active.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn limit_changes_while_running() {
        let (sender, limit) = watch::channel(2);
        let running = &AtomicU32::new(0);
        let task = || async move {
            running.fetch_add(1, Relaxed);
            tokio::time::sleep(Duration::from_secs(10)).await;
            running.fetch_sub(1, Relaxed);
        };
        let mut done = 0;
        let run = run_parallel((0..20).map(|_| task()).collect(), limit, |()| {
            done += 1;
            Ok::<_, ()>(())
        });
        let control = async {
            let after = |secs| tokio::time::sleep(Duration::from_secs(secs));
            after(5).await;
            assert_eq!(running.load(Relaxed), 2);
            sender.send_replace(5);
            after(1).await;
            assert_eq!(running.load(Relaxed), 5, "more at once");
            sender.send_replace(1);
            after(1).await;
            assert_eq!(running.load(Relaxed), 5, "nothing aborted");
            after(13).await;
            assert_eq!(running.load(Relaxed), 1);
            // The run must also end without anyone left to change the limit.
            drop(sender);
        };
        let (result, ()) = tokio::join!(run, control);
        assert_eq!((result, done), (Ok(()), 20));
    }

    /// Needs IMMICH_TEST_URL and IMMICH_TEST_KEY. Leaves test files on that server.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn live_round_trip() {
        let env = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("{k} not set"));
        let address = crate::api::normalize_address(&env("IMMICH_TEST_URL")).unwrap();
        let api = Api::new(&address, &env("IMMICH_TEST_KEY")).unwrap();
        api.ping().await.unwrap();
        api.check_key().await.unwrap();
        let media = api.media_extensions().await.unwrap();

        let run = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("immich-live-{run}"));
        let root = base.join("root");
        // Content only has to be unique; Immich cannot make thumbnails from it.
        let write = |path: &str, content: Vec<u8>| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        };
        let text = |t: &str| format!("{t}{run}").into_bytes();
        let mut video = text("v");
        video.resize(300 << 20, 7);
        write("a/Müller & Söhne.jpg", text("a"));
        write("a/Müller & Söhne.jpg.xmp", b"<x:xmpmeta/>".to_vec());
        write("a/copy.jpg", text("a"));
        write("a/tape.dv", b"dv".to_vec());
        write("b/film.avi", video);
        write("c/c.jpg", text("c"));
        write("d/skipped.jpg", text("d"));
        write("d/skipped.dv", b"dv".to_vec());
        write("e/e.jpg", text("e"));

        // Two albums with the same name: files must end up in the chosen one.
        let twin = format!("Twin {run}");
        let ids = [
            api.create_album(&twin).await.unwrap(),
            api.create_album(&twin).await.unwrap(),
        ];
        let album = format!("Group {run}");
        let created = Arc::new(Mutex::new(None::<String>));
        let go = async |gone: bool| {
            let saved = created.clone();
            let known = api.albums().await.unwrap().into_iter().map(|a| a.id);
            let new_id = created.lock().unwrap().clone();
            let target = |name: &str, id| Target {
                name: name.into(),
                id,
            };
            let missing = "00000000-0000-4000-8000-000000000000".to_string();
            let job = Job {
                api: api.clone(),
                scan: Arc::new(crate::scan::scan(vec![root.clone()], &media).unwrap()),
                places: vec![
                    Place::Album(0),
                    Place::Album(0),
                    Place::Album(1),
                    Place::Skip,
                    if gone {
                        Place::Album(2)
                    } else {
                        Place::NoAlbum
                    },
                ],
                albums: vec![
                    target(&album, new_id),
                    target(&twin, Some(ids[1].clone())),
                    target("deleted", Some(missing)),
                ],
                known_albums: known.collect(),
                cache: Mutex::new(HashCache::load(&base.join("cache"))),
                stop: CancellationToken::new(),
                progress: Progress::default(),
                summary: Mutex::default(),
                on_album: Box::new(move |i, id| {
                    assert_eq!(i, 0);
                    assert!(saved.lock().unwrap().replace(id.into()).is_none());
                }),
                refused: AtomicU32::new(0),
                parallel: watch::channel(PARALLEL_UPLOADS).1,
            };
            job.run().await
        };
        let first = go(false).await;
        let second = go(true).await;
        std::fs::remove_dir_all(&base).unwrap();

        assert!(first.failed.is_empty(), "{:?}", first.failed);
        assert!(first.album_errors.is_empty(), "{:?}", first.album_errors);
        assert_eq!(first.error, None);
        assert_eq!((first.uploaded.len(), first.existing.len()), (4, 1));
        assert_eq!((first.unsupported.len(), first.pending), (1, 0));
        assert_eq!((first.skipped.len(), first.skipped[0].files), (1, 1));
        assert!(!first.all_safe);
        assert_eq!((second.uploaded.len(), second.existing.len()), (0, 5));
        assert_eq!(second.album_errors.len(), 1);
        assert_eq!(second.album_errors[0].reason.code, "album_gone");

        let albums = api.albums().await.unwrap();
        let counts = |name: &str| -> Vec<_> {
            let mine = albums.iter().filter(|a| a.name == name);
            mine.map(|a| (a.id.clone(), a.count)).collect()
        };
        assert_eq!(
            counts(&album),
            [(created.lock().unwrap().clone().unwrap(), 2)]
        );
        let twins = counts(&twin);
        assert_eq!(twins.len(), 2);
        assert!(twins.contains(&(ids[0].clone(), 0)) && twins.contains(&(ids[1].clone(), 1)));
        // The skipped file must be unknown to the server.
        let hash = |t: &str| {
            let sum = Sha1::digest(text(t));
            sum.iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        let items = [("d".into(), hash("d")), ("c".into(), hash("c"))];
        let answer = api.check(&items).await.unwrap();
        assert_eq!(answer[0].action, "accept");
        assert_eq!(answer[1].action, "reject");
    }
}
