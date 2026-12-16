// Transcribing on this computer: the decisions, ported from the receiver project's speech-to-text (its local.js), apart from the
// engine so each can be tested without a browser: what a recogniser's error means and whether to retry it, when to
// give up restarting, when to warn that a running one has gone quiet, and which spoken language to start with.

export interface Trouble {
  code: string;
  message: string;
  retryable: boolean;
  fatal: boolean;
}

const ERRORS: Record<string, { message: string; retryable?: boolean; fatal?: boolean }> = {
  'no-speech': { message: 'No speech heard.', retryable: true },
  aborted: { message: 'Recognition was interrupted.', retryable: true },
  'audio-capture': { message: 'The recogniser lost the receiver’s audio.', retryable: true },
  unsupported: { message: 'This browser can’t run the speech recogniser (WebAssembly with SIMD).', fatal: true },
  'no-languages': { message: 'The speech recogniser has no languages.', fatal: true },
  'start-failed': { message: 'Transcription couldn’t start.', fatal: true },
  'keeps-stopping': { message: 'The speech recogniser keeps stopping, so it has been switched off. Press Start to try again.', fatal: true },
  ended: { message: 'The speech recogniser stopped.', retryable: true },
  silent: {
    message: 'The speech recogniser is running but hasn’t produced any text, although there is audio. The spoken language may be wrong, or the signal too poor for it.',
  },
};

/** A recogniser's error. `detail`: what it had to add. A code not known here is fatal, and shown as it was put:
 * retrying what nobody understands is how an endless restart begins. */
export function describeError(code: string | undefined, detail?: string): Trouble {
  const c = String(code || '');
  const extra = String(detail ?? '').trim();
  const known = ERRORS[c];
  if (!known) return { code: c || 'error', message: extra || 'Transcription failed.', retryable: false, fatal: true };
  const message = c === 'start-failed' && extra ? `Transcription couldn’t start: ${extra}` : known.message;
  return { code: c, message, retryable: !!known.retryable, fatal: !!known.fatal };
}

// Restarting. A recogniser that ends by itself is started again; one that keeps failing must not be, for ever. It was
// working if it settled a line, or ran a while and ended cleanly (no error, or only "no speech": a quiet frequency at
// night). Anything else is a strike: they back off, and after `maxStrikes` in a row it gives up.
export const RESTART = { minRunMs: 3000, maxStrikes: 5, baseMs: 250, maxMs: 8000 };

/** What to do when a recogniser has ended unasked: after `strikes` failures in a row, having run `ranMs`, ending on
 * `error` (if any), having `settled` a line or not. */
export function restartPlan(strikes: number, ranMs: number, { error = '', settled = false }: { error?: string; settled?: boolean } = {}): { strikes: number; delayMs: number; giveUp: boolean } {
  const { minRunMs, maxStrikes, baseMs, maxMs } = RESTART;
  const ranLong = Number.isFinite(ranMs) && ranMs >= minRunMs;
  const clean = !error || error === 'no-speech';
  if (settled || (ranLong && clean)) return { strikes: 0, delayMs: baseMs, giveUp: false };
  const next = (Number.isFinite(strikes) && strikes > 0 ? strikes : 0) + 1;
  if (next > maxStrikes) return { strikes: next, delayMs: 0, giveUp: true };
  return { strikes: next, delayMs: Math.min(maxMs, baseMs * 2 ** next), giveUp: false };
}

// The watchdog: a recogniser that started, raised nothing and is producing nothing looks exactly like a quiet
// frequency, so the evidence is that it isn't quiet: speech-like audio, for a long time, without even an interim.
// Speech swings by 10 or 20 dB several times a second; an empty band's hiss, however loud, stays within 2 or 3. A
// warning, never a stop: music or data in a voice mode would do it too.
export const WATCHDOG = {
  /** dBFS. */
  thresholdDb: -50,
  /** The spread over the recent readings that marks speech, dB. */
  swingDb: 6,
  /** Readings in that window (about 2 s at 100 ms each). */
  window: 20,
  /** Speech-like audio with no text, before the warning, ms. */
  afterMs: 25000,
  /** The longest one reading may stand for, ms. */
  maxStepMs: 1000,
};
/** How often the audio's level is read, ms. */
export const WATCHDOG_SAMPLE_MS = 100;

