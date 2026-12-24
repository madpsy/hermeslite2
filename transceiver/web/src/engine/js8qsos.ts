// JS8's messages for the QSO window (FtQsos.tsx), as the FT decodes it reads: who sent it, to whom and what it is in
// FT's words, its own text shown. "K1ABC: M9PSY SNR +05" is a report in a QSO between them; a CQ is a CQ; a heartbeat,
// its automatic answer (HEARTBEAT SNR) and a message to a group are no QSO: the station heard, and its grid.

import type { FtDecode } from './decoders/ft';
import { isValidCallsign, isValidGridLocator } from './ftmsg';
import * as J from './js8';

type Said = Pick<J.Msg, 'from' | 'to' | 'cmd' | 'num' | 'text' | 'grid'>;

/** A message as JS8Call shows one ("K1ABC: M9PSY SNR +05"). */
export const lineOf = (m: Said): string => `${m.from}: ${[m.to, J.says(m)].filter(Boolean).join(' ')}`;

/** What it is in FT's words ("CQ FROM GRID", "TO FROM -10", "TO FROM 73"), or null: from nobody known. */
export function ftShape(m: Said): string | null {
  if (!J.isCall(m.from) || !isValidCallsign(m.from)) return null;
  // (a locator of six figures is in a square of four)
  const grid = m.grid.slice(0, 4);
  const at = isValidGridLocator(grid) ? ` ${grid}` : '';
  if (!J.isCall(m.to) || !isValidCallsign(m.to) || m.to === m.from || m.cmd === 'HEARTBEAT SNR') return `CQ ${m.from}${at}`;
  const words = J.says(m).split(/\s+/);
  const end = words.includes('73') || words.includes('SK') ? ' 73' : words.includes('RR') || words.includes('QSL') ? ' RRR' : '';
  if (end) return `${m.to} ${m.from}${end}`;
  if (m.cmd === 'SNR' && /^[+-]?\d+$/.test(m.num)) return `${m.to} ${m.from} ${J.report(Number(m.num))}`;
  return `${m.to} ${m.from}${at}`;
}

/** The messages as FT decodes, in the order heard; ours left out, and those the decoder doubts marked so. */
export function asFt(msgs: readonly J.Msg[], newId?: () => number): FtDecode[] {
  const out: FtDecode[] = [];
  for (const m of msgs) {
    if (m.tx) continue;
    const message = ftShape(m);
    if (!message) continue;
    out.push({ id: newId ? newId() : m.id, periodMs: m.atMs, mode: 'ft8', js8: true, snr: m.snr, dt: 0, freq: m.freq, dialHz: m.dialHz, message, ...(J.isCq(m) ? {} : { shown: lineOf(m) }), lowConfidence: m.unsure, ap: 0 });
  }
  return out;
}

interface Lot {
  periodMs: number;
  ft: { snr: number; dt: number; freq: number; message: string; lowConfidence: boolean }[];
  psk: boolean;
}

/** What's heard, for the server: who (for PSK Reporter: `psk`) as their frames come, and what they said, whole (for the
 * station's MQTT broker). It takes a period once, and a period of JS8 comes in several decodes and at several speeds:
 * each lot goes as its period and some ms, never the same twice. */
export class SpotPeriods {
  private had = new Set<number>();

  /** `psk`: whether spots are wanted at all. */
  cycles(spots: J.News['spots'], msgs: readonly J.Msg[], psk: boolean): Lot[] {
    const who = psk ? spots.map((s) => ({ utc: s.utc, snr: s.snr, dt: 0, freq: s.freq, message: `${s.call}:${s.grid ? ` ${s.grid}` : ''}`, lowConfidence: false })) : [];
    const said = msgs.filter((m) => !m.tx).map((m) => ({ utc: m.atMs, snr: Math.round(m.snr), dt: 0, freq: m.freq, message: lineOf(m), lowConfidence: m.unsure }));
    return [...this.lots(who, true), ...this.lots(said, false)];
  }

  private lots(l: (Lot['ft'][number] & { utc: number })[], psk: boolean): Lot[] {
    const out = [...new Set(l.map((s) => s.utc))].map((utc) => {
      let periodMs = utc;
      while (this.had.has(periodMs)) periodMs++;
      this.had.add(periodMs);
      return { periodMs, psk, ft: l.filter((s) => s.utc === utc).map(({ utc: _, ...f }) => f) };
    });
    if (this.had.size > 2000) this.had = new Set([...this.had].slice(-1000));
    return out;
  }
}
