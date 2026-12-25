import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Plus } from "lucide-react";
import { message, t } from "../i18n";
import type { ServerAlbum } from "../types";

/** Chooses an album in Immich or a planned one, or names a new one. Loads the list anew each time it opens. */
export function Picker(props: {
  folders: number;
  search: string;
  /** New albums in the list that do not exist in Immich yet. */
  planned: { key: string; name: string; folders: number }[];
  onLoaded: (albums: ServerAlbum[]) => void;
  onPick: (album: ServerAlbum) => void;
  onJoin: (key: string) => void;
  onCreate: (name: string) => void;
  onClose: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [albums, setAlbums] = useState<ServerAlbum[] | null>(null);
  const [error, setError] = useState<unknown>(null);
  const [search, setSearch] = useState(props.search);

  useEffect(() => {
    dialog.current?.showModal();
    invoke<ServerAlbum[]>("list_albums").then((list) => {
      setAlbums(list);
      props.onLoaded(list);
    }, setError);
  }, []);

  const name = search.trim();
  const find = <T extends { name: string }>(list: T[]) =>
    list
      .filter((a) => a.name.toLowerCase().includes(name.toLowerCase()))
      .sort((a, b) => a.name.localeCompare(b.name, t.code, { numeric: true }));
  const planned = find(props.planned);
  const shown = find(albums ?? []);
  const loading = !albums && error === null;
  // Not while loading, because the name may turn out to be taken.
  const canCreate = !!name && !loading && ![...planned, ...shown].some((a) => a.name.trim() === name);

  return (
    <dialog ref={dialog} onClose={props.onClose} aria-labelledby="picker-title">
      <h2 id="picker-title">{t.picker.title}</h2>
      <p>{t.picker.into(props.folders)}</p>
      <input
        type="search"
        autoFocus
        value={search}
        onChange={(e) => setSearch(e.target.value)}
        placeholder={t.picker.search}
        aria-label={t.picker.search}
      />
      {error !== null && (
        <p className="notice bad" role="alert">
          {message(error)}
        </p>
      )}
      {canCreate && (
        <button onClick={() => props.onCreate(name)}>
          <Plus aria-hidden />
          {t.picker.create(name)}
        </button>
      )}
      {loading && <p role="status">{t.picker.loading}</p>}
      {albums && !canCreate && !shown.length && !planned.length && <p>{t.picker.none}</p>}
      <ul>
        {planned.map((album) => (
          <li key={album.key}>
            <button onClick={() => props.onJoin(album.key)}>
              <span>{album.name}</span>
              <small>{t.picker.planned(album.folders)}</small>
            </button>
          </li>
        ))}
        {shown.map((album) => (
          <li key={album.id}>
            <button onClick={() => props.onPick(album)}>
              <span>{album.name}</span>
              <small>
                {t.files(album.count)}
                {album.shared && `, ${t.albums.shared}`}
              </small>
            </button>
          </li>
        ))}
      </ul>
      <button className="close" onClick={() => dialog.current?.close()}>
        {t.cancel}
      </button>
    </dialog>
  );
}
