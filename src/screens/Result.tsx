import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { CircleCheck, TriangleAlert } from "lucide-react";
import { message, t } from "../i18n";
import type { Summary } from "../types";
import { Issues, typeSummary } from "./Issues";

function headline(s: Summary) {
  if (s.allSafe) return s.skipped.length ? t.result.selectedSafe : t.result.allSafe;
  const missing = s.pending + s.failed.length + s.unsupported.length + s.trashed.length;
  return missing ? t.result.missing(missing) : t.result.albumsIncomplete;
}

function csv(s: Summary) {
  const r = t.result;
  const cell = (text: string) => `"${text.replaceAll('"', '""')}"`;
  const lines = [
    [r.csv.status, r.csv.path, r.csv.reason],
    ...s.failed.map((i) => [r.failed, i.path, message(i.reason)]),
    ...s.unsupported.map((i) => [r.unsupported, i.path, message(i.reason)]),
    ...s.trashed.map((path) => [r.trashed, path, ""]),
    ...s.albumErrors.map((i) => [r.albumErrors, i.path, message(i.reason)]),
    ...s.skipped.map((f) => [r.skipped, f.path, t.files(f.files)]),
    ...s.uploaded.map((path) => [r.uploaded, path, ""]),
    ...s.existing.map((path) => [r.existing, path, ""]),
  ];
  // Excel only recognises UTF-8 with the leading mark.
  return "\uFEFF" + lines.map((line) => line.map(cell).join(r.csv.separator)).join("\r\n") + "\r\n";
}

export function Result(props: {
  summary: Summary;
  busy: boolean;
  onRetry: () => void;
  onDone: () => void;
  onError: (error: unknown) => void;
}) {
  const { summary: s, busy } = props;
  const [exported, setExported] = useState(false);
  const again = s.stopped || s.error || s.failed.length > 0 || s.albumErrors.length > 0 || s.pending > 0;
  const plain = (paths: string[]) => paths.map((path) => ({ path }));
  const Icon = s.allSafe ? CircleCheck : TriangleAlert;

  async function save() {
    props.onError(null);
    try {
      setExported(await invoke<boolean>("export_result", { text: csv(s), fileName: t.result.exportName }));
    } catch (e) {
      props.onError(e);
    }
  }

  return (
    <section className="result">
      <div className={s.allSafe ? "verdict good" : "verdict warn"}>
        <Icon aria-hidden />
        <div>
          <h1>{headline(s)}</h1>
          {s.error && <p>{message(s.error)}</p>}
          {s.stopped && <p>{t.result.stopped}</p>}
          {s.skipped.length > 0 && <p>{t.result.leftOut(s.skipped.length)}</p>}
          {!s.allSafe && <p>{t.result.keepDisk}</p>}
        </div>
      </div>
      <div className="lists">
        <Issues title={t.result.failed} items={s.failed} />
        {s.pending > 0 && (
          <p className="issues">
            <b>{t.number(s.pending)}</b> {t.result.pending}
          </p>
        )}
        <Issues
          title={t.result.unsupported}
          items={s.unsupported}
          extra={typeSummary(s.unsupported.map((i) => i.path))}
        />
        <Issues title={t.result.trashed} items={plain(s.trashed)}>
          {t.result.trashedNote}
        </Issues>
        <Issues title={t.result.albumErrors} items={s.albumErrors} />
        <Issues title={t.result.skipped} items={s.skipped.map((f) => ({ path: `${f.path} (${t.files(f.files)})` }))} />
        <Issues title={t.result.uploaded} items={plain(s.uploaded)} />
        <Issues title={t.result.existing} items={plain(s.existing)} />
      </div>
      <footer>
        <div className="actions">
          {exported && <span role="status">{t.result.exported}</span>}
          <button disabled={busy} onClick={save}>
            {t.result.export}
          </button>
          <button className={again ? "" : "primary"} disabled={busy} onClick={props.onDone}>
            {t.result.done}
          </button>
          {again && (
            <button className="primary" disabled={busy} onClick={props.onRetry}>
              {busy ? t.result.scanning : s.stopped ? t.result.resume : t.result.retry}
            </button>
          )}
        </div>
      </footer>
    </section>
  );
}
