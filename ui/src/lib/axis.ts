import { clock, day, hour } from './format';

const SECOND = 1_000;
const MINUTE = 60 * SECOND;
const HOUR = 60 * MINUTE;
const STEPS = [
  ...[1, 2, 5, 10, 15, 30].map((n) => n * SECOND),
  ...[1, 2, 5, 10, 15, 30].map((n) => n * MINUTE),
  ...[1, 2, 3, 6, 12, 24].map((n) => n * HOUR),
];
/** So many pixels belong to every label. */
const ROOM = 88;

export interface Tick {
  at: number;
  label: string;
  /** Here a day begins. */
  midnight: boolean;
}

const midnight = (at: number, days = 0) => {
  const date = new Date(at);
  date.setHours(0, 0, 0, 0);
  date.setDate(date.getDate() + days);
  return date.getTime();
};

/** Round times between these two, for an axis of so many pixels. */
export function ticks(from: number, to: number, width: number, now: number): Tick[] {
  const step = STEPS.find((s) => ((to - from) / s) * ROOM <= width) ?? 24 * HOUR;
  const found: Tick[] = [];
  // Every day anew, because not every day has 24 hours.
  for (let begin = midnight(from); begin <= to; begin = midnight(begin, 1)) {
    const end = midnight(begin, 1);
    for (let at = begin; at < Math.min(end, to + 1); at += step) {
      if (at < from) continue;
      const label = at === begin ? day(at, now, true) : step < MINUTE ? clock(at) : hour(at);
      found.push({ at, label, midnight: at === begin });
    }
  }
  return found;
}

/** On a short line, a few milliseconds more must not look like trouble. */
const TOPS = [60, 80, 100, 150, 200, 250, 300, 400, 500, 600, 800, 1000, 1500, 2000, 3000, 5000];

/** The least round number of milliseconds that all of this fits below. */
export const roundTop = (ms: number) => TOPS.find((top) => top >= ms) ?? 5000;
