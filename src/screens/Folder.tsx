import { FolderOpen, LoaderCircle } from "lucide-react";
import { t } from "../i18n";

const SHOWN = 4;

export function FolderScreen(props: {
  last: string[];
  busy: boolean;
  onPick: () => void;
  onOpen: (paths: string[]) => void;
}) {
  const { last, busy } = props;
  return (
    <section className="folder">
      <h1>{t.folder.title}</h1>
      <p>{t.folder.note}</p>
      <div className="drop">
        {busy ? (
          <>
            <LoaderCircle className="spin" aria-hidden />
            <p role="status">{t.folder.scanning}</p>
          </>
        ) : (
          <>
            <FolderOpen aria-hidden />
            <p>{t.folder.drop}</p>
            <button className={last.length ? "" : "primary"} onClick={props.onPick}>
              {t.folder.choose}
            </button>
            <small>{t.folder.several}</small>
          </>
        )}
      </div>
      {last.length > 0 && !busy && (
        <div className="last">
          <div>
            <strong>{t.folder.last(last.length)}</strong>
            {last.slice(0, SHOWN).map((path) => (
              <span key={path} className="path">
                {path}
              </span>
            ))}
            {last.length > SHOWN && <span className="path">{t.result.more(last.length - SHOWN)}</span>}
          </div>
          <button className="primary" onClick={() => props.onOpen(last)}>
            {t.folder.open}
          </button>
        </div>
      )}
    </section>
  );
}
