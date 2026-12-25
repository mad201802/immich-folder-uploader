import { type CSSProperties, useEffect, useMemo, useRef } from "react";
import { type Assignment, rows } from "../albums";
import { duration, size, t } from "../i18n";
import { type Progress, type Scan, STEPS } from "../types";
import { pickFrames, Strip } from "./Strip";

/** One file being read or sent. */
function FileRow({ file, sending }: { file: Progress["active"][number]; sending: boolean }) {
  const percent = file.size ? Math.floor(Math.min(1, file.moved / file.size) * 100) : 100;
  const seconds = file.speed ? Math.ceil(Math.max(0, file.size - file.moved) / file.speed) : 0;
  const left = seconds > 90 ? `${Math.ceil(seconds / 60)} min` : `${seconds} s`;
  return (
    <li>
      <span className="name" title={file.name}>
        {file.name}
      </span>
      <span>
        {/* Everything is handed over, but the server has not answered yet. */}
        {sending && percent === 100
          ? t.upload.processing
          : [`${percent} %`, `${size(file.speed)}/s`, ...(seconds ? [left] : [])].join(" · ")}
      </span>
      <progress max={100} value={percent} aria-label={file.name} />
    </li>
  );
}

export function Upload(props: {
  scan: Scan;
  assignment: Assignment;
  progress: Progress | null;
  stopping: boolean;
  parallel: number;
  maxParallel: number;
  onParallel: (count: number) => void;
  onStop: () => void;
}) {
  const { scan, assignment, progress: p } = props;
  const sheet = useMemo(() => {
    const cells = rows(assignment).filter((row) => row.mode !== "skip");
    return cells.map((row) => ({ ...row, frames: pickFrames(scan, row.folders) }));
  }, [scan, assignment]);
  /** Bytes before each folder. The Rust side counts every byte twice, for reading and sending. */
  const before = useMemo(() => {
    let sum = 0;
    return scan.folders.map((f, i) => {
      const start = sum;
      if (assignment.places[i] !== "skip") sum += f.bytes * 2;
      return start;
    });
  }, [scan, assignment]);

  function filled(folders: number[]) {
    if (!p) return 0;
    let done = 0;
    let total = 0;
    for (const i of folders) {
      const bytes = scan.folders[i].bytes * 2;
      total += bytes;
      if (i < p.folder) done += bytes;
      else if (i === p.folder) done += Math.min(bytes, Math.max(0, p.done - before[i]));
    }
    return total ? done / total : 0;
  }

  const percent = p?.total ? (p.done / p.total) * 100 : 0;
  const active = p ? sheet.findIndex((row) => row.folders.includes(p.folder)) : -1;
  const activeCell = useRef<HTMLLIElement>(null);
  useEffect(() => void activeCell.current?.scrollIntoView({ block: "nearest" }), [active]);

  /** Room for all uploads, so the page does not jump when their number changes. */
  const most = Math.max(props.parallel, p?.active.length ?? 0);
  const columns = Math.min(2, most);
  const moving = p?.step === "reading" || p?.step === "sending" ? p.step : null;

  return (
    <section className="upload" style={{ "--columns": columns, "--lines": Math.ceil(most / columns) } as CSSProperties}>
      <header>
        <h1>{t.upload.title}</h1>
        <div className="status">
          <strong>{Math.floor(percent)} %</strong>
          <span>{!p ? t.upload.preparing : p.offline ? t.upload.leftOffline : p.eta ? duration(p.eta) : t.upload.leftUnknown}</span>
          <label>
            {t.upload.parallel}
            <select value={props.parallel} onChange={(e) => props.onParallel(Number(e.target.value))}>
              {Array.from({ length: props.maxParallel }, (_, i) => (
                <option key={i}>{i + 1}</option>
              ))}
            </select>
          </label>
          <button onClick={props.onStop} disabled={props.stopping}>
            {props.stopping ? t.upload.stopping : t.upload.stop}
          </button>
        </div>
        <progress max={100} value={percent} aria-label={t.upload.progress} />
        {p?.offline ? (
          <p className="notice warn" role="status">
            {t.upload.offline}
          </p>
        ) : (
          <>
            <div className="steps">
              <ol>
                {STEPS.map((step) => (
                  <li key={step} aria-current={p?.step === step ? "step" : undefined}>
                    {t.upload.steps[step]}
                  </li>
                ))}
              </ol>
              {p && moving && <span>{size(p.speed)}/s</span>}
            </div>
            <ul className="current">
              {p?.active.map((file) => <FileRow key={file.name} file={file} sending={p.step === "sending"} />)}
              {p && !p.active.length && <li className="note">{moving ? p.file : t.upload.notes[p.step as keyof typeof t.upload.notes]}</li>}
            </ul>
          </>
        )}
      </header>
      <ul className="sheet">
        {sheet.map((row, i) => (
          <li key={row.key} ref={i === active ? activeCell : undefined} data-active={i === active || undefined}>
            <Strip paths={row.frames} filled={filled(row.folders)} />
            <span>{row.album?.name ?? scan.folders[row.folders[0]].parts.join(" / ")}</span>
          </li>
        ))}
      </ul>
      <p className="keep-on">{t.upload.keepOn}</p>
    </section>
  );
}
