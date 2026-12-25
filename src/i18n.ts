import { de } from "./locales/de";
import { en, type Texts } from "./locales/en";
import type { Msg } from "./types";

/** To add a language, copy locales/en.ts and list it here. */
export const languages: Record<string, { name: string; texts: Texts }> = {
  en: { name: "English", texts: en },
  de: { name: "Deutsch", texts: de },
};

/** The current texts. App re-renders everything after a change. */
export let t: Texts = en;

/** An empty code means the system language. */
export function setLanguage(code: string) {
  t = (languages[code] ?? languages[navigator.language.slice(0, 2)] ?? languages.en).texts;
  document.documentElement.lang = t.code;
}

export function message(error: unknown): string {
  const { code, detail } = (error ?? {}) as Partial<Msg>;
  if (!code) return String(error);
  const text = (t.messages as Record<string, (detail: string) => string>)[code];
  return text ? text(detail ?? "") : `${code} ${detail}`;
}

export function size(bytes: number) {
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1000;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000;
    unit++;
  }
  const digits = value < 10 ? 1 : 0;
  return `${value.toLocaleString(t.code, { maximumFractionDigits: digits })} ${units[unit]}`;
}

const MINUTE = 60;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

/** Rounds outwards in coarse steps, so the text never looks more certain than it is. */
export function range([low, high]: [number, number]) {
  const [unit, size, step] =
    high <= 10 * MINUTE
      ? (["minutes", MINUTE, 1] as const)
      : high <= 90 * MINUTE
        ? (["minutes", MINUTE, 5] as const)
        : high <= 5 * HOUR
          ? (["hours", HOUR, 0.5] as const)
          : high <= 2 * DAY
            ? (["hours", HOUR, 1] as const)
            : (["days", DAY, 0.5] as const);
  const from = Math.floor(low / size / step) * step;
  return { unit, from, to: Math.max(step, Math.ceil(high / size / step) * step) };
}

export function duration(seconds: [number, number]) {
  const { unit, from, to } = range(seconds);
  return t.upload.left(unit, from, to);
}
