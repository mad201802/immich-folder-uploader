mod api;
mod eta;
mod msg;
mod scan;
mod store;
mod upload;

use api::{Album, Api};
use msg::Msg;
use scan::{Issue, Scan};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use store::{FolderMemory, HashCache, Mode, Settings};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_updater::{Update, UpdaterExt};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use upload::{Job, Place, Progress, Snapshot, Summary, Target};

const APP: &str = "Folder Uploader for Immich";

struct App {
    dir: PathBuf,
    settings: Arc<Mutex<Settings>>,
    scan: Mutex<Option<Arc<Scan>>>,
    /// Present while an upload runs.
    running: Mutex<Option<CancellationToken>>,
    /// Uploads at the same time. A running upload follows it.
    parallel: watch::Sender<usize>,
}

async fn blocking<T: Send + 'static>(call: impl FnOnce() -> T + Send + 'static) -> Result<T, Msg> {
    let task = tauri::async_runtime::spawn_blocking(call).await;
    task.map_err(|e| Msg::new("internal", e))
}

/// Keyring calls block and, on Linux, bring their own runtime.
async fn keyring<T: Send + 'static>(
    call: impl FnOnce(keyring::Entry) -> keyring::Result<T> + Send + 'static,
) -> Result<T, Msg> {
    blocking(|| keyring::Entry::new("folder-uploader-for-immich", "api-key").and_then(call))
        .await?
        .map_err(|e| Msg::new("key_store", e))
}

