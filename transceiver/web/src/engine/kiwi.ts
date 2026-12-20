// KiwiSDR (Offload) receivers, the page's side. A KiwiSDR (Offload) box is a KiwiSDR running the kiwi-offload
// firmware, not the stock KiwiSDR software: the server takes raw I/Q slices from its kbridge and runs them through
// its own receiver chain, so such a receiver is like the radio's (every control works); or, the receiver's choice,
// the box demodulates (the server a listener on its web server, kweb, as an UberSDR receiver's audio is brought).
// Here: an address typed or pasted, what a box says of itself in a few words (its board, its free DDCs, who has it,
// its GPS), the boxes to choose for a new receiver, who demodulates it, where that receiver starts, what its badge
// says, and what's kept of it for a reload.

import { fromBinary, toBinary } from '@bufbuild/protobuf';
import { KiwiDemod, KiwiRxState_Phase as Phase, Mode, ReceiverParamsSchema, type KiwiBox, type KiwiFound, type KiwiInfo, type KiwiRxState, type ReceiverParams } from '../wire/gen/control_pb';

/** Where kiwi-offload is, and how it's installed. */
export const FIRMWARE_URL = 'https://github.com/madpsy/kiwi-offload';
export const KBRIDGE_PORT = 9073;
export const KWEB_PORT = 8073;
/** A box tunes to half its ADC's clock (66.67 MHz): 0–33.3 MHz. */
export const MAX_HZ = 33.3e6;

/** An address typed or pasted, as it will be checked. `fromPage`: the box's own page (kweb) was pasted, so its
 * kbridge is asked for on kbridge's port. */
export interface Address {
  host: string;
  port: number;
  fromPage: boolean;
}

