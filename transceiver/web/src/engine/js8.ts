// JS8 as the page has it: the speeds, and what the receiver (web/js8: JS8Call's decoder and message assembly) gives of
// a band, kept for the window: who's heard, each frequency's text as it grows, and the messages from one station to
// another, whole. `Inbox` keeps them; the assembly itself is the receiver's.

import { isLocator } from './maidenhead';

export type Speed = 'slow' | 'normal' | 'fast' | 'turbo' | 'ultra';

export interface SpeedInfo {
  id: Speed;
  /** As JS8Call's menu has it now (version 3). */
  name: string;
  /** JS8Call's number for it, and its bit in the receiver's sets. */
  submode: number;
  bit: number;
  periodMs: number;
  /** Where in the period the signal starts, and how long it lasts, ms. */
  startMs: number;
  lengthMs: number;
  /** What the signal takes, Hz. */
  widthHz: number;
  /** The weakest signal it's read at, dB, as JS8Call gives it. */
  floorDb: number;
}

const speed = (id: Speed, name: string, submode: number, bit: number, periodS: number, startMs: number, nsps: number, floorDb: number): SpeedInfo => ({
  id,
  name,
  submode,
  bit,
  periodMs: periodS * 1000,
  startMs,
  lengthMs: (79 * nsps * 1000) / 12000,
  widthHz: (8 * 12000) / nsps,
  floorDb,
});

export const SPEEDS: Record<Speed, SpeedInfo> = {
  slow: speed('slow', 'Slow', 4, 8, 30, 500, 3840, -28),
  normal: speed('normal', 'Normal', 0, 1, 15, 500, 1920, -24),
  fast: speed('fast', 'Fast', 1, 2, 10, 200, 1200, -22),
  turbo: speed('turbo', 'JS8 40', 2, 4, 6, 100, 600, -20),
  ultra: speed('ultra', 'JS8 60', 8, 16, 4, 100, 384, -18),
};
export const SPEED_IDS: Speed[] = ['slow', 'normal', 'fast', 'turbo', 'ultra'];
export const isSpeed = (v: unknown): v is Speed => typeof v === 'string' && Object.hasOwn(SPEEDS, v);
const bySubmode = (n: number): Speed => SPEED_IDS.find((s) => SPEEDS[s].submode === n) ?? 'normal';
/** The receiver's bits for these speeds. */
export const setOf = (l: readonly Speed[]): number => l.reduce((v, s) => v | SPEEDS[s].bit, 0);
/** Heartbeats go at these (JS8Call sends and answers none at the faster ones). */
export const hasHeartbeat = (s: Speed): boolean => s === 'slow' || s === 'normal' || s === 'fast';

/** What came of the audio since the last (hl2js8_take, web/js8/hl2js8_rx.cpp). Times UTC ms, `utc` a period's start. */
export interface News {
  /** Each frame decoded, once. */
  frames: { utc: number; submode: number; snr: number; dt: number; freq: number; kind: number; quality: number; unsure: boolean; frame: string; from: string; to: string; text: string }[];
  /** Messages whole; `sum`: whether the checksum agrees (true without one). */
  messages: { utc: number; heard: number; submode: number; snr: number; freq: number; from: string; to: string; cmd: string; num: string; grid: string; text: string; relay: string; toMe: boolean; sum: boolean }[];
  /** Each frequency's text as it is now; `gone`: the frequencies with none any more. */
  rows: Row[];
  gone: number[];
  calls: { call: string; utc: number; submode: number; snr: number; freq: number; grid: string; cq: number }[];
  /** For PSK Reporter. */
  spots: { call: string; utc: number; submode: number; snr: number; freq: number; grid: string }[];
  /** A decode of these submodes ended. */
  runs: number[];
}

/** What's being sent on one frequency: JS8Call's band activity. "……" in its text: a silence, frames missed. */
export interface Row {
  freq: number;
  utc: number;
  snr: string;
  /** N, F, T, S or U: its speed's first letter in JS8Call (Turbo, Ultra). */
  speed: string;
  cq: boolean;
  toMe: boolean;
  /** Its last frame has come. */
  end: boolean;
  text: string;
}

