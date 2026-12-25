/** Which folder goes where. Pure functions, no UI. */
import type { Folder, Scan, ServerAlbum } from "./types";

export type Album = {
  key: string;
  name: string;
  /** Set for an album that already exists in Immich. */
  id: string | null;
  /** It was deleted in Immich since the last run. */
  gone?: boolean;
  /** The user wants a new album although the name is taken. */
  separate?: boolean;
};
/** An album key, or one of the two words. Keys contain a colon, so they cannot clash. */
export type Place = string | "none" | "skip";
export type Assignment = { albums: Record<string, Album>; places: Place[] };
export type Row = { key: string; mode: "album" | "none" | "skip"; album: Album | null; folders: number[] };
export type Conflict = "gone" | "empty" | "duplicate" | "exists";

export const proposedName = (folder: Folder) => folder.parts.join(" - ");

const isAlbum = (place: Place) => place !== "none" && place !== "skip";
const linked = (a: ServerAlbum): Album => ({ key: `id:${a.id}`, name: a.name, id: a.id });

function freeKey(taken: Record<string, Album>, folder: Folder) {
  let key = `new:${folder.path}`;
  while (taken[key]) key += "+";
  return key;
}

/** Replaces some places and forgets albums nobody uses any more. */
function place(a: Assignment, albums: Record<string, Album>, changes: Map<number, Place>): Assignment {
  const places = a.places.map((old, i) => changes.get(i) ?? old);
  const used = new Set(places);
  return { places, albums: Object.fromEntries(Object.entries(albums).filter(([key]) => used.has(key))) };
}

/** Restores the last choices for known folders and proposes one album for each new one. */
export function initial(scan: Scan): Assignment {
  const albums: Record<string, Album> = {};
  const places = scan.folders.map((folder): Place => {
    const m = folder.memory;
    if (m && m.mode !== "album") return m.mode;
    const existing = m?.albumId ? scan.albums.find((s) => s.id === m.albumId) : undefined;
    const album: Album = existing
      ? linked(existing)
      : {
          key: m?.group ? `new:${m.group.replace(/^(new|id):/, "")}` : `new:${folder.path}`,
          name: m ? m.name : proposedName(folder),
          id: null,
          gone: !!m?.albumId,
        };
    albums[album.key] ??= album;
    return album.key;
  });
  return { albums, places };
}

/** Keeps the choices made so far when folders are added or removed. */
export function carryOver(before: Scan, a: Assignment, scan: Scan): Assignment {
  const old = new Map(before.folders.map((folder, i) => [folder.path, i]));
  const fresh = initial(scan);
  const albums = { ...fresh.albums, ...a.albums };
  const changes = new Map<number, Place>();
  scan.folders.forEach((folder, i) => {
    const known = old.get(folder.path);
    if (known === undefined) return;
    const key = a.places[known];
    changes.set(i, key);
    // A second chosen folder makes proposed names longer. Typed names stay.
    if (albums[key]?.id === null && albums[key].name === proposedName(before.folders[known]))
      albums[key] = { ...albums[key], name: proposedName(folder) };
  });
  return place(fresh, albums, changes);
}

export function rows(a: Assignment): Row[] {
  const byAlbum = new Map<string, Row>();
  const result: Row[] = [];
  a.places.forEach((p, i) => {
    if (!isAlbum(p)) {
      result.push({ key: `${p}:${i}`, mode: p as "none" | "skip", album: null, folders: [i] });
      return;
    }
    const known = byAlbum.get(p);
    if (known) {
      known.folders.push(i);
      return;
    }
    const row: Row = { key: p, mode: "album", album: a.albums[p], folders: [i] };
    byAlbum.set(p, row);
    result.push(row);
  });
  return result;
}

export const setMode = (a: Assignment, folders: number[], mode: "none" | "skip") =>
  place(a, a.albums, new Map(folders.map((i) => [i, mode])));

/** Every given folder gets a new album of its own. */
export function separateAlbums(a: Assignment, folders: number[], scan: Scan): Assignment {
  const albums = { ...a.albums };
  const changes = new Map<number, Place>();
  for (const i of folders) {
    const key = freeKey(albums, scan.folders[i]);
    albums[key] = { key, name: proposedName(scan.folders[i]), id: null };
    changes.set(i, key);
  }
  return place(a, albums, changes);
}

/** The path all folders have in common, e.g. 2004 / Lake house for its days 1 and 2. */
function commonParts(folders: Folder[]) {
  const [first, ...rest] = folders.map((f) => f.parts);
  const end = first.findIndex((part, i) => rest.some((parts) => parts[i] !== part));
  return end < 0 ? first : first.slice(0, end);
}