const HOST = /^(?=.{1,253}$)[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?(?:\.[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?)*\.?$/;
const V6 = /^[0-9A-Fa-f:.]+(?:%\w+)?$/;

function port(s: string | undefined, d: number): number | null {
  if (s === undefined || s === '') return d;
  if (!/^\d{1,5}$/.test(s)) return null;
  const n = Number(s);
  return n >= 1 && n <= 65535 ? n : null;
}

const hostOk = (h: string) => HOST.test(h) || (h.includes(':') && V6.test(h));

/** host, host:port, [v6]:port, or the box's page as a browser shows it (http://host:8073/); null: not an address. */
export function parseAddress(text: string): Address | null {
  const s = text.trim();
  if (!s) return null;
  if (/^https?:\/\//i.test(s)) {
    let u: URL;
    try {
      u = new URL(s);
    } catch {
      return null;
    }
    const host = u.hostname.replace(/^\[|\]$/g, '');
    return host && hostOk(host) ? { host, port: KBRIDGE_PORT, fromPage: true } : null;
  }
  const t = s.replace(/\/+$/, '');
  const b = /^\[([^\]]+)\](?::(\d*))?$/.exec(t);
  if (b) {
    const p = port(b[2], KBRIDGE_PORT);
    return hostOk(b[1]!) && p !== null ? { host: b[1]!, port: p, fromPage: false } : null;
  }
  // (more than one colon and no brackets: an IPv6 address alone)
  if ((t.match(/:/g) ?? []).length > 1) return hostOk(t) ? { host: t, port: KBRIDGE_PORT, fromPage: false } : null;
  const [h, ps] = t.split(':') as [string, string | undefined];
  const p = port(ps, KBRIDGE_PORT);
  return hostOk(h) && p !== null ? { host: h, port: p, fromPage: false } : null;
}

/** host:port, IPv6 in brackets. */
export function addressText(host: string, port: number): string {
  return `${host.includes(':') ? `[${host}]` : host}:${port || KBRIDGE_PORT}`;
}

/** What an address will be checked as, in words ("" for nothing typed). */
export function addressNote(text: string): string {
  if (!text.trim()) return '';
  const a = parseAddress(text);
  if (!a) return 'Not an address: a host name or IP, with :port if kbridge isn’t on 9073, or the box’s page address';
  return `kbridge at ${addressText(a.host, a.port)}${a.fromPage ? ' (from its page’s address)' : ''}`;
}

/** The box's own page (kweb). */
export function kwebUrl(host: string, webPort: number): string {
  return `http://${host.includes(':') ? `[${host}]` : host}:${webPort || KWEB_PORT}/`;
}

/** "KiwiSDR 2" (the model, when the box knows it). */
export function modelText(i: KiwiInfo | undefined): string {
  return i?.model ? `KiwiSDR ${i.model}` : 'KiwiSDR';
}

/** DDCs a host may still have. */
export function ddcsFree(i: KiwiInfo | undefined): number {
  return i ? Math.max(0, i.hostDdcs - i.hostDdcsInUse) : 0;
}

/** Its GPS in a few words. */
export function gpsText(i: { timeSource: string; gpsState: string; gpsUsed?: number } | undefined): string {
  if (!i) return '';
  const used = i.gpsUsed ? ` (${i.gpsUsed} satellites)` : '';
  if (i.timeSource === 'gps') return `GPS ${i.gpsState || 'fix'}${used}`;
  return i.gpsState ? `GPS ${i.gpsState}${used}` : 'no GPS';
}

/** Said when its time isn't GPS's (its samples' timestamps are then only as good as its clock). */
export function timeNote(timeSource: string): string {
  return timeSource && timeSource !== 'gps' ? 'no GPS fix: time from the box’s clock' : '';
}

export type Use = 'free' | 'ours' | 'other' | 'unknown';

/** Who has the box's kbridge: no one, this server (any session's receivers), or another host. */
export function useOf(i: KiwiInfo | undefined): { use: Use; text: string } {
  if (!i) return { use: 'unknown', text: 'not checked yet' };
  if (!i.hostAttached) return { use: 'free', text: 'free' };
  if (i.hostIsUs) return { use: 'ours', text: 'in use by this server' };
  const who = i.hostLabel && i.host ? `${i.hostLabel} (${i.host})` : i.hostLabel || i.host || 'another host';
  return { use: 'other', text: `in use by ${who}` };
}

/** What a box offers, in a line: its model, kbridge's version, free DDCs, the ADC, its GPS. */
export function infoLine(i: KiwiInfo | undefined): string {
  if (!i) return '';
  return [
    modelText(i),
    i.kbridge ? `kbridge ${i.kbridge}` : '',
    i.hostDdcs ? `${ddcsFree(i)} of ${i.hostDdcs} DDCs free` : '',
    i.adcBits ? `${i.adcBits}-bit ADC${i.adcHz ? ` at ${(i.adcHz / 1e6).toFixed(3)} MHz` : ''}${i.extClock ? ' (external clock)' : ''}` : '',
    gpsText(i),
  ]
    .filter(Boolean)
    .join(' · ');
}

/** A box to start a receiver on: a saved one, or one found on the network (by its address). */
export interface Target {
  key: string;
  label: string;
  boxId: number;
  /** host:port (an unsaved one's: what it's started by). */
  address: string;
  /** Its own page's port (kweb's). */
  webPort: number;
  info?: KiwiInfo;
  /** Its mDNS name, when found that way. */
  mdns?: string;
}

const sameBox = (b: KiwiBox, host: string, port: number, mdns: string) => (b.host === host && (b.port || KBRIDGE_PORT) === (port || KBRIDGE_PORT)) || (!!mdns && b.originKey === mdns);

/** The saved box a found one is, if it's saved. */
export function savedAs(boxes: KiwiBox[], host: string, port: number, mdns = ''): KiwiBox | undefined {
  return boxes.find((b) => sameBox(b, host, port, mdns));
}

/** The boxes to choose from: the saved ones, then those found that aren't saved. */
export function targets(boxes: KiwiBox[], found: KiwiFound | null): Target[] {
  const out: Target[] = boxes.map((b) => ({ key: `s:${b.id}`, label: b.label || addressText(b.host, b.port), boxId: b.id, address: addressText(b.host, b.port), webPort: b.webPort, info: b.info }));
  for (const l of found?.local ?? []) {
    if (savedAs(boxes, l.host, l.port, l.mdns)) continue;
    const address = addressText(l.host, l.port);
    out.push({ key: `l:${address}`, label: address, boxId: 0, address, webPort: l.webPort, info: l.info, ...(l.mdns ? { mdns: l.mdns } : {}) });
  }
  return out;
}

/** Where a new receiver on a box starts: the selected receiver's tuning when the box reaches it (the same signal on
 * the other antenna), else 20 m FT8's dial. */
export function startAt(sel: { hz: number; mode: Mode } | null): { hz: number; mode: Mode; same: boolean } {
  if (sel && sel.hz > 0 && sel.hz <= MAX_HZ) return { hz: sel.hz, mode: sel.mode, same: true };
  return { hz: 14.074e6, mode: Mode.USB, same: false };
}

/** Which box a receiver is on (receivers on one box share its spectrum): a saved one by its id, else by its address. */
export function boxKey(st: { boxId: number; label: string; address?: string }): string {
  return st.boxId ? `#${st.boxId}` : `@${st.address || st.label}`;
}

/** Who demodulates a receiver on a box: this server (raw I/Q from kbridge) or the box (a listener on kweb). */
export type Who = 'server' | 'box';

export const demodOf = (w: Who | undefined): KiwiDemod => (w === 'box' ? KiwiDemod.BOX : KiwiDemod.SERVER);
export const whoOf = (d: KiwiDemod | undefined): Who => (d === KiwiDemod.BOX ? 'box' : 'server');

/** The last choice for each box (boxKey: a saved one by its id, so it stays when the box is saved), as kept. */
export type Choices = Record<string, Who>;

/** A box's last choice (this server, unless the box was last chosen to demodulate). */
export const choiceFor = (c: Choices, t: { boxId: number; label: string; address?: string }): Who => c[boxKey(t)] ?? 'server';

/** The choices with one box's changed (the server's, the default, not kept). */
export function withChoice(c: Choices, t: { boxId: number; label: string; address?: string }, w: Who): Choices {
  const k = boxKey(t);
  const { [k]: _, ...rest } = c;
  return w === 'box' ? { ...rest, [k]: w } : rest;
}

export function cleanChoices(v: unknown): Choices | undefined {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return undefined;
  const out: Choices = {};
  for (const [k, w] of Object.entries(v as Record<string, unknown>).slice(0, 64)) if (/^(#\d+|@.{1,300})$/.test(k) && w === 'box') out[k] = w;
  return out;
}

/** The box's own page, for its receiver's badge (null: its address not known yet). */
export function rxPage(st: KiwiRxState): string | null {
  const a = parseAddress(st.address);
  return a ? kwebUrl(a.host, st.webPort) : null;
}

/** The receiver's state in a few words, for its badge. */
export function phaseText(st: KiwiRxState, now: number): string {
  switch (st.phase) {
    case Phase.CONNECTING:
      return 'connecting…';
    case Phase.RETRYING: {
      const s = Math.max(0, Math.ceil((Number(st.retryMs) - now) / 1000));
      // (the countdown first: a narrow badge cuts the end off)
      return `trying again${s > 0 ? ` in ${s} s` : '…'}${st.message ? `: ${st.message}` : ''}`;
    }
    case Phase.ENDED:
      return st.message ? `ended: ${st.message}` : 'ended';
    case Phase.BUSY:
      // (the server says it whole: "in use by <its label or address>")
      return st.message.trim() || 'in use by another host';
    default:
      return 'live';
  }
}

/** The badge's colour: live, waiting, or stopped (overload marks a live one). */
export function phaseClass(st: KiwiRxState): 'ok' | 'warn' | 'wait' | 'bad' {
  switch (st.phase) {
    case Phase.LIVE:
      return st.overload ? 'warn' : 'ok';
    case Phase.ENDED:
    case Phase.BUSY:
      return 'bad';
    default:
      return 'wait';
  }
}

/** Resume is offered once it has stopped (ended, or another host had the box). */
export const resumable = (st: KiwiRxState) => st.phase === Phase.ENDED || st.phase === Phase.BUSY;

/** Its slice on the box: "14.100 MHz · 192 kS/s · 16-bit" ("" before it has one). */
export function sliceText(st: KiwiRxState): string {
  if (!(st.sliceRate > 0)) return '';
  return [`${(st.sliceCenterHz / 1e6).toFixed(3)} MHz`, `${+(st.sliceRate / 1e3).toFixed(1)} kS/s`, st.sliceBits ? `${st.sliceBits}-bit` : ''].filter(Boolean).join(' · ');
}

const mbps = (b: number) => (b / 1e6).toFixed(b < 10e6 ? 1 : 0);

/** What the box's links carry for this server: "4.6 of 40 Mb/s · 2 receivers" ("" when not said). */
export function linkText(st: KiwiRxState): string {
  const b = Number(st.linkBps);
  const m = Number(st.linkMaxBps);
  if (!(b > 0)) return '';
  return `${mbps(b)}${m > 0 ? ` of ${mbps(m)}` : ''} Mb/s${st.receivers > 1 ? ` · ${st.receivers} receivers` : ''}`;
}

/** Demodulated by the box: where its VFO is in kweb and the audio's codec: "40 m · opus" ("" before it's said). */
export function boxText(st: KiwiRxState): string {
  return [st.boxSource, st.boxCodec && `${st.boxCodec} audio`].filter(Boolean).join(' · ');
}

/** The short mark of a box demodulating it itself. */
export const BOX_MARK = 'demod on box';

/** The badge's tooltip: the box (and who demodulates), its slice and the link (or kweb's source and codec), its GPS
 * and time, the firmware. */
export function badgeTitle(st: KiwiRxState, now: number): string {
  const box = st.demod === KiwiDemod.BOX;
  return [
    `KiwiSDR (Offload)${box ? ` · ${BOX_MARK}` : ''}: ${st.label}`,
    phaseText(st, now),
    box && 'Demodulated by the KiwiSDR (its web server, as a listener): fewer controls',
    box && boxText(st) && `On the box: ${boxText(st)}`,
    !box && sliceText(st) && `Slice: ${sliceText(st)}`,
    !box && linkText(st) && `Link: ${linkText(st)}`,
    gpsText(st),
    timeNote(st.timeSource),
    st.overload ? 'ADC overload in the last second' : '',
    `A KiwiSDR running kiwi-offload (${FIRMWARE_URL})`,
    'Click for its details',
  ]
    .filter(Boolean)
    .join('\n');
}

/** What's kept of a receiver on a box (to come back after a reload or a reconnect): the box and every setting. */
export interface Kept {
  boxId: number;
  /** An unsaved box's host:port ("" for a saved one). */
  address: string;
  label: string;
  /** Its parameters (protobuf, base64). */
  params: string;
  /** The box demodulates it (absent: this server). */
  demod?: 'box';
}

const b64 = (b: Uint8Array) => btoa(String.fromCharCode(...b));
const unb64 = (s: string) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));

export function keptOf(st: KiwiRxState, params: ReceiverParams): Kept {
  return { boxId: st.boxId, address: st.boxId ? '' : st.address, label: st.label, params: b64(toBinary(ReceiverParamsSchema, params)), ...(st.demod === KiwiDemod.BOX ? { demod: 'box' as const } : {}) };
}

/** A kept receiver's parameters, if they still make sense (a frequency the box tunes). */
export function paramsOf(k: Kept): ReceiverParams | null {
  try {
    const p = fromBinary(ReceiverParamsSchema, unb64(k.params));
    const hz = Number(p.freqMhz ?? 0n) / 1000;
    return hz > 0 && hz <= MAX_HZ && p.mode !== undefined ? p : null;
  } catch {
    return null;
  }
}

export function cleanKept(v: unknown): Kept[] | undefined {
  if (!Array.isArray(v)) return undefined;
  const out: Kept[] = [];
  for (const x of v.slice(0, 16) as Partial<Kept>[]) {
    if (!x || typeof x !== 'object' || typeof x.params !== 'string' || !x.params) continue;
    const boxId = typeof x.boxId === 'number' && Number.isInteger(x.boxId) && x.boxId > 0 ? x.boxId : 0;
    const address = typeof x.address === 'string' ? x.address.slice(0, 300) : '';
    if (!boxId && !parseAddress(address)) continue;
    out.push({ boxId, address: boxId ? '' : address, label: typeof x.label === 'string' ? x.label.slice(0, 60) : '', params: x.params, ...(x.demod === 'box' ? { demod: 'box' as const } : {}) });
  }
  return out;
}
