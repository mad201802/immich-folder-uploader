import { useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { Film } from "lucide-react";
import type { Scan } from "../types";

const FRAMES = 3;

/** One preview from each folder in turn, so a group shows all of its parts. */
export function pickFrames(scan: Scan, folders: number[]) {
  const result: string[] = [];
  for (let round = 0; round < FRAMES; round++)
    for (const i of folders) {
      const path = scan.folders[i].previews[round];
      if (path && result.length < FRAMES) result.push(path);
    }
  return result;
}

/** A strip of the album's own photos. `filled` (0 to 1) shows how much is uploaded. */
export function Strip({ paths, filled }: { paths: string[]; filled?: number }) {
  const [broken, setBroken] = useState<string[]>([]);
  const shown = paths.filter((p) => !broken.includes(p));
  const frames = (layer: string) => (
    <span className={layer}>
      {shown.map((path) => (
        <img
          key={path}
          src={convertFileSrc(path)}
          alt=""
          loading="lazy"
          decoding="async"
          draggable={false}
          onError={() => setBroken((b) => [...b, path])}
        />
      ))}
      {!shown.length && <Film />}
    </span>
  );
  return (
    <span className="strip" aria-hidden>
      {frames(filled === undefined ? "print" : "print faded")}
      {!!filled && (
        <span className="developed" style={{ clipPath: `inset(0 ${(1 - filled) * 100}% 0 0)` }}>
          {frames("print")}
        </span>
      )}
    </span>
  );
}
