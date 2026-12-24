// Callsigns marked in the FT8 and FT4 decodes by the program the session's WSJT-X UDP messages go to (JTAlert, a
// logger): a background and a text colour each, for good or only in the period just decoded. The server keeps them for
// a page opened later; nothing here is saved.

import { useSyncExternalStore } from 'react';

export interface Mark {
  call: string;
  /** "#rrggbb", or "" for none; both "": not marked. */
  background: string;
  foreground: string;
  /** Only in the last period. */
  last: boolean;
}

interface Colours {
  bg: string;
  fg: string;
  /** Only in this period (its start, ms); null: in every one. */
  periodMs: number | null;
}

/** Marks for one period kept at most (a program marks each period's afresh). */
const LAST = 500;

let kept = new Map<string, Colours>();
let last = new Map<string, Colours>();
let version = 0;
const listeners = new Set<() => void>();

const HEX = /^#[0-9a-f]{6}$/i;

/** How light a colour is, 0–1. */
function light(c: string): number {
  const n = parseInt(c.slice(1), 16);
  return (0.299 * (n >> 16) + 0.587 * ((n >> 8) & 255) + 0.114 * (n & 255)) / 255;
}

/** Colours that can be read on the dark page: where only one is given, the other to suit it. */
function readable(bg: string, fg: string): { bg: string; fg: string } {
  if (bg && !fg) return { bg, fg: light(bg) > 0.5 ? '#000000' : '#ffffff' };
  if (fg && !bg && light(fg) < 0.35) return { bg: '#ffffff', fg };
  return { bg, fg };
}

/** Marks come in (`reset`: in place of all before); `periodMs`: the last period decoded, for those of it alone. */
export function put(marks: Mark[], reset: boolean, periodMs: number): void {
  if (reset) {
    kept = new Map();
    last = new Map();
  }
  for (const m of marks) {
    const call = m.call.toUpperCase();
    const bg = HEX.test(m.background) ? m.background : '';
    const fg = HEX.test(m.foreground) ? m.foreground : '';
    const to = m.last ? last : kept;
    to.delete(call);
    if (bg || fg) to.set(call, { ...readable(bg, fg), periodMs: m.last ? periodMs : null });
  }
  while (last.size > LAST) last.delete(last.keys().next().value!);
  version++;
  for (const f of listeners) f();
}

/** A decode's text cut at the marked calls in it: each piece with its colours, or without. */
export function pieces(message: string, periodMs: number): { text: string; bg?: string; fg?: string }[] {
  if (!kept.size && !last.size) return [{ text: message }];
  const out: { text: string; bg?: string; fg?: string }[] = [];
  let plain = '';
  for (const w of message.split(/(\s+)/)) {
    const k = w.toUpperCase();
    const bare = k.replace(/[<>]/g, '');
    const l = last.get(k) ?? last.get(bare);
    const c = l && l.periodMs === periodMs ? l : (kept.get(k) ?? kept.get(bare));
    if (!bare || !c) {
      plain += w;
      continue;
    }
    if (plain) out.push({ text: plain });
    plain = '';
    out.push({ text: w, bg: c.bg, fg: c.fg });
  }
  if (plain) out.push({ text: plain });
  return out;
}

/** Drawn again when a mark changes. */
export function useMarks(): number {
  return useSyncExternalStore(
    (f) => {
      listeners.add(f);
      return () => listeners.delete(f);
    },
    () => version,
  );
}
