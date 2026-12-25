import { locale, t } from './language';

const plural = new Intl.PluralRules('ar');

type Forms = [one: string, two: string, few: string, many: string];

const SECONDS: Forms = ['ثانية', 'ثانيتان', 'ثوانٍ', 'ثانية'];
const MINUTES: Forms = ['دقيقة', 'دقيقتان', 'دقائق', 'دقيقة'];
const HOURS: Forms = ['ساعة', 'ساعتان', 'ساعات', 'ساعة'];
const DAYS: Forms = ['يوم', 'يومان', 'أيام', 'يومًا'];

const ENGLISH = new Map([
  [SECONDS, 'second'],
  [MINUTES, 'minute'],
  [HOURS, 'hour'],
  [DAYS, 'day'],
]);

function inArabic(n: number, [one, two, few, many]: Forms, inside: boolean): string {
  switch (plural.select(n)) {
    case 'one':
      return one;
    case 'two':
      return inside ? two.replace(/ان$/, 'ين') : two;
    case 'few':
      return `${n} ${few}`;
    default:
      return `${n} ${many}`;
  }
}

function counted(n: number, forms: Forms, inside: boolean): string {
  return t(inArabic(n, forms, inside), `${n} ${ENGLISH.get(forms)}${n === 1 ? '' : 's'}`);
}

/**
 * The two largest units, e.g. "3 دقائق و20 ثانية". Inside an Arabic sentence, after "منذ" or "استمرت", two of
 * a kind end differently than on their own.
 */
export function duration(ms: number, inside = false): string {
  const total = Math.round(ms / 1000);
  if (total < 1) return t('أقل من ثانية', 'less than a second');
  const parts: [number, Forms][] = [
    [Math.floor(total / 86_400), DAYS],
    [Math.floor(total / 3_600) % 24, HOURS],
    [Math.floor(total / 60) % 60, MINUTES],
    [total % 60, SECONDS],
  ];
  const first = parts.findIndex(([n]) => n > 0);
  return parts
    .slice(first, first + 2)
    .filter(([n]) => n > 0)
    .map(([n, forms]) => counted(n, forms, inside))
    .join(t(' و', ' and '));
}

const time = new Intl.DateTimeFormat(locale, {
  hour: 'numeric',
  minute: '2-digit',
  second: '2-digit',
});
const date = new Intl.DateTimeFormat(locale, {
  weekday: 'long',
  day: 'numeric',
  month: 'long',
});

const shortTime = new Intl.DateTimeFormat(locale, { hour: 'numeric', minute: '2-digit' });

export const clock = (ts: number) => time.format(ts);

/** The same without the seconds. */
export const hour = (ts: number) => shortTime.format(ts);

const shortDate = new Intl.DateTimeFormat(locale, {
  weekday: 'long',
  day: 'numeric',
});

export function day(ts: number, now = Date.now(), briefly = false): string {
  const midnight = (t: number) => new Date(t).setHours(0, 0, 0, 0);
  const days = Math.round((midnight(now) - midnight(ts)) / 86_400_000);
  if (days === 0) return t('اليوم', 'Today');
  if (days === 1) return t('أمس', 'Yesterday');
  return (briefly ? shortDate : date).format(ts);
}

/** Milliseconds with one decimal, or a dash. */
export const ms = (us: number | null | undefined) => (us == null ? '–' : (us / 1000).toFixed(1));

/** Milliseconds inside a sentence, kept together from left to right. */
export const inline = (ms: number) =>
  `\u2066${ms < 10 ? ms.toFixed(1).replace(/\.0$/, '') : Math.round(ms)} ms\u2069`;

/** Kilobits as megabits. */
export const mbps = (kbps: number) => (kbps / 1000).toFixed(1);

export const percent = (part: number, whole: number) =>
  whole === 0 ? '–' : `${((100 * part) / whole).toFixed(1)}%`;