export interface Msg {
  id: number;
  speed: Speed;
  /** Its lowest tone, Hz in the audio, and the dial, Hz. */
  freq: number;
  dialHz: number;
  /** Its (first) period's start, UTC ms. */
  atMs: number;
  /** dB (ours: 0). */
  snr: number;
  /** Who it's from, and to: a call or a group ("@ALLCALL"). */
  from: string;
  to: string;
  /** Its command ("SNR?", "MSG", ">"; '': text), the number with it and the words after. */
  cmd: string;
  num: string;
  text: string;
  grid: string;
  /** To this station by its call. */
  toMe: boolean;
  /** Its checksum agrees, or it has none. */
  sum: boolean;
  /** The decoder wasn't sure of a frame of its sender's just then. */
  unsure: boolean;
  /** Who it came by, if it was relayed. */
  relay: string;
  /** Periods of it that weren't heard ("…" in its text where they were); its end never came. */
  missed: number;
  cut: boolean;
  /** Ours: how it's going out. */
  tx?: { sent: number; frames: number; auto: boolean; state: 'waiting' | 'sending' | 'done' | 'stopped'; why: string };
}

export interface Station {
  call: string;
  snr: number;
  lastMs: number;
  /** Its lowest tone, Hz in the audio, and its speed. */
  freq: number;
  speed: Speed;
  grid: string;
  /** When it last called CQ or sent a heartbeat, UTC ms (0: it hasn't). */
  cqMs: number;
  hbMs: number;
  /** What it last said it hears me at, dB, and when. */
  hearsMe: { snr: number; atMs: number } | null;
}

/** A CQ or heartbeat is marked as a station's for so long. */
export const CALLING_MS = 5 * 60_000;
const MAX_MSGS = 1000;
const MAX_STATIONS = 500;

/** A callsign as JS8 sends one (not a group's name). */
export function isCall(s: string): boolean {
  return s.length >= 3 && s.length <= 11 && /^(?:[A-Z0-9]{1,4}\/)?(?=[A-Z0-9]*[0-9])(?=[A-Z0-9]*[A-Z])[A-Z0-9]{1,3}[0-9][A-Z]{1,4}(?:\/[A-Z0-9]{1,4})?$/.test(s) && !/^(RR73|[A-R]{2}[0-9]{2})$/.test(s);
}

/** "@ALLCALL", "@HB", "@SOTA": a group, not a station. */
export const isGroup = (s: string): boolean => s.startsWith('@');

/** A message's kind, where it isn't a word from one to another. */
export const isHeartbeat = (m: Pick<Msg, 'cmd'>): boolean => m.cmd === 'HB' || m.cmd === 'HEARTBEAT';
export const isCq = (m: Pick<Msg, 'cmd'>): boolean => m.cmd === 'CQ';

/** What a message says, its command first ("SNR +05", "MSG MEET AT 19"). */
export const says = (m: Pick<Msg, 'cmd' | 'num' | 'text'>): string => [m.cmd, m.num, m.text].filter(Boolean).join(' ');

type Frame = News['frames'][number];

/** A frame's words put in what's left of it once who it's from and to are off. */
const words = (f: Frame): string => {
  let t = f.text.trim();
  if (f.from && t.startsWith(`${f.from}:`)) t = t.slice(f.from.length + 1).trim();
  if (f.to && t.startsWith(f.to)) t = t.slice(f.to.length).trim();
  return t;
};

export class Inbox {
  /** The last hour's frames not yet part of a message. */
  private frames: Frame[] = [];
  msgs: Msg[] = [];
  readonly stations = new Map<string, Station>();
  readonly rows = new Map<number, Row>();
  private ids = 0;

  /** What came, on dial `dialHz`. Gives the new messages. */
  take(n: News, dialHz: number): Msg[] {
    for (const hz of n.gone) this.rows.delete(hz);
    for (const r of n.rows) this.rows.set(r.freq, r);
    for (const c of n.calls) this.heard(c);
    this.frames.push(...n.frames);
    const out: Msg[] = [];
    for (const m of n.messages) {
      const speed = bySubmode(m.submode);
      // (the same said again of the same period: once is enough)
      if (this.msgs.some((x) => !x.tx && x.atMs === m.utc && x.speed === speed && x.from === m.from && x.to === m.to && x.cmd === m.cmd && x.num === m.num && (isCq(m) ? m.text.endsWith(x.text) : x.text.replaceAll('… ', '') === m.text))) continue;
      const got = this.missed(m, speed);
      const missed = got.missed;
      // (a CQ's text is its whole line: "K1ABC: @ALLCALL CQ DX FN42")
      const text = isCq(m) ? got.text.replace(/^\S+: \S+ /, '').replace(/^CQ\b ?/, '') : got.text;
      const msg: Msg = {
        id: ++this.ids,
        speed,
        freq: m.freq,
        dialHz,
        atMs: m.utc,
        snr: m.snr,
        from: m.from,
        to: m.to,
        cmd: m.cmd,
        num: m.num,
        text,
        grid: m.grid,
        toMe: m.toMe,
        sum: m.sum,
        unsure: n.frames.some((f) => f.unsure && f.submode === m.submode && Math.abs(f.freq - m.freq) <= SPEEDS[speed].widthHz),
        relay: m.relay,
        missed,
        cut: false,
      };
      out.push(msg);
      const s = this.stations.get(m.from);
      if (!s) continue;
      const db = m.toMe && /SNR$/.test(m.cmd) && m.num ? Number(m.num) : NaN;
      this.stations.set(m.from, {
        ...s,
        ...(isHeartbeat(m) ? { hbMs: m.utc } : {}),
        ...(isCq(m) ? { cqMs: m.utc } : {}),
        ...(Number.isFinite(db) ? { hearsMe: { snr: db, atMs: m.utc } } : {}),
      });
    }
    if (out.length) this.add(out);
    return out;
  }

