import { expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import * as A from "./albums";
import { range } from "./i18n";
import { de } from "./locales/de";
import { en } from "./locales/en";
import type { Folder, Scan } from "./types";

const folder = (path: string, memory: Folder["memory"] = null): Folder => ({
  path,
  parts: path.split("/"),
  count: 1,
  bytes: 1,
  previews: [],
  memory,
});
const scan = (folders: Folder[]): Scan => ({
  roots: [],
  folders,
  unsupported: [],
  unreadable: [],
  albums: [
    { id: "1", name: "Family", count: 3, shared: false },
    { id: "2", name: "Twin", count: 0, shared: false },
    { id: "3", name: "Twin", count: 0, shared: true },
  ],
});
const s = scan(["2003/Christmas", "2003/Summer", "2004/Christmas", "2004/Trip/Day 1"].map((p) => folder(p)));
const start = A.initial(s);
const names = (a: A.Assignment) => A.rows(a).map((r) => `${r.album?.name ?? r.mode}:${r.folders}`);
/** Every folder must be in the plan exactly once, whatever was clicked before. */
const covers = (a: A.Assignment) => {
  const p = A.plan(a);
  return [...p.albums.flatMap((x) => x.folders), ...p.loose, ...p.skip].sort().join() === "0,1,2,3";
};

test("proposes one album per folder", () => {
  expect(names(start)).toEqual(["2003 - Christmas:0", "2003 - Summer:1", "2004 - Christmas:2", "2004 - Trip - Day 1:3"]);
  expect(A.conflicts(start, s.albums).size).toBe(0);
});

test("grouping, splitting and re-using a founder folder keeps albums apart", () => {
  const grouped = A.group(start, [0, 2], s);
  expect(names(grouped)).toEqual(["2003 - Christmas:0,2", "2003 - Summer:1", "2004 - Trip - Day 1:3"]);
  expect(names(A.group(start, [0, 1], s))[0]).toBe("2003:0,1");
  const typed = A.update(start, Object.keys(start.albums)[1], { name: "Trip" });
  expect(names(A.group(typed, [0, 1], s))[0]).toBe("Trip:0,1");
  const split = A.separateAlbums(grouped, [0], s);
  expect(A.rows(split)).toHaveLength(4);
  expect(covers(split)).toBe(true);
});

test("folders can go into a named or an already planned new album", () => {
  const created = A.create(start, [0, 3], " Holiday ", s);
  expect(names(created)).toEqual(["Holiday:0,3", "2003 - Summer:1", "2004 - Christmas:2"]);
  const joined = A.join(created, [1, 2], created.places[0]);
  expect(names(joined)).toEqual(["Holiday:0,1,2,3"]);
  expect(Object.keys(joined.albums)).toHaveLength(1);
  expect(A.plan(joined).albums[0].id).toBeNull();
  for (const a of [created, joined, A.create(joined, [0], "Other", s)]) expect(covers(a)).toBe(true);
});

test("grouping by level leaves deliberate choices alone", () => {
  const a = A.link(A.setMode(start, [1], "skip"), [3], s.albums[0]);
  const level = A.byLevel(a, 1, s);
  expect(names(level)).toEqual(["2003:0", "skip:1", "2004:2", "Family:3"]);
  expect(covers(level)).toBe(true);
  expect(names(A.byLevel(level, 9, s))).toEqual(["2003 - Christmas:0", "skip:1", "2004 - Christmas:2", "Family:3"]);
});

test("adding a folder keeps earlier choices", () => {
  const before = scan([folder("Christmas"), folder("Summer"), folder("Trip")]);
  let a = A.setMode(A.initial(before), [2], "skip");
  a = A.update(a, a.places[1], { name: "Family", separate: true });
  const longer = (path: string) => ({ ...folder(path), parts: ["2003", path] });
  const after = scan([longer("Added"), longer("Christmas"), longer("Summer"), longer("Trip")]);
  const next = A.carryOver(before, a, after);
  expect(names(next)).toEqual(["2003 - Added:0", "2003 - Christmas:1", "Family:2", "skip:3"]);
  expect(A.conflicts(next, s.albums).size).toBe(0);
  expect(names(A.carryOver(after, next, scan([folder("Summer")])))).toEqual(["Family:0"]);
});

test("equal names need a decision", () => {
  const [first, second, third] = Object.keys(start.albums);
  let a = A.update(A.update(start, first, { name: "Same" }), second, { name: " Same " });
  a = A.update(a, third, { name: "Family" });
  expect([...A.conflicts(a, s.albums).values()]).toEqual(["duplicate", "duplicate", "exists"]);
  a = A.linkNamesakes(A.mergeSameName(a, first), s.albums);
  expect(A.conflicts(a, s.albums).size).toBe(0);
  expect(A.plan(a).albums.map((x) => [x.id, x.folders])).toEqual([
    [null, [0, 1]],
    ["1", [2]],
    [null, [3]],
  ]);
  const twin = A.update(start, first, { name: "Twin" });
  expect(A.conflicts(A.linkNamesakes(twin, s.albums), s.albums).get(first)).toBe("exists");
  expect(A.conflicts(A.update(twin, first, { separate: true }), s.albums).size).toBe(0);
});

test("remembers groups by key, not by name", () => {
  const memory = (group: string, albumId: string | null = null) => ({ mode: "album" as const, name: "X", group, albumId });
  const again = scan([folder("a", memory("new:a")), folder("b", memory("new:a")), folder("c", memory("new:c"))]);
  expect(names(A.initial(again))).toEqual(["X:0,1", "X:2"]);
  const known = scan([folder("a", memory("new:a", "1")), folder("b", memory("new:b", "deleted"))]);
  const a = A.initial(known);
  expect(names(a)).toEqual(["Family:0", "X:1"]);
  expect([...A.conflicts(a, known.albums).values()]).toEqual(["gone"]);
});

test("every message code from Rust has a text", () => {
  const dir = `${import.meta.dir}/../src-tauri/src`;
  const source = readdirSync(dir).map((f) => readFileSync(`${dir}/${f}`, "utf8").split("#[cfg(test)]")[0]).join("\n");
  const patterns = [/Msg::new\(\s*"(\w+)"/g, /"([a-z_]+)"\s*\.into\(\)/g, /Issue::new\([^;]*?"([a-z_]+)"/g, /ok_or\("(\w+)"\)/g];
  const codes = new Set(patterns.flatMap((p) => [...source.matchAll(p)].map((m) => m[1])));
  expect(codes.size).toBeGreaterThan(25);
  for (const texts of [en, de]) expect([...codes].filter((c) => !(c in texts.messages))).toEqual([]);
});

test("remaining time is rounded outwards", () => {
  const text = (low: number, high: number) => {
    const { unit, from, to } = range([low, high]);
    return en.upload.left(unit, from, to);
  };
  expect(text(5, 20)).toBe("Less than 1 minute left");
  expect(text(130, 170)).toBe("About 2 to 3 minutes left");
  expect(text(10, 700)).toBe("Up to 15 minutes left");
  expect(text(3 * 3600, 4.2 * 3600)).toBe("About 3 to 4.5 hours left");
  expect(text(13 * 3600, 15.5 * 3600)).toBe("About 13 to 16 hours left");
});