async fn connect(app: &App) -> Result<Api, Msg> {
    let address = app.settings.lock().unwrap().address.clone();
    let key = keyring(|entry| entry.get_password()).await?;
    Api::new(&address, &key)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SettingsView {
    address: String,
    has_key: bool,
    last_folders: Vec<String>,
    language: String,
    parallel: usize,
    max_parallel: usize,
}

#[tauri::command]
async fn load_settings(app: State<'_, App>) -> Result<SettingsView, Msg> {
    let settings = app.settings.lock().unwrap().clone();
    Ok(SettingsView {
        address: settings.address,
        has_key: keyring(|entry| entry.get_password()).await.is_ok(),
        last_folders: settings.last_folders,
        language: settings.language,
        parallel: *app.parallel.borrow(),
        max_parallel: upload::MAX_PARALLEL_UPLOADS,
    })
}

/// An empty key keeps the stored one. Nothing is saved unless the test succeeds.
#[tauri::command]
async fn save_settings(app: State<'_, App>, address: String, key: String) -> Result<(), Msg> {
    let address = api::normalize_address(&address)?;
    let key = match key.trim() {
        "" => keyring(|entry| entry.get_password()).await?,
        key => key.to_string(),
    };
    let api = Api::new(&address, &key)?;
    api.ping().await?;
    api.check_key().await?;
    keyring(move |entry| entry.set_password(&key)).await?;
    let mut settings = app.settings.lock().unwrap();
    settings.address = address;
    settings.save(&app.dir)
}

#[tauri::command]
fn set_language(app: State<'_, App>, language: String) -> Result<(), Msg> {
    let mut settings = app.settings.lock().unwrap();
    settings.language = language;
    settings.save(&app.dir)
}

#[tauri::command]
fn set_parallel(app: State<'_, App>, count: usize) -> Result<(), Msg> {
    let count = count.clamp(1, upload::MAX_PARALLEL_UPLOADS);
    app.parallel.send_replace(count);
    let mut settings = app.settings.lock().unwrap();
    settings.parallel = count;
    settings.save(&app.dir)
}

#[tauri::command]
async fn check_connection(app: State<'_, App>) -> Result<(), Msg> {
    let address = app.settings.lock().unwrap().address.clone();
    Ok(Api::new(&address, "")?.ping().await?)
}

#[derive(Serialize)]
struct ScanView {
    roots: Vec<String>,
    folders: Vec<FolderView>,
    unsupported: Vec<Issue>,
    unreadable: Vec<Issue>,
    albums: Vec<Album>,
}

#[derive(Serialize)]
struct FolderView {
    path: String,
    parts: Vec<String>,
    count: usize,
    bytes: u64,
    previews: Vec<String>,
    memory: Option<MemoryView>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MemoryView {
    mode: Mode,
    name: String,
    group: String,
    album_id: Option<String>,
}

#[tauri::command]
async fn scan_folders(
    handle: AppHandle,
    app: State<'_, App>,
    paths: Vec<String>,
) -> Result<ScanView, Msg> {
    let api = connect(&app).await?;
    let media = api.media_extensions().await?;
    let albums = api.albums().await?;
    let chosen = paths.iter().map(PathBuf::from).collect();
    let scan = blocking(move || scan::scan(chosen, &media)).await??;

    let mut settings = app.settings.lock().unwrap();
    // Without the ones that lie in another chosen folder.
    let roots = scan.roots.iter();
    let roots: Vec<_> = roots.map(|r| r.to_string_lossy().to_string()).collect();
    settings.last_folders = roots.clone();
    // Only a convenience, so never a reason to stop.
    let _ = settings.save(&app.dir);
    // The webview may read exactly these images and nothing else on the disk.
    let visible = handle.asset_protocol_scope();
    let folders = scan.folders.iter().map(|folder| {
        let previews = folder.previews().into_iter();
        let path = folder.path.to_string_lossy().to_string();
        FolderView {
            parts: folder.parts.clone(),
            count: folder.files.len(),
            bytes: folder.bytes(),
            previews: previews
                .filter(|p| visible.allow_file(p).is_ok())
                .filter_map(|p| p.to_str().map(String::from))
                .collect(),
            memory: settings.folders.get(&path).cloned().map(|m| MemoryView {
                mode: m.mode,
                name: m.name,
                group: m.group,
                album_id: m.album_id,
            }),
            path,
        }
    });
    let view = ScanView {
        roots,
        folders: folders.collect(),
        unsupported: scan.unsupported.clone(),
        unreadable: scan.unreadable.clone(),
        albums,
    };
    *app.scan.lock().unwrap() = Some(Arc::new(scan));
    Ok(view)
}

#[tauri::command]
async fn list_albums(app: State<'_, App>) -> Result<Vec<Album>, Msg> {
    Ok(connect(&app).await?.albums().await?)
}

/// What to do with each folder. Numbers are positions in the list `scan_folders` returned.
#[derive(Deserialize)]
struct Plan {
    albums: Vec<PlanAlbum>,
    loose: Vec<usize>,
    skip: Vec<usize>,
}

#[derive(Deserialize)]
struct PlanAlbum {
    name: String,
    /// Set for an album that already exists in Immich.
    id: Option<String>,
    group: String,
    folders: Vec<usize>,
}

impl Plan {
    /// Fails unless every folder appears exactly once, so none can get lost.
    fn places(&self, folders: usize) -> Result<Vec<Place>, Msg> {
        let mut places = vec![None; folders];
        let albums = self.albums.iter().enumerate();
        let grouped = albums.flat_map(|(i, a)| a.folders.iter().map(move |f| (f, Place::Album(i))));
        let loose = self.loose.iter().map(|f| (f, Place::NoAlbum));
        let skip = self.skip.iter().map(|f| (f, Place::Skip));
        for (folder, place) in grouped.chain(loose).chain(skip) {
            match places.get_mut(*folder) {
                Some(slot @ None) => *slot = Some(place),
                _ => return Err("stale_list".into()),
            }
        }
        let complete: Option<Vec<_>> = places.into_iter().collect();
        complete.ok_or_else(|| "stale_list".into())
    }

    /// New albums need a name of their own. Existing ones are told apart by id.
    fn check_names(&self) -> Result<(), Msg> {
        let mut names = HashSet::new();
        let new = self.albums.iter().filter(|a| a.id.is_none());
        for name in new.map(|a| a.name.trim()) {
            if name.is_empty() || !names.insert(name) {
                return Err("album_name".into());
            }
        }
        Ok(())
    }
}

fn current_scan(app: &App) -> Result<Arc<Scan>, Msg> {
    let scan = app.scan.lock().unwrap().clone();
    scan.ok_or_else(|| "no_folder".into())
}

fn remember(app: &App, scan: &Scan, plan: &Plan, places: &[Place]) {
    let mut settings = app.settings.lock().unwrap();
    for (folder, place) in scan.folders.iter().zip(places) {
        let memory = match place {
            Place::Album(i) => FolderMemory {
                mode: Mode::Album,
                name: plan.albums[*i].name.trim().to_string(),
                group: plan.albums[*i].group.clone(),
                album_id: plan.albums[*i].id.clone(),
            },
            Place::NoAlbum => FolderMemory {
                mode: Mode::None,
                ..Default::default()
            },
            Place::Skip => FolderMemory {
                mode: Mode::Skip,
                ..Default::default()
            },
        };
        let path = folder.path.to_string_lossy().to_string();
        settings.folders.insert(path, memory);
    }
    // Losing this only costs the user some clicks.
    let _ = settings.save(&app.dir);
}

/// Keeps unfinished work on the album list across restarts.
#[tauri::command]
async fn save_plan(app: State<'_, App>, plan: Plan) -> Result<(), Msg> {
    let scan = current_scan(&app)?;
    let places = plan.places(scan.folders.len())?;
    // During an upload the plan is fixed, and new album ids must not be overwritten.
    if app.running.lock().unwrap().is_none() {
        remember(&app, &scan, &plan, &places);
    }
    Ok(())
}

/// Holds the wake lock on its own thread, because Windows ties it to the thread.
fn stay_awake() -> std::sync::mpsc::Sender<()> {
    let (sender, receiver) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let _awake = keepawake::Builder::default()
            .idle(true)
            .reason("Uploading photos")
            .app_name(APP)
            .create();
        // Ends when the sender is dropped.
        let _ = receiver.recv();
    });
    sender
}

