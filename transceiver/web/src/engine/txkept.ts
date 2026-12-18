// The transmitter's settings, kept in this browser for each radio: the server holds them only for the connection,
// so without this a reload (or a server restart) would start from its defaults. Saved as the server reports them;
// sent back when the page connects again.
//
// Which fields are kept comes from the schema: every field of TxSettings is kept unless it's listed in NOT_KEPT
// (with the reason), so a setting added later is kept without anything here changing (and txkept.test.ts fails if
// one isn't).

import { create, fromBinary, toBinary } from '@bufbuild/protobuf';
import { type TxSettings, TxSettingsSchema } from '../wire/gen/control_pb';

/** Not kept, and why: they follow the transmitter's receiver (frequency, mode) and the transverter in use, which
 * are kept with the receivers; the profile isn't reported by the server (the page keeps it, per kind of mode). */
export const NOT_KEPT: Record<string, string> = {
  freqMhz: 'follows the transmitter’s receiver',
  mode: 'follows the transmitter’s receiver',
  rade: 'follows the transmitter’s receiver (its mode)',
  radeVersion: 'follows the station’s RADE version (hl2trx.rade.version)',
  transverter: 'follows the transverter in use (kept on its own)',
  profile: 'not reported by the server: kept by the page with the kind of mode',
};

/** Kept for each kind of mode (an SSB chain doesn't suit FM): the passband and the audio chain. */
export const PER_FAMILY = ['lowHz', 'highHz', 'audio'];

/** One kind of mode's settings: the passband, the audio chain, and the profile they came from. */
export interface FamKept {
  s: TxSettings;
  profile: number;
  named: string | null;
}

export interface TxKept {
  /** Everything else: drive, level, PA, the test signal (never on), tune level, CW, muting, PTT out, loopback… */
  common: TxSettings | null;
  fam: Record<string, FamKept>;
}

interface Store {
  getItem(k: string): string | null;
  setItem(k: string, v: string): void;
}

const key = (radio: string) => `hl2trx.tx.${radio}`;
const b64 = (b: Uint8Array) => btoa(String.fromCharCode(...b));
const unb64 = (s: string) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));

/** The fields of `s` that `want` names, in a new message. */
function pick(s: TxSettings, want: (name: string) => boolean): TxSettings {
  const out = create(TxSettingsSchema) as unknown as Record<string, unknown>;
  const src = s as unknown as Record<string, unknown>;
  for (const f of TxSettingsSchema.fields) {
    if (want(f.localName) && src[f.localName] !== undefined) out[f.localName] = src[f.localName];
  }
  return out as unknown as TxSettings;
}

/** The common part of what the server reports (the test signal saved off: a reload never transmits). */
export function commonOf(s: TxSettings): TxSettings {
  const c = pick(s, (n) => !(n in NOT_KEPT) && !PER_FAMILY.includes(n));
  if (c.test) c.test = { ...c.test, on: false };
  return c;
}

/** The per-family part. */
export function familyOf(s: TxSettings): TxSettings {
  return pick(s, (n) => PER_FAMILY.includes(n));
}

function parse(v: unknown): TxSettings | null {
  if (typeof v !== 'string') return null;
  try {
    return fromBinary(TxSettingsSchema, unb64(v));
  } catch {
    return null;
  }
}

export function load(st: Store, radio: string): TxKept {
  try {
    const j = JSON.parse(st.getItem(key(radio)) ?? 'null') as { common?: unknown; fam?: Record<string, { s?: unknown; profile?: unknown; named?: unknown }> } | null;
    const fam: Record<string, FamKept> = {};
    for (const [k, v] of Object.entries(j?.fam ?? {})) {
      const s = parse(v?.s);
      if (s) fam[k] = { s, profile: Number.isInteger(v?.profile) ? (v!.profile as number) : 0, named: typeof v?.named === 'string' ? v.named : null };
    }
    const common = parse(j?.common);
    if (common?.test) common.test = { ...common.test, on: false };
    return { common, fam };
  } catch {
    return { common: null, fam: {} };
  }
}

/** The settings' content, as a string: two copies of the same settings give the same key. */
export function keyOf(s: TxSettings): string {
  return b64(toBinary(TxSettingsSchema, s));
}

/** What the server reports now, for this kind of mode (with the profile the page has for it). */
export function save(st: Store, radio: string, s: TxSettings, family: string, profile: number, named: string | null): void {
  const k = load(st, radio);
  const fam: Record<string, { s: string; profile: number; named: string | null }> = {};
  for (const [f, v] of Object.entries(k.fam)) fam[f] = { s: b64(toBinary(TxSettingsSchema, v.s)), profile: v.profile, named: v.named };
  if (family) fam[family] = { s: b64(toBinary(TxSettingsSchema, familyOf(s))), profile, named };
  st.setItem(key(radio), JSON.stringify({ common: b64(toBinary(TxSettingsSchema, commonOf(s))), fam }));
}