  /** How many of a message's periods weren't heard, and its text with "…" where they were. Its frames are done with. */
  private missed(m: News['messages'][number], speed: Speed): { missed: number; text: string } {
    const { period, near } = { period: SPEEDS[speed].periodMs, near: SPEEDS[speed].widthHz / 2 };
    const its = this.frames.filter((f) => f.submode === m.submode && f.utc >= m.utc && Math.abs(f.freq - m.freq) <= near).sort((a, b) => a.utc - b.utc);
    this.frames = this.frames.filter((f) => !its.includes(f));
    let [missed, text, at] = [0, m.text, 0];
    for (const [i, f] of its.entries()) {
      const w = words(f);
      const lost = i ? Math.round((f.utc - its[i - 1]!.utc) / period) - 1 : 0;
      const here = w ? text.indexOf(w, at) : -1;
      if (lost > 0) {
        missed += lost;
        const cut = here < 0 ? text.length : here;
        text = `${text.slice(0, cut).trimEnd()} … ${text.slice(cut)}`.trim();
        at = cut + 2;
      } else if (here >= 0) at = here + w.length;
    }
    return { missed, text };
  }

  /** The clock: a line to `me` whose end hasn't come, and won't now, kept as far as it was heard. JS8Call's assembly
   * waits for the end for ever. */
  tick(now: number, me: string, dialHz: number): Msg[] {
    this.frames = this.frames.filter((f) => now - f.utc < 3600_000);
    const out: Msg[] = [];
    for (const first of this.frames.filter((f) => f.kind & 1 && isCall(f.from))) {
      const { id: speed, periodMs: period, widthHz } = SPEEDS[bySubmode(first.submode)];
      const its = this.frames.filter((f) => f.submode === first.submode && f.utc >= first.utc && Math.abs(f.freq - first.freq) <= widthHz / 2).sort((a, b) => a.utc - b.utc);
      const next = its.findIndex((f, i) => i > 0 && f.kind & 1);
      const line = next < 0 ? its : its.slice(0, next);
      const last = line.at(-1)!;
      if (last.kind & 2 || now - last.utc < 3.5 * period) continue;
      this.frames = this.frames.filter((f) => !line.includes(f));
      const to = line.find((f) => f.to)?.to ?? '';
      if (!me || to !== me) continue;
      let [text, missed] = ['', 0];
      for (const [i, f] of line.entries()) {
        const lost = i ? Math.round((f.utc - line[i - 1]!.utc) / period) - 1 : 0;
        missed += lost;
        // (its text runs on from the last frame's but for the head's)
        text += `${lost ? ' … ' : ''}${f.from || f.to ? `${words(f)} ` : f.text}`;
      }
      out.push({ id: ++this.ids, speed, freq: Math.round(first.freq), dialHz, atMs: first.utc, snr: last.snr, from: first.from, to, cmd: '', num: '', text: `${text.trim()} …`.trim(), grid: '', toMe: true, sum: true, unsure: false, relay: '', missed: missed + 1, cut: true });
    }
    if (out.length) this.add(out);
    return out;
  }

  /** The dial moved: nobody is on any frequency known. */
  retuned(): void {
    this.frames = [];
    this.rows.clear();
    this.stations.clear();
  }

  clear(): void {
    // (what's still going out stays)
    this.msgs = this.msgs.filter((m) => m.tx && (m.tx.state === 'waiting' || m.tx.state === 'sending'));
    this.retuned();
  }

  /** One of ours, as it's sent. */
  sent(m: Omit<Msg, 'id'>): Msg {
    const msg = { ...m, id: ++this.ids };
    this.add([msg]);
    return msg;
  }

  /** A message changed (ours, going out). */
  update(id: number, p: Partial<Msg>): void {
    this.msgs = this.msgs.map((m) => (m.id === id ? { ...m, ...p } : m));
  }