export interface Watch {
  levels: number[];
  activeMs: number;
  lastAt: number | null;
  warn: boolean;
}
export const WATCHDOG_EMPTY: Watch = { levels: [], activeMs: 0, lastAt: null, warn: false };

/** The watchdog on by one reading. `heard`: a result has arrived since the last; not `armed` (not a voice mode), it
 * starts over. */
export function watchdogStep(state: Watch, { levelDb, now, heard, armed }: { levelDb: number; now: number; heard: boolean; armed: boolean }): Watch {
  const o = WATCHDOG;
  if (!armed || heard) return { ...WATCHDOG_EMPTY, lastAt: armed ? now : null };
  const level = Number.isFinite(levelDb) ? levelDb : -Infinity;
  const levels = state.levels.concat(level);
  if (levels.length > o.window) levels.splice(0, levels.length - o.window);
  const finite = levels.filter(Number.isFinite);
  const swing = finite.length >= 2 ? Math.max(...finite) - Math.min(...finite) : 0;
  const speechy = level >= o.thresholdDb && swing >= o.swingDb;
  const step = state.lastAt === null ? 0 : Math.max(0, Math.min(o.maxStepMs, now - state.lastAt));
  const activeMs = state.activeMs + (speechy ? step : 0);
  return { levels, activeMs, lastAt: now, warn: state.warn || activeMs >= o.afterMs };
}

/** Those some browsers have no name for. */
const UNNAMED: Record<string, string> = { ba: 'Bashkir', bo: 'Tibetan' };

/** A language tag as a menu names it: "German". */
export function spokenName(tag: string): string {
  try {
    const name = new Intl.DisplayNames(['en'], { type: 'language' }).of(tag);
    if (name && name !== tag) return name;
  } catch {
    // (not a tag Intl knows)
  }
  return UNNAMED[tag] ?? tag;
}

const lower = (s: string) => s.toLowerCase().replace('_', '-');
const HOME_REGION: Record<string, string> = { en: 'us' };

/** Which region of a language to start on, the user's own not among them: the one most would expect, then by name. */
function bestRegion(candidates: string[], lang: string, region: string | undefined): string {
  for (const want of [region, HOME_REGION[lang], lang]) {
    const hit = want && candidates.find((l) => lower(l).split('-')[1] === want);
    if (hit) return hit;
  }
  return [...candidates].sort((a, b) => lower(a).localeCompare(lower(b)))[0]!;
}

/** Which of `available` to recognise: the one asked for if it's there, then the same language in the user's region,
 * any variety of it, English, whatever is first. */
export function closestLanguage(available: string[], want = 'en', userLocale = ''): string | null {
  if (!available.length) return null;
  const w = lower(String(want || 'en'));
  const exact = available.find((l) => lower(l) === w);
  if (exact) return exact;
  const lang = w.split('-')[0]!;
  const region = lower(String(userLocale || '')).split('-')[1];
  const same = available.filter((l) => lower(l).split('-')[0] === lang);
  if (same.length) return bestRegion(same, lang, region);
  const english = available.filter((l) => lower(l).startsWith('en'));
  if (english.length) return bestRegion(english, 'en', region);
  return available[0]!;
}

/** "60 MB". */
export function formatModelSize(bytes: number): string {
  const n = Number(bytes);
  if (!Number.isFinite(n) || n <= 0) return '';
  const mb = n / 1e6;
  if (mb >= 1000) return `${(mb / 1000).toFixed(1)} GB`;
  return mb >= 10 ? `${Math.round(mb)} MB` : `${mb.toFixed(1)} MB`;
}

/** A model in the menu: "Base", or "Tiny — 32 MB, downloaded on first use". */
export function modelLabel(m: { label: string; size: number; installed: boolean }): string {
  return m.installed ? m.label : `${m.label} — ${formatModelSize(m.size)}, downloaded on first use`;
}

/** How far a download has got, %. */
export function downloadPercent(p: { received: number; total: number } | null | undefined): number {
  const received = Number(p?.received);
  const total = Number(p?.total);
  if (!(total > 0) || !(received > 0)) return 0;
  return Math.max(0, Math.min(100, Math.floor((received * 100) / total)));
}

/** Modes speech comes in: in any other, words are invented out of the noise. */
export const VOICE_MODES = ['USB', 'LSB', 'AM', 'SAM', 'FM', 'NFM', 'WFM', 'DSB'];
