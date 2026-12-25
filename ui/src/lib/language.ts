import { api, type Language } from './api';

/** Known before anything is shown. After a change the page starts anew. */
export const language: Language = await api.about().then(
  (about) => about.language,
  () => 'arabic',
);
const english = language === 'english';

/** The one of two texts that is in this language. */
export const t = (arabic: string, inEnglish: string) => (english ? inEnglish : arabic);

/** Time goes on towards the end of the line: to the left in Arabic, and to the right in English. */
export const rightToLeft = !english;

/** Western digits everywhere: in this font they all have the same width, so values do not jitter. */
export const locale = !english
  ? 'ar-u-nu-latn-ca-gregory'
  : navigator.language.startsWith('en')
    ? navigator.language
    : 'en-GB';

document.documentElement.lang = english ? 'en' : 'ar';
document.documentElement.dir = english ? 'ltr' : 'rtl';
document.title = t('الصندوق الأسود', 'Black Box');
