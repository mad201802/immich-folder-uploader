import { useEffect, useRef } from "react";
import { t } from "../i18n";
import type { Update } from "../types";

/** What the developer wrote about a new version. */
export function News({ update, onClose }: { update: Update; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => dialog.current?.showModal(), []);
  return (
    <dialog ref={dialog} onClose={onClose} aria-labelledby="news-title">
      <h2 id="news-title">{t.update.newsTitle(update.version)}</h2>
      <p className="news">{update.notes}</p>
      <button className="close" autoFocus onClick={() => dialog.current?.close()}>
        {t.update.close}
      </button>
    </dialog>
  );
}
