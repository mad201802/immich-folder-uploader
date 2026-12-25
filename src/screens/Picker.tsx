import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { message, t } from "../i18n";
import type { ServerAlbum } from "../types";

/** Chooses one of the albums in Immich. Loads the list anew each time it opens. */
export function Picker(props: {
  folders: number;
  search: string;
  onLoaded: (albums: ServerAlbum[]) => void;
  onPick: (album: ServerAlbum) => void;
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

  const wanted = search.trim().toLowerCase();
  const shown = albums
    ?.filter((a) => a.name.toLowerCase().includes(wanted))
    .sort((a, b) => a.name.localeCompare(b.name, t.code, { numeric: true }));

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
      {!albums && error === null && <p role="status">{t.picker.loading}</p>}
      {shown && !shown.length && <p>{t.picker.none}</p>}
      <ul>
        {shown?.map((album) => (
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
