import { useEffect, useRef, useState } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ask, open } from "@tauri-apps/plugin-dialog";
import {
  Check,
  Download,
  FolderPlus,
  Images,
  ListChecks,
  LoaderCircle,
  Settings2,
  Sparkles,
  Upload as UploadIcon,
} from "lucide-react";
import { type Assignment, carryOver, conflicts, initial, plan } from "./albums";
import { message, setLanguage, t } from "./i18n";
import { Albums } from "./screens/Albums";
import { FolderScreen } from "./screens/Folder";
import { News } from "./screens/News";
import { Result } from "./screens/Result";
import { Setup } from "./screens/Setup";
import { Upload } from "./screens/Upload";
import type { Progress, Scan, Settings, Summary, Update } from "./types";
import "./App.css";

const STEPS = ["albums", "upload", "result"] as const;
type Step = (typeof STEPS)[number];
type Screen = Step | "loading" | "settings";
const ICONS = { albums: Images, upload: UploadIcon, result: ListChecks };

export default function App() {
  const [screen, setScreen] = useState<Screen>("loading");
  const [settings, setSettings] = useState<Settings>({
    address: "",
    hasKey: false,
    lastFolders: [],
    language: "",
    parallel: 2,
    maxParallel: 8,
  });
  const [online, setOnline] = useState<boolean | null>(null);
  const [scan, setScan] = useState<Scan | null>(null);
  /** Changes with every scan, because rows are identified by position. */
  const [scanId, setScanId] = useState(0);
  const [assignment, setAssignment] = useState<Assignment | null>(null);
  const [progress, setProgress] = useState<Progress | null>(null);
  const [stopping, setStopping] = useState(false);
  const [summary, setSummary] = useState<Summary | null>(null);
  const [busy, setBusy] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [error, setError] = useState<unknown>(null);
  /** A newer release. */
  const [update, setUpdate] = useState<Update | null>(null);
  const [news, setNews] = useState(false);
  /** Percent, or null while the size is unknown. */
  const [downloaded, setDownloaded] = useState<number | null>(null);
  const [updating, setUpdating] = useState(false);
  const uploading = useRef(false);
  const content = useRef<HTMLDivElement>(null);
  const ready = !!settings.address && settings.hasKey;
  setLanguage(settings.language);

  async function reload() {
    const loaded = await invoke<Settings>("load_settings");
    setSettings(loaded);
    setScreen(loaded.address && loaded.hasKey ? "albums" : "settings");
  }

  useEffect(() => {
    reload().catch((e) => {
      setError(e);
      setScreen("settings");
    });
    // Not worth a message: the next start checks again.
    invoke<Update | null>("check_update").then(setUpdate, () => {});
    const unlisten = getCurrentWindow().onCloseRequested(async (event) => {
      if (!uploading.current) return;
      const { closeText, closeTitle, closeYes, closeNo } = t.upload;
      const options = { title: closeTitle, kind: "warning", okLabel: closeYes, cancelLabel: closeNo } as const;
      if (!(await ask(closeText, options))) event.preventDefault();
    });
    return () => void unlisten.then((stop) => stop());
  }, []);

  // Otherwise a message above a long list would go unseen.
  useEffect(() => void content.current?.scrollTo(0, 0), [screen, error]);

  useEffect(() => {
    if (!ready || screen === "upload") return;
    const check = () =>
      invoke("check_connection").then(
        () => setOnline(true),
        () => setOnline(false),
      );
    void check();
    const timer = setInterval(check, 30_000);
    return () => clearInterval(timer);
  }, [ready, screen === "upload", settings.address]);

  // Work on a long album list should survive closing the window.
  useEffect(() => {
    if (!assignment || screen !== "albums") return;
    // Saving now would forget that an album was deleted, and with it the open question.
    if (Object.values(assignment.albums).some((album) => album.gone)) return;
    const timer = setTimeout(() => void invoke("save_plan", { plan: plan(assignment) }).catch(() => {}), 500);
    return () => clearTimeout(timer);
  }, [assignment, screen]);

  const canOpen = screen === "albums" && !busy && !updating;
  useEffect(() => {
    if (!canOpen) return;
    const unlisten = getCurrentWebview().onDragDropEvent(({ payload }) => {
      setDragging(payload.type === "enter" || payload.type === "over");
      if (payload.type !== "drop") return;
      if (payload.paths.length) void addFolders(payload.paths);
    });
    return () => void unlisten.then((stop) => stop());
  }, [canOpen, scan, assignment]);

  /** Runs one step with the shared busy and error display. */
  async function step(action: () => Promise<void>) {
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (e) {
      setError(e);
    } finally {
      setBusy(false);
    }
  }

  async function installUpdate() {
    setUpdating(true);
    setDownloaded(null);
    setError(null);
    try {
      const progress = new Channel<number>();
      progress.onmessage = setDownloaded;
      await invoke("install_update", { progress });
      // Still here, so the release is gone. Otherwise the app has restarted.
      setUpdate(null);
    } catch (e) {
      setError(e);
    } finally {
      setUpdating(false);
    }
  }

  async function read(paths: string[], keepChoices = false) {
    const found = await invoke<Scan>("scan_folders", { paths });
    const choices = keepChoices && scan && assignment ? carryOver(scan, assignment, found) : initial(found);
    setScanId((id) => id + 1);
    setScan(found);
    setAssignment(choices);
    setSettings((s) => ({ ...s, lastFolders: paths }));
    setOnline(true);
    return { found, choices };
  }

  // ponytail: reads all chosen folders again, scan only the new one if adding gets slow
  const openFolders = (paths: string[], keepChoices = false) =>
    step(async () => {
      await read(paths, keepChoices);
      setSummary(null);
      setScreen("albums");
    });

  const addFolders = (paths: string[]) => openFolders([...(scan?.roots ?? []), ...paths], true);

  function clear() {
    setScan(null);
    setAssignment(null);
    setSummary(null);
    setError(null);
    setScreen("albums");
  }

  function removeFolder(root: string) {
    const rest = scan!.roots.filter((r) => r !== root);
    if (rest.length) void openFolders(rest, true);
    else clear();
  }

  async function pickFolders() {
    const paths = await open({ directory: true, multiple: true, title: t.folder.chooseTitle });
    if (paths?.length) await addFolders(paths);
  }

  async function run(choices: Assignment) {
    setProgress(null);
    setStopping(false);
    setScreen("upload");
    uploading.current = true;
    try {
      const channel = new Channel<Progress>();
      channel.onmessage = setProgress;
      setSummary(await invoke<Summary>("start_upload", { plan: plan(choices), progress: channel }));
      setScreen("result");
    } catch (e) {
      setScreen("albums");
      throw e;
    } finally {
      uploading.current = false;
    }
  }

  const retry = () =>
    step(async () => {
      // Reads the folder again: files may be readable now or have changed.
      const { found, choices } = await read(scan!.roots);
      if (conflicts(choices, found.albums).size) setScreen("albums");
      else await run(choices);
    });

  function goTo(target: Step) {
    // The upload may have created albums, so the old list would be out of date.
    if (target === "albums" && summary) void openFolders(scan!.roots);
    else {
      setError(null);
      setScreen(target);
    }
  }

  const position = STEPS.indexOf(screen as Step);
  const reachable = (s: Step) =>
    ready && !busy && !updating && (s === "albums" || (s === "result" && !!summary));
  const finished = (s: Step) => (summary ? s !== "result" : position > STEPS.indexOf(s));

  return (
    <div className="app">
      <nav aria-label={document.title}>
        <ol>
          {STEPS.map((s) => {
            const Icon = finished(s) ? Check : ICONS[s];
            return (
              <li key={s}>
                <button
                  aria-current={screen === s ? "step" : undefined}
                  disabled={screen !== s && !reachable(s)}
                  onClick={() => screen !== s && goTo(s)}
                >
                  <Icon aria-hidden />
                  {t.steps[s]}
                </button>
              </li>
            );
          })}
        </ol>
        {ready && online !== null && screen !== "upload" && (
          <p className={online ? "server on" : "server off"} title={settings.address}>
            {online ? t.connected : t.notConnected}
          </p>
        )}
        {update && screen !== "upload" && (
          <div className="update" role="status">
            <p>{t.update.available(update.version)}</p>
            {update.notes && (
              <button onClick={() => setNews(true)}>
                <Sparkles aria-hidden />
                {t.update.news}
              </button>
            )}
            <button disabled={busy || updating} onClick={installUpdate}>
              {updating ? <LoaderCircle className="spin" aria-hidden /> : <Download aria-hidden />}
              {!updating
                ? t.update.install
                : downloaded === 100
                  ? t.update.installing
                  : t.update.downloading}
            </button>
            {updating && <progress max={100} value={downloaded ?? undefined} aria-label={t.update.downloading} />}
          </div>
        )}
        <button
          aria-current={screen === "settings" ? "page" : undefined}
          disabled={busy || updating || screen === "upload"}
          onClick={() => {
            setError(null);
            setScreen("settings");
          }}
        >
          <Settings2 aria-hidden />
          {t.settings}
        </button>
      </nav>

      {update && news && <News update={update} onClose={() => setNews(false)} />}

      <main ref={content} inert={updating}>
        {error !== null && (
          <p className="notice bad" role="alert">
            {message(error)}
          </p>
        )}
        {screen === "settings" && (
          <Setup
            settings={settings}
            first={!ready}
            busy={busy}
            onLanguage={(language) => {
              setSettings((s) => ({ ...s, language }));
              invoke("set_language", { language }).catch(setError);
            }}
            onSave={(address, key) =>
              step(async () => {
                await invoke("save_settings", { address, key });
                // Albums and supported file types belong to the old server.
                clear();
                await reload();
              })
            }
          />
        )}
        {screen === "albums" && dragging && (
          <div className="drop-over" aria-hidden>
            <FolderPlus />
            {scan ? t.folder.dropAdd : t.folder.dropNow}
          </div>
        )}
        {screen === "albums" && !scan && (
          <FolderScreen
            last={settings.lastFolders}
            busy={busy}
            onPick={pickFolders}
            onOpen={openFolders}
          />
        )}
        {screen === "albums" && scan && assignment && (
          <Albums
            key={scanId}
            scan={scan}
            assignment={assignment}
            onChange={setAssignment}
            onServerAlbums={(albums) => setScan({ ...scan, albums })}
            busy={busy}
            onAdd={pickFolders}
            onRemove={removeFolder}
            onClear={clear}
            onStart={() => step(() => run(assignment))}
          />
        )}
        {screen === "upload" && scan && assignment && (
          <Upload
            scan={scan}
            assignment={assignment}
            progress={progress}
            stopping={stopping}
            parallel={settings.parallel}
            maxParallel={settings.maxParallel}
            onParallel={(parallel) => {
              setSettings((s) => ({ ...s, parallel }));
              invoke("set_parallel", { count: parallel }).catch(setError);
            }}
            onStop={() => {
              setStopping(true);
              void invoke("stop_upload");
            }}
          />
        )}
        {screen === "result" && summary && (
          <Result summary={summary} busy={busy} onRetry={retry} onDone={clear} onError={setError} />
        )}
      </main>
    </div>
  );
}
