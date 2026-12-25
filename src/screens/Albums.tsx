import { useState } from "react";
import { FolderPlus, Link2, Search, TriangleAlert, Undo2, X } from "lucide-react";
import * as A from "../albums";
import { size, t } from "../i18n";
import type { Scan, ServerAlbum } from "../types";
import { Issues, typeSummary } from "./Issues";
import { Picker } from "./Picker";
import { pickFrames, Strip } from "./Strip";

type Filter = "all" | "attention" | "none" | "skip";
type Mode = "new" | "existing" | "none" | "skip";

export function Albums(props: {
  scan: Scan;
  assignment: A.Assignment;
  onChange: (a: A.Assignment) => void;
  onServerAlbums: (albums: ServerAlbum[]) => void;
  busy: boolean;
  onAdd: () => void;
  onRemove: (root: string) => void;
  onClear: () => void;
  onStart: () => void;
}) {
  const { scan, assignment } = props;
  const [previous, setPrevious] = useState<A.Assignment | null>(null);
  const [search, setSearch] = useState("");
  const [chosenFilter, setFilter] = useState<Filter>("all");
  /** Folder positions, because rows come and go with every change. */
  const [selected, setSelected] = useState<ReadonlySet<number>>(new Set());
  const [anchor, setAnchor] = useState("");
  /** The row being renamed stays visible even if it no longer matches the filter. */
  const [editing, setEditing] = useState("");
  const [picking, setPicking] = useState<{ folders: number[]; search: string } | null>(null);

  if (!scan.folders.length) {
    return (
      <section>
        <h1>{t.albums.empty}</h1>
        <p>{t.albums.emptyNote}</p>
        <Sources {...props} />
        <Skipped scan={scan} />
      </section>
    );
  }

  const rows = A.rows(assignment);
  const conflicts = A.conflicts(assignment, scan.albums);
  // Once everything is settled that filter would only show an empty list.
  const filter = chosenFilter === "attention" && !conflicts.size ? "all" : chosenFilter;
  const albumOf = (row: A.Row) => scan.albums.find((s) => s.id === row.album?.id);
  const pathOf = (i: number) => scan.folders[i].parts.join(" / ");
  const nameOf = (row: A.Row) => row.album?.name.trim() || pathOf(row.folders[0]);

  const wanted = search.trim().toLowerCase();
  const shown = rows.filter((row) => {
    if (row.key === editing) return true;
    if (filter === "attention" && !conflicts.has(row.key)) return false;
    if ((filter === "none" || filter === "skip") && row.mode !== filter) return false;
    const texts = [row.album?.name ?? "", ...row.folders.map(pathOf)];
    return !wanted || texts.some((text) => text.toLowerCase().includes(wanted));
  });
  // Only what is visible, so a bulk action never hits hidden rows.
  const active = shown.filter((row) => row.folders.every((i) => selected.has(i)));
  const activeFolders = active.flatMap((row) => row.folders);

  function change(next: A.Assignment) {
    setPrevious(assignment);
    props.onChange(next);
  }

  function apply(folders: number[], mode: Mode) {
    if (mode === "existing") return setPicking({ folders, search: "" });
    change(mode === "new" ? A.separateAlbums(assignment, folders, scan) : A.setMode(assignment, folders, mode));
    setSelected(new Set());
  }

  function toggle(rowsToSet: A.Row[], on: boolean) {
    const next = new Set(selected);
    for (const i of rowsToSet.flatMap((row) => row.folders)) on ? next.add(i) : next.delete(i);
    setSelected(next);
  }

  /** With Shift, everything between the last clicked row and this one follows. */
  function click(row: A.Row, on: boolean, shift: boolean) {
    const [from, to] = [shown.findIndex((r) => r.key === anchor), shown.indexOf(row)].sort((x, y) => x - y);
    toggle(shift && from >= 0 ? shown.slice(from, to + 1) : [row], on);
    setAnchor(row.key);
  }

  function useNamesake(row: A.Row) {
    const found = A.namesakes(row.album!.name, scan.albums);
    if (found.length === 1) change(A.link(assignment, row.folders, found[0]));
    else setPicking({ folders: row.folders, search: row.album!.name.trim() });
  }

  /** Applies what was decided in the album chooser. */
  function settle(next: A.Assignment) {
    change(next);
    setSelected(new Set());
    setPicking(null);
  }

  /** New albums the given folders could join. */
  const planned = (folders: number[]) =>
    rows.flatMap(({ key, album, folders: members }) =>
      album && !album.id && !album.gone && album.name.trim() && members.join() !== folders.join()
        ? [{ key, name: album.name, folders: members.length }]
        : [],
    );

  const kept = scan.folders.filter((_, i) => assignment.places[i] !== "skip");
  const files = kept.reduce((sum, f) => sum + f.count, 0);
  const bytes = kept.reduce((sum, f) => sum + f.bytes, 0);
  const depth = Math.min(3, Math.max(...scan.folders.map((f) => f.parts.length)) - 1);
  const linkable = [...conflicts].some(
    ([key, c]) => c === "exists" && A.namesakes(assignment.albums[key].name, scan.albums).length === 1,
  );

  return (
    <section className="albums" inert={props.busy}>
      <header>
        <div>
          <h1>{t.albums.title}</h1>
          <p>{t.albums.total(kept.length, files, size(bytes))}</p>
        </div>
        <label className="search">
          <Search aria-hidden />
          <input
            type="search"
            value={search}
            onChange={(e) => {
              setSearch(e.target.value);
              setEditing("");
            }}
            placeholder={t.albums.search}
            aria-label={t.albums.search}
          />
        </label>
      </header>
      <Sources {...props} />

      <div className="tools">
        <input
          type="checkbox"
          aria-label={t.albums.selectAll}
          title={t.albums.selectAll}
          checked={shown.length > 0 && active.length === shown.length}
          onChange={(e) => toggle(shown, e.target.checked)}
        />
        {depth > 0 && (
          <label>
            {t.albums.level}
            <select
              value=""
              onChange={(e) => {
                change(A.byLevel(assignment, Number(e.target.value), scan));
                setSelected(new Set());
              }}
            >
              <option value="" disabled hidden>
                {t.albums.levelPick}
              </option>
              <option value={999}>{t.albums.levelAll}</option>
              {t.albums.levelNames.slice(0, depth).map((name, i) => (
                <option key={name} value={i + 1}>
                  {name}
                </option>
              ))}
            </select>
          </label>
        )}
        <label>
          {t.albums.show}
          <select value={filter} onChange={(e) => {
              setFilter(e.target.value as Filter);
              setEditing("");
            }}>
            {Object.entries(t.albums.filters).map(([key, name]) => (
              <option key={key} value={key}>
                {name}
              </option>
            ))}
          </select>
        </label>
        <button
          className="quiet"
          disabled={!previous}
          onClick={() => {
            props.onChange(previous!);
            setPrevious(null);
            setSelected(new Set());
          }}
        >
          <Undo2 aria-hidden />
          {t.albums.undo}
        </button>
      </div>

      {conflicts.size > 0 && (
        <div className="notice warn" role="status">
          <TriangleAlert aria-hidden />
          <span>{t.albums.attention(conflicts.size)}</span>
          {filter !== "attention" && <button onClick={() => setFilter("attention")}>{t.albums.showThem}</button>}
          {linkable && (
            <button onClick={() => change(A.linkNamesakes(assignment, scan.albums))}>{t.albums.useAll}</button>
          )}
        </div>
      )}

      {!shown.length && <p>{t.albums.nothing}</p>}
      <ul className="rows">
        {shown.map((row) => {
          const conflict = conflicts.get(row.key);
          const existing = albumOf(row);
          const name = nameOf(row);
          const album = row.album;
          return (
            <li key={row.key} data-mode={row.mode} data-conflict={conflict}>
              <input
                type="checkbox"
                checked={row.folders.every((i) => selected.has(i))}
                // Shift would also select the text in between.
                onMouseDown={(e) => e.shiftKey && e.preventDefault()}
                onChange={(e) => click(row, e.target.checked, (e.nativeEvent as MouseEvent).shiftKey)}
                title={t.albums.range}
                aria-label={t.albums.select(name)}
              />
              <Strip paths={pickFrames(scan, row.folders)} />
              <div className="what">
                {album && !album.id && (
                  <input
                    value={album.name}
                    onFocus={() => setEditing(row.key)}
                    onChange={(e) => {
                      // Undo would otherwise throw away the typed name as well.
                      setPrevious(null);
                      props.onChange(A.update(assignment, album.key, { name: e.target.value, separate: false }));
                    }}
                    aria-label={t.albums.nameFor(pathOf(row.folders[0]))}
                    aria-invalid={!!conflict}
                  />
                )}
                {album?.id && (
                  <strong>
                    <Link2 aria-hidden />
                    {album.name}
                    <button className="quiet" onClick={() => apply(row.folders, "existing")}>
                      {t.albums.change}
                    </button>
                  </strong>
                )}
                {!album && <strong>{pathOf(row.folders[0])}</strong>}
                {album?.id && (
                  <small>
                    {t.albums.linked(existing?.count ?? 0)}
                    {existing?.shared && `, ${t.albums.shared}`}
                  </small>
                )}
                {!album && <small>{row.mode === "none" ? t.albums.none : t.albums.skip}</small>}
                {row.folders.length > 1 ? (
                  <details>
                    <summary>{t.folders(row.folders.length)}</summary>
                    <ul>
                      {row.folders.map((i) => (
                        <li key={i}>
                          <span className="path">{pathOf(i)}</span>
                          <button
                            className="quiet"
                            aria-label={`${t.albums.detach}: ${pathOf(i)}`}
                            onClick={() => change(A.separateAlbums(assignment, [i], scan))}
                          >
                            <X aria-hidden />
                            {t.albums.detach}
                          </button>
                        </li>
                      ))}
                    </ul>
                  </details>
                ) : (
                  album && album.name !== scan.folders[row.folders[0]].parts.join(" - ") && (
                    <small className="path">{pathOf(row.folders[0])}</small>
                  )
                )}
                {album && conflict && (
                  <p className="conflict">
                    <span>{t.albums.conflicts[conflict]}</span>
                    {conflict === "gone" && (
                      <button onClick={() => change(A.update(assignment, album.key, { gone: false }))}>
                        {t.albums.makeNew}
                      </button>
                    )}
                    {conflict === "duplicate" && (
                      <button onClick={() => change(A.mergeSameName(assignment, album.key))}>{t.albums.merge}</button>
                    )}
                    {conflict === "exists" && (
                      <>
                        <button onClick={() => useNamesake(row)}>{t.albums.useExisting}</button>
                        <button onClick={() => change(A.update(assignment, album.key, { separate: true }))}>
                          {t.albums.separate}
                        </button>
                      </>
                    )}
                  </p>
                )}
              </div>
              <span className="meta">
                {t.files(row.folders.reduce((sum, i) => sum + scan.folders[i].count, 0))}
                <br />
                {size(row.folders.reduce((sum, i) => sum + scan.folders[i].bytes, 0))}
              </span>
              <ModeSelect
                label={t.albums.modeFor(name)}
                value={album ? (album.id ? "existing" : "new") : (row.mode as "none" | "skip")}
                onChange={(mode) => apply(row.folders, mode)}
              />
            </li>
          );
        })}
      </ul>
      <Skipped scan={scan} />

      <footer>
        {active.length > 0 && (
          <div className="bulk">
            <strong>{t.albums.selected(active.length)}</strong>
            {activeFolders.length > 1 && (
              <button
                onClick={() => {
                  change(A.group(assignment, activeFolders, scan));
                  setSelected(new Set());
                }}
              >
                {t.albums.group}
              </button>
            )}
            {(["existing", "new", "none", "skip"] as const).map((mode) => (
              <button key={mode} onClick={() => apply(activeFolders, mode)}>
                {t.albums.modes[mode]}
              </button>
            ))}
          </div>
        )}
        <div className="actions">
          {!kept.length && <span>{t.albums.nothingToDo}</span>}
          <button className="primary" onClick={props.onStart} disabled={conflicts.size > 0 || !kept.length}>
            {t.albums.start}
          </button>
        </div>
      </footer>

      {picking && (
        <Picker
          folders={picking.folders.length}
          search={picking.search}
          onLoaded={props.onServerAlbums}
          onClose={() => setPicking(null)}
          planned={planned(picking.folders)}
          onPick={(album) => settle(A.link(assignment, picking.folders, album))}
          onJoin={(key) => settle(A.join(assignment, picking.folders, key))}
          onCreate={(name) => settle(A.create(assignment, picking.folders, name, scan))}
        />
      )}
    </section>
  );
}

