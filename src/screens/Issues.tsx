import type { ReactNode } from "react";
import { message, t } from "../i18n";
import type { Msg } from "../types";

const SHOWN = 500;

/** "12 .txt, 3 .dv" tells at a glance whether the files matter. */
export function typeSummary(paths: string[]) {
  const counts = new Map<string, number>();
  for (const path of paths) {
    const ext = /[^/\\](\.[^./\\]+)$/.exec(path)?.[1].toLowerCase() ?? t.result.noExtension;
    counts.set(ext, (counts.get(ext) ?? 0) + 1);
  }
  const sorted = [...counts].sort((a, b) => b[1] - a[1]);
  const text = sorted.slice(0, 5).map(([ext, count]) => `${t.number(count)} ${ext}`);
  return text.join(", ") + (sorted.length > 5 ? " …" : "");
}

export function Issues(props: {
  title: string;
  items: { path: string; reason?: Msg | string }[];
  extra?: string;
  children?: ReactNode;
}) {
  const { title, items, extra, children } = props;
  if (!items.length) return null;
  return (
    <details className="issues">
      <summary>
        <b>{t.number(items.length)}</b> {title}
        {extra && <span> ({extra})</span>}
      </summary>
      {children && <p>{children}</p>}
      <ul>
        {items.slice(0, SHOWN).map((item, i) => (
          <li key={i}>
            <span className="path">{item.path}</span>
            {item.reason && <small>{message(item.reason)}</small>}
          </li>
        ))}
      </ul>
      {items.length > SHOWN && <p>{t.result.more(items.length - SHOWN)}</p>}
    </details>
  );
}
