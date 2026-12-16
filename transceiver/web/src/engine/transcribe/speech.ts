// Reading a transcript aloud: the text handling, ported from the receiver project's speech-to-text (its speech.js). Settled lines
// overlap (one often begins with the last words of the one before) and aren't sentences, so repeated words are taken
// off and text waits until it reaches a sentence's end, in any of the languages it can be in.

const TERMINATORS = '.!?。！？؟۔;।॥ฯຯໆ։՞՜။၊។៕።፧፨';

export const RATE = { min: 0.5, max: 2, step: 0.1, default: 1 };

/** Every complete sentence (its terminator with it: a synthesiser reads "Hello?" and "Hello" differently), and the
 * unfinished tail. */
export function extractSentences(text: unknown): { sentences: string[]; remainder: string } {
  const src = String(text ?? '');
  // (built per call: a `g` expression remembers where it stopped)
  const re = new RegExp(`[^${TERMINATORS}]+[${TERMINATORS}]+`, 'g');
  const sentences: string[] = [];
  let match: RegExpExecArray | null;
  let end = 0;
  while ((match = re.exec(src)) !== null) {
    const s = match[0].trim();
    if (s) sentences.push(s);
    end = re.lastIndex;
  }
  return { sentences, remainder: src.slice(end).trim() };
}

/** `next` without the words it repeats from the end of `existing`: up to three, the longest overlap first, whatever
 * their case. */
export function removeOverlap(existing: unknown, next: unknown): string {
  const tail = String(existing ?? '').trim();
  const head = String(next ?? '').trim();
  if (!tail || !head) return head;
  const before = tail.split(/\s+/);
  const after = head.split(/\s+/);
  for (let n = Math.min(3, before.length, after.length); n >= 1; n--) {
    if (before.slice(-n).join(' ').toLowerCase() === after.slice(0, n).join(' ').toLowerCase()) return after.slice(n).join(' ');
  }
  return head;
}

/** Unterminated text spoken anyway at this length (about twenty seconds of speech): better a sentence broken in an
 * odd place than a speaker never read out at all. */
export const FLUSH_AT = 400;

/** Text into the buffer: the tail still waiting for its end, and the sentences ready to be spoken. */
export function bufferSpeech(buffer: string, text: string): { buffer: string; sentences: string[] } {
  const clean = removeOverlap(buffer, text);
  if (!clean) return { buffer, sentences: [] };
  const joined = buffer ? `${buffer} ${clean}` : clean;
  const { sentences, remainder } = extractSentences(joined);
  if (sentences.length) return { buffer: remainder, sentences };
  if (joined.length >= FLUSH_AT) return { buffer: '', sentences: [joined] };
  return { buffer: joined, sentences: [] };
}

export interface Voice {
  name: string;
  lang: string;
}

const has = (voice: Voice, word: string) => voice.name.toLowerCase().includes(word);

/** The best English voice of what the browser has. */
export function preferredVoice<V extends Voice>(list: V[]): V | null {
  const english = (v: V) => String(v.lang || '').startsWith('en');
  return (
    list.find((v) => v.name === 'Google UK English Female' && v.lang === 'en-GB') ||
    list.find((v) => v.lang === 'en-GB' && has(v, 'microsoft') && has(v, 'online')) ||
    list.find((v) => v.lang === 'en-US' && has(v, 'microsoft') && has(v, 'online')) ||
    list.find((v) => english(v) && has(v, 'microsoft') && has(v, 'online')) ||
    list.find((v) => english(v) && has(v, 'microsoft') && !has(v, 'default')) ||
    null
  );
}

const LOCALES: Record<string, string> = {
  en: 'en-US', es: 'es-ES', fr: 'fr-FR', de: 'de-DE', it: 'it-IT',
  pt: 'pt-PT', ru: 'ru-RU', ja: 'ja-JP', ko: 'ko-KR', zh: 'zh-CN',
  ar: 'ar-SA', hi: 'hi-IN', nl: 'nl-NL', pl: 'pl-PL', tr: 'tr-TR',
  sv: 'sv-SE', da: 'da-DK', no: 'no-NO', nb: 'nb-NO', fi: 'fi-FI',
  cs: 'cs-CZ', el: 'el-GR', he: 'he-IL', hu: 'hu-HU', ro: 'ro-RO',
  sk: 'sk-SK', uk: 'uk-UA', id: 'id-ID', th: 'th-TH', vi: 'vi-VN',
}; // prettier-ignore

/** The voice to read a language in, or null: a wrong language's voice reads it with the wrong sounds, which is worse
 * than the browser's own choice. */
export function voiceForLanguage<V extends Voice>(list: V[], code: string): V | null {
  const lang = String(code || '').toLowerCase();
  if (!lang) return null;
  const locale = LOCALES[lang] || lang;
  const matching = list.filter((v) => {
    const l = String(v.lang || '').toLowerCase().replace('_', '-');
    return l === locale.toLowerCase() || l.startsWith(`${lang}-`) || l === lang;
  });
  if (!matching.length) return null;
  return matching.find((v) => has(v, 'google')) || matching.find((v) => has(v, 'microsoft')) || matching[0]!;
}

/** The voice used when none is chosen. */
export function autoVoice<V extends Voice>(list: V[], lang: string): V | null {
  return lang === 'en' ? preferredVoice(list) || voiceForLanguage(list, 'en') : voiceForLanguage(list, lang);
}

/** The voice menu: English first, then everything else. */
export function voiceGroups(list: Voice[]): { label: string; options: { value: string; label: string }[] }[] {
  const en = (v: Voice) => String(v.lang || '').startsWith('en');
  const group = (label: string, items: Voice[]) => ({ label, options: items.map((v) => ({ value: v.name, label: `${v.name} (${v.lang})` })) });
  const english = list.filter(en);
  const rest = list.filter((v) => !en(v));
  return [...(english.length ? [group('English', english)] : []), ...(rest.length ? [group('Other languages', rest)] : [])];
}
