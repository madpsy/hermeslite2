// SO2R from the page: the server joins two sessions, one radio each (server/src/so2r), and tells each window its
// part (the store's `so2r`): which radio has TX focus, what's heard, which is transmitting, and how this window plays
// its own radio (muted, or panned to one ear). The mix applies the placement over its own (App's applyMix); the
// panel and OTRSP change the focus through the server.

import type { So2rState } from '../wire/gen/control_pb';

export const RX_MODES = ['RX1', 'RX2', 'RX1S', 'RX2S', 'RX1R', 'RX2R'] as const;
export type RxMode = (typeof RX_MODES)[number];

/** What each RX focus means, for the panel. */
export const RX_TEXT: Record<RxMode, string> = {
  RX1: 'Radio 1 in both ears, radio 2 muted',
  RX2: 'Radio 2 in both ears, radio 1 muted',
  RX1S: 'Stereo: radio 1 left, radio 2 right (typing on radio 1)',
  RX2S: 'Stereo: radio 1 left, radio 2 right (typing on radio 2)',
  RX1R: 'Reversed: radio 2 left, radio 1 right (typing on radio 1)',
  RX2R: 'Reversed: radio 2 left, radio 1 right (typing on radio 2)',
};

/** This window's part in the pair (null: SO2R off, or this window's radio isn't one of the two). */
export function mine(s: So2rState | null | undefined): So2rState | null {
  return s && s.enabled && (s.me === 1 || s.me === 2) ? s : null;
}

/** A receiver's gain and pan as the mix made them, with SO2R's placement over it: muted, or in the one ear (every
 *  receiver of this radio there); in both ears, as mixed. */
export function place<T extends { gain: number; pan: number }>(g: T, s: So2rState | null | undefined): T {
  const m = mine(s);
  if (!m) return g;
  if (m.mute) return { ...g, gain: 0 };
  return m.pan === 0 ? g : { ...g, pan: Math.max(-1, Math.min(1, m.pan)) };
}

/** The other radio of the pair (1 ↔ 2). */
export const other = (n: number) => (n === 1 ? 2 : 1);

/** The top bar's chip: TX and RX focus as this window sees them, and whether the other radio is on the air. */
export function chip(s: So2rState | null | undefined): { text: string; title: string; otherTx: boolean; meTx: boolean; hasTx: boolean } | null {
  if (!s?.enabled) return null;
  const me = s.me;
  const name = (n: number) => (n === 1 ? s.radio1 : s.radio2) || `radio ${n}`;
  const otherTx = me !== 0 && s.transmitting === other(me);
  const meTx = me !== 0 && s.transmitting === me;
  const hasTx = me !== 0 && s.txFocus === me;
  const heard = me === 0 ? '' : s.mute ? 'muted here' : s.pan < 0 ? 'left ear' : s.pan > 0 ? 'right ear' : 'both ears';
  const text = `TX${s.txFocus} ${s.rx}`;
  const title = [
    me ? `SO2R: this window is radio ${me} (${name(me)})` : 'SO2R: this window\'s radio is not one of the pair',
    `TX focus: radio ${s.txFocus} (${name(s.txFocus)})${hasTx ? ': this one may transmit' : me ? ': this one may not transmit' : ''}`,
    `RX focus: ${s.rx}${heard ? ` (${heard})` : ''}`,
    s.transmitting ? `On the air: radio ${s.transmitting}` : '',
    s.otrsp ? `OTRSP on port ${s.otrspPort}${s.otrspClients ? `, ${s.otrspClients} connected` : ''}` : '',
  ]
    .filter(Boolean)
    .join('\n');
  return { text, title, otherTx, meTx, hasTx };
}

export interface Config {
  enabled: boolean;
  radio1: string;
  radio2: string;
  otrsp: boolean;
}

async function call<T>(url: string, method: string, body?: object): Promise<T> {
  const r = await fetch(url, { method, cache: 'no-store', headers: body ? { 'content-type': 'application/json' } : undefined, body: body ? JSON.stringify(body) : undefined });
  const j = r.status === 204 ? null : ((await r.json().catch(() => null)) as (T & { error?: string }) | null);
  if (!r.ok) throw new Error(j?.error ?? `HTTP ${r.status}`);
  return j as T;
}

export const loadConfig = () => call<Config>('/api/so2r', 'GET');
export const saveConfig = (c: Config) => call<Config>('/api/so2r', 'PUT', c);
/** TX focus (never keys: refused while the other radio transmits) or RX focus. */
export const focus = (f: { tx: 1 | 2 } | { rx: RxMode }) => call<null>('/api/so2r/focus', 'POST', f);