#[tauri::command]
async fn start_upload(
    app: State<'_, App>,
    plan: Plan,
    progress: Channel<Snapshot>,
) -> Result<Summary, Msg> {
    let scan = current_scan(&app)?;
    let places = plan.places(scan.folders.len())?;
    plan.check_names()?;

    let stop = CancellationToken::new();
    {
        let mut running = app.running.lock().unwrap();
        if running.is_some() {
            return Err("running".into());
        }
        *running = Some(stop.clone());
    }
    remember(&app, &scan, &plan, &places);
    let result = run_upload(&app, scan, plan, places, stop, progress).await;
    *app.running.lock().unwrap() = None;
    result
}

async fn run_upload(
    app: &App,
    scan: Arc<Scan>,
    plan: Plan,
    places: Vec<Place>,
    stop: CancellationToken,
    channel: Channel<Snapshot>,
) -> Result<Summary, Msg> {
    let api = connect(app).await?;
    let known_albums = api.albums().await?.into_iter().map(|a| a.id).collect();

    let paths = |album: &PlanAlbum| -> Vec<String> {
        let folders = album.folders.iter().map(|f| &scan.folders[*f].path);
        folders.map(|p| p.to_string_lossy().to_string()).collect()
    };
    let members: Vec<_> = plan.albums.iter().map(paths).collect();
    let (settings, dir) = (app.settings.clone(), app.dir.clone());
    let job = Job {
        api,
        scan,
        places,
        albums: plan
            .albums
            .into_iter()
            .map(|a| Target {
                name: a.name.trim().to_string(),
                id: a.id,
            })
            .collect(),
        known_albums,
        cache: Mutex::new(HashCache::load(&app.dir)),
        stop,
        progress: Progress::default(),
        summary: Mutex::default(),
        on_album: Box::new(move |album, id| {
            let mut settings = settings.lock().unwrap();
            for path in &members[album] {
                if let Some(memory) = settings.folders.get_mut(path) {
                    memory.album_id = Some(id.to_string());
                }
            }
            // If this is lost, the user is asked about the existing name next time.
            let _ = settings.save(&dir);
        }),
        refused: Default::default(),
        parallel: app.parallel.subscribe(),
    };

    let _awake = stay_awake();
    let total = job.total_bytes();
    tokio::select! {
        summary = job.run() => Ok(summary),
        () = report(&job.progress, total, &channel) => unreachable!(),
    }
}

async fn report(progress: &Progress, total: u64, channel: &Channel<Snapshot>) {
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let mut eta = eta::Eta::default();
    let mut rate = eta::Rate::default();
    let mut last = std::time::Instant::now();
    // Reading is much faster than sending, so the speed starts anew with every step.
    let (mut step, mut start, mut worked) = (eta::Phase::default(), 0, 0);
    loop {
        tick.tick().await;
        let passed = last.elapsed();
        last = std::time::Instant::now();
        let sample = progress.sample();
        let left = eta.update(&sample, passed);
        if sample.phase != step {
            (step, start, rate) = (sample.phase, worked, eta::Rate::default());
        }
        worked = progress.worked();
        let speed = rate.update(worked - start, passed);
        let _ = channel.send(progress.snapshot(total, left, speed, passed));
    }
}

#[tauri::command]
fn stop_upload(app: State<'_, App>) {
    if let Some(stop) = &*app.running.lock().unwrap() {
        stop.cancel();
    }
}

/// True if writing `target` would write below `root`.
fn is_inside(target: &Path, root: &Path) -> bool {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    real(target.parent().unwrap_or(target)).starts_with(real(root))
}

/// The dialog runs here so the webview never names a path to write to. False: cancelled.
#[tauri::command]
async fn export_result(
    handle: AppHandle,
    app: State<'_, App>,
    text: String,
    file_name: String,
) -> Result<bool, Msg> {
    let dialog = handle
        .dialog()
        .file()
        .set_file_name(file_name)
        .add_filter("CSV", &["csv"]);
    let Some(target) = blocking(move || dialog.blocking_save_file()).await? else {
        return Ok(false);
    };
    let target = target
        .into_path()
        .map_err(|e| Msg::new("export_failed", e))?;
    if current_scan(&app).is_ok_and(|scan| scan.roots.iter().any(|root| is_inside(&target, root))) {
        return Err("export_in_source".into());
    }
    std::fs::write(target, text).map_err(|e| Msg::new("export_failed", e))?;
    Ok(true)
}

