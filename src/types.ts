export type Update = { version: string; notes: string };
export type Msg = { code: string; detail: string };
export type Settings = {
  address: string;
  hasKey: boolean;
  lastFolders: string[];
  language: string;
  /** Uploads at the same time. */
  parallel: number;
  maxParallel: number;
};
export type Issue = { path: string; reason: Msg };
export type ServerAlbum = { id: string; name: string; count: number; shared: boolean };
export type Folder = {
  path: string;
  parts: string[];
  count: number;
  bytes: number;
  previews: string[];
  memory: { mode: "album" | "none" | "skip"; name: string; group: string; albumId: string | null } | null;
};
export type Scan = {
  /** The folders the user chose. */
  roots: string[];
  folders: Folder[];
  unsupported: Issue[];
  unreadable: Issue[];
  albums: ServerAlbum[];
};
/** The steps of every batch, in this order. */
export const STEPS = ["reading", "checking", "sending", "confirming", "album"] as const;
export type Progress = {
  done: number;
  total: number;
  /** Shortest and longest likely remaining time in seconds, once there is a basis for it. */
  eta: [number, number] | null;
  offline: boolean;
  step: (typeof STEPS)[number];
  /** Position in Scan.folders. */
  folder: number;
  /** The file read last. */
  file: string;
  /** Bytes per second of the current step, all files together. */
  speed: number;
  /** Files being read or sent, all from one folder. Speed in bytes per second. */
  active: { name: string; moved: number; size: number; speed: number }[];
};
export type Summary = {
  uploaded: string[];
  existing: string[];
  trashed: string[];
  failed: Issue[];
  unsupported: Issue[];
  albumErrors: Issue[];
  skipped: { path: string; files: number }[];
  pending: number;
  stopped: boolean;
  error: Msg | null;
  allSafe: boolean;
};