  private add(l: Msg[]): void {
    this.msgs = [...this.msgs, ...l].slice(-MAX_MSGS);
  }

  private heard(c: News['calls'][number]): void {
    if (!isCall(c.call)) return;
    const was = this.stations.get(c.call);
    // (a grid of four figures doesn't undo one of six)
    const grid = isLocator(c.grid) && !(was?.grid ?? '').startsWith(c.grid) ? c.grid : (was?.grid ?? '');
    this.stations.delete(c.call);
    this.stations.set(c.call, {
      call: c.call,
      snr: c.snr,
      lastMs: Math.max(c.utc, was?.lastMs ?? 0),
      freq: c.freq,
      speed: bySubmode(c.submode),
      grid,
      cqMs: Math.max(c.cq, was?.cqMs ?? 0),
      hbMs: was?.hbMs ?? 0,
      hearsMe: was?.hearsMe ?? null,
    });
    // (the longest unheard first: a station heard again moves to the end)
    while (this.stations.size > MAX_STATIONS) this.stations.delete(this.stations.keys().next().value!);
  }
}

/** The station a row is of, if one was heard there: the last, within its signal's width. */
export function stationAt(l: Iterable<Station>, hz: number): Station | undefined {
  return [...l].filter((s) => Math.abs(s.freq - hz) <= SPEEDS[s.speed].widthHz / 2).sort((a, b) => b.lastMs - a.lastMs)[0];
}

/** The stations in the order `held` has them, those come since after them; all as they are with none. */
export function inOrder<T extends { call: string }>(l: T[], held: string[] | null): T[] {
  if (!held) return l;
  const at = (s: T) => (held.includes(s.call) ? held.indexOf(s.call) : held.length);
  return [...l].sort((a, b) => at(a) - at(b));
}

/** Whether a message is of the conversation with `call`: between us, or from it to everybody. */
export function inTalk(m: Msg, call: string): boolean {
  return m.tx ? m.to === call : m.from === call && (m.toMe || isGroup(m.to));
}

/** What `call` is sending now, of a row's text ("G4ABC: K1ABC QSL  F/G4ABC: K1ABC HELLO"): the last thing said there,
 * if it's his. */
export function sending(row: string, call: string): string | null {
  const said = row.split(/(?:^|\s\s)(?=\S+: )/).at(-1) ?? '';
  if (!said.startsWith(`${call}: `)) return null;
  return said.slice(call.length + 2).split('……').join('…').slice(-300);
}

/** "45 s", "2 min 15 s": how long frames take at a speed. */
export function takes(frames: number, s: Speed): string {
  const t = Math.round((frames * SPEEDS[s].periodMs) / 1000);
  if (t < 90) return `${t} s`;
  const m = Math.floor(t / 60);
  return t % 60 ? `${m} min ${t % 60} s` : `${m} min`;
}

/** A report as it's written: "+05", "-12". */
export const report = (db: number): string => {
  const v = Math.max(-30, Math.min(31, Math.round(db)));
  return `${v < 0 ? '-' : '+'}${String(Math.abs(v)).padStart(2, '0')}`;
};

/** A message in the box with its {CALL}, {MYCALL}, {GRID} and {SNR} filled in; `missing`: those nothing is known for. */
export function expand(text: string, x: { call: string; myCall: string; grid: string; snr: number | null }): { text: string; missing: string[] } {
  const missing: string[] = [];
  const out = text.replace(/\{(CALL|MYCALL|GRID|SNR)\}/gi, (_, k: string) => {
    const v = { CALL: x.call, MYCALL: x.myCall, GRID: x.grid, SNR: x.snr === null ? '' : report(x.snr) }[k.toUpperCase()]!;
    if (!v) missing.push(k.toUpperCase());
    return v;
  });
  return { text: out, missing };
}

export interface Memory {
  label: string;
  text: string;
}
export const MEMORIES: Memory[] = [
  { label: 'Hello', text: 'HELLO {CALL}, UR {SNR} DB HERE IN {GRID}' },
  { label: 'Thanks', text: 'TNX FER THE QSO, 73 DE {MYCALL}' },
];
export const MAX_MEMORIES = 12;
/** The memories as kept, made sane; undefined: not a list of them. */
export function cleanMemories(v: unknown): Memory[] | undefined {
  if (!Array.isArray(v)) return undefined;
  return v
    .flatMap((m: unknown) => {
      const o = (m ?? {}) as Partial<Memory>;
      return typeof o.label === 'string' && typeof o.text === 'string' && (o.label.trim() || o.text.trim()) ? [{ label: o.label.slice(0, 16), text: o.text.slice(0, 400) }] : [];
    })
    .slice(0, MAX_MEMORIES);
}