async fn find_update(handle: &AppHandle) -> Result<Option<Update>, Msg> {
    let failed = |e| Msg::new("update_failed", e);
    let updater = handle.updater().map_err(failed)?;
    updater.check().await.map_err(failed)
}

#[derive(Serialize)]
struct UpdateView {
    version: String,
    notes: String,
}

/// A newer release, if there is one.
#[tauri::command]
async fn check_update(handle: AppHandle) -> Result<Option<UpdateView>, Msg> {
    if cfg!(debug_assertions) {
        return Ok(None);
    }
    let update = find_update(&handle).await?;
    Ok(update.map(|update| UpdateView {
        version: update.version,
        notes: update.body.unwrap_or_default(),
    }))
}

/// Restarts the app if it succeeds. `progress` gets the downloaded percentage.
#[tauri::command]
async fn install_update(
    handle: AppHandle,
    app: State<'_, App>,
    progress: Channel<u64>,
) -> Result<(), Msg> {
    let idle = || match *app.running.lock().unwrap() {
        Some(_) => Err(Msg::from("running")),
        None => Ok(()),
    };
    let failed = |e| Msg::new("update_failed", e);
    idle()?;
    let Some(update) = find_update(&handle).await? else {
        return Ok(());
    };
    let (mut received, mut shown) = (0, None);
    let on_chunk = |bytes: usize, total: Option<u64>| {
        received += bytes as u64;
        let percent = total.and_then(|total| (received * 100).checked_div(total));
        // There are thousands of chunks.
        if percent != shown {
            shown = percent;
            let _ = progress.send(percent.unwrap_or_default());
        }
    };
    // Also checks the signature.
    let installer = update.download(on_chunk, || {}).await.map_err(failed)?;
    // On Windows, installing ends the app at once.
    idle()?;
    blocking(move || update.install(installer))
        .await?
        .map_err(failed)?;
    handle.restart()
}

fn setup(handle: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let dir = handle.path().app_data_dir()?;
    let settings = Settings::load(&dir);
    let parallel = match settings.parallel {
        0 => upload::PARALLEL_UPLOADS,
        n => n.min(upload::MAX_PARALLEL_UPLOADS),
    };
    handle.manage(App {
        settings: Arc::new(Mutex::new(settings)),
        parallel: watch::Sender::new(parallel),
        dir,
        scan: Mutex::default(),
        running: Mutex::default(),
    });
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| setup(app.handle()))
        .invoke_handler(tauri::generate_handler![
            load_settings,
            save_settings,
            set_language,
            set_parallel,
            check_connection,
            scan_folders,
            list_albums,
            save_plan,
            start_upload,
            stop_upload,
            export_result,
            check_update,
            install_update
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(albums: &[(&str, &[usize])], loose: &[usize], skip: &[usize]) -> Plan {
        let album = |(name, folders): &(&str, &[usize])| PlanAlbum {
            name: name.to_string(),
            id: None,
            group: String::new(),
            folders: folders.to_vec(),
        };
        Plan {
            albums: albums.iter().map(album).collect(),
            loose: loose.to_vec(),
            skip: skip.to_vec(),
        }
    }

    #[test]
    fn plan_covers_every_folder_once() {
        let places = plan(&[("a", &[0, 3])], &[1], &[2]).places(4).unwrap();
        let album = Place::Album(0);
        assert_eq!(places, [album, Place::NoAlbum, Place::Skip, album]);
        assert!(plan(&[("a", &[0])], &[], &[]).places(2).is_err(), "missing");
        assert!(plan(&[("a", &[0])], &[0], &[]).places(1).is_err(), "twice");
        assert!(plan(&[], &[5], &[]).places(1).is_err(), "unknown");
    }

    #[test]
    fn new_albums_need_distinct_names() {
        assert!(
            plan(&[("a", &[]), ("b", &[])], &[], &[])
                .check_names()
                .is_ok()
        );
        assert!(
            plan(&[("a", &[]), (" a ", &[])], &[], &[])
                .check_names()
                .is_err()
        );
        assert!(plan(&[(" ", &[])], &[], &[]).check_names().is_err());
    }

    #[test]
    fn export_never_lands_on_the_source() {
        let root = Path::new("/disk/photos");
        assert!(is_inside(Path::new("/disk/photos/2003/list.csv"), root));
        assert!(!is_inside(Path::new("/disk/photos2/list.csv"), root));
    }
}