/** All given folders share one new album. A name the user typed wins over a proposed one. */
export function group(a: Assignment, folders: number[], scan: Scan): Assignment {
  const members = folders.map((i) => scan.folders[i]);
  const typed = folders
    .map((i) => ({ album: a.albums[a.places[i]], proposed: proposedName(scan.folders[i]) }))
    .find(({ album, proposed }) => album && !album.id && album.name.trim() && album.name !== proposed)?.album.name;
  const name = typed ?? (commonParts(members).join(" - ") || proposedName(members[0]));
  const key = freeKey(a.albums, members[0]);
  const albums = { ...a.albums, [key]: { key, name, id: null } };
  return place(a, albums, new Map(folders.map((i) => [i, key])));
}

export function link(a: Assignment, folders: number[], target: ServerAlbum): Assignment {
  const album = linked(target);
  return place(a, { ...a.albums, [album.key]: album }, new Map(folders.map((i) => [i, album.key])));
}

/** All given folders go into one new album with this name. */
export function create(a: Assignment, folders: number[], name: string, scan: Scan): Assignment {
  const key = freeKey(a.albums, scan.folders[folders[0]]);
  return join({ ...a, albums: { ...a.albums, [key]: { key, name: name.trim(), id: null } } }, folders, key);
}

/** Moves folders into an album that is already in the list. */
export const join = (a: Assignment, folders: number[], key: string) =>
  place(a, a.albums, new Map(folders.map((i) => [i, key])));

/**
 * One album per folder at the given depth. Folders that are skipped, loose or in an
 * Immich album were put there on purpose and stay.
 */
export function byLevel(a: Assignment, level: number, scan: Scan): Assignment {
  const albums = Object.fromEntries(Object.entries(a.albums).filter(([, album]) => album.id));
  const keys = new Map<string, string>();
  const changes = new Map<number, Place>();
  a.places.forEach((p, i) => {
    if (!isAlbum(p) || a.albums[p].id) return;
    const parts = scan.folders[i].parts.slice(0, level);
    const branch = parts.join("\0");
    let key = keys.get(branch);
    if (!key) {
      key = freeKey(albums, scan.folders[i]);
      keys.set(branch, key);
      albums[key] = { key, name: parts.join(" - "), id: null };
    }
    changes.set(i, key);
  });
  return place(a, albums, changes);
}

export const update = (a: Assignment, key: string, patch: Partial<Album>): Assignment => ({
  ...a,
  albums: { ...a.albums, [key]: { ...a.albums[key], ...patch } },
});

/** What the user has to settle before the upload may start, per album key. */
export function conflicts(a: Assignment, server: ServerAlbum[]): Map<string, Conflict> {
  const taken = new Set(server.map((s) => s.name));
  const fresh = Object.values(a.albums).filter((album) => !album.id);
  const uses = new Map<string, number>();
  for (const { name } of fresh) uses.set(name.trim(), (uses.get(name.trim()) ?? 0) + 1);
  const result = new Map<string, Conflict>();
  for (const { key, name, gone, separate } of fresh) {
    if (gone) result.set(key, "gone");
    else if (!name.trim()) result.set(key, "empty");
    else if (uses.get(name.trim())! > 1) result.set(key, "duplicate");
    else if (!separate && taken.has(name.trim())) result.set(key, "exists");
  }
  return result;
}

/** Joins all new albums that carry this album's name. */
export function mergeSameName(a: Assignment, key: string): Assignment {
  const name = a.albums[key].name.trim();
  const changes = new Map<number, Place>();
  a.places.forEach((p, i) => {
    const album = a.albums[p];
    if (album && !album.id && album.name.trim() === name) changes.set(i, key);
  });
  return place(a, a.albums, changes);
}

export const namesakes = (name: string, server: ServerAlbum[]) => server.filter((s) => s.name === name.trim());

/** Uses the Immich album of the same name wherever there is exactly one. */
export function linkNamesakes(a: Assignment, server: ServerAlbum[]): Assignment {
  let result = a;
  for (const [key, conflict] of conflicts(a, server)) {
    const found = namesakes(a.albums[key].name, server);
    if (conflict !== "exists" || found.length !== 1) continue;
    const folders = a.places.flatMap((p, i) => (p === key ? [i] : []));
    result = link(result, folders, found[0]);
  }
  return result;
}

/** The form the Rust side expects. */
export function plan(a: Assignment) {
  const at = (key: string) => a.places.flatMap((p, i) => (p === key ? [i] : []));
  return {
    albums: rows(a).flatMap(({ album, folders }) =>
      album ? [{ name: album.name, id: album.id, group: album.key, folders }] : [],
    ),
    loose: at("none"),
    skip: at("skip"),
  };
}