/** The chosen folders, and the way to add more. */
function Sources(props: {
  scan: Scan;
  busy: boolean;
  onAdd: () => void;
  onRemove: (root: string) => void;
  onClear: () => void;
}) {
  const { roots } = props.scan;
  return (
    <div className="sources">
      <button onClick={props.onAdd} disabled={props.busy}>
        <FolderPlus aria-hidden />
        {t.albums.add}
      </button>
      <ul>
        {roots.map((root) => (
          <li key={root} title={root}>
            {root.split(/[\\/]/).filter(Boolean).at(-1) ?? root}
            <button className="quiet" aria-label={t.albums.remove(root)} onClick={() => props.onRemove(root)}>
              <X aria-hidden />
            </button>
          </li>
        ))}
      </ul>
      {roots.length > 1 && (
        <button className="quiet" onClick={props.onClear}>
          {t.albums.removeAll}
        </button>
      )}
      {props.busy && <span role="status">{t.result.scanning}</span>}
    </div>
  );
}

function ModeSelect(props: { label: string; value: Mode; onChange: (mode: Mode) => void }) {
  return (
    <select
      className="mode"
      aria-label={props.label}
      value={props.value}
      onChange={(e) => props.onChange(e.target.value as Mode)}
    >
      {Object.entries(t.albums.modes).map(([mode, name]) => (
        <option key={mode} value={mode}>
          {mode === "existing" && props.value === mode ? t.albums.inImmich : name}
        </option>
      ))}
    </select>
  );
}

function Skipped({ scan }: { scan: Scan }) {
  const types = typeSummary(scan.unsupported.map((i) => i.path));
  return (
    <>
      <Issues title={t.albums.unsupported} items={scan.unsupported} extra={types} />
      <Issues title={t.albums.unreadable} items={scan.unreadable} />
    </>
  );
}
