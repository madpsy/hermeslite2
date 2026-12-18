// Named TX profiles: the audio chain and passband under a name, kept in this browser, exported and imported as a
// file; one may be each mode family's own (put on when the transmitter changes to that family). The repeater's
// CTCSS tone isn't a voice setting and stays out, as does the microphone's correction ("match my voice": it belongs
// to the microphone, not the sound chosen).
import { fromJson, toJson, type JsonObject } from '@bufbuild/protobuf';
import { TxAudioSchema, TxProfile, type TxAudio, type TxSettings } from '../wire/gen/control_pb';

export interface Named {
  name: string;
  lowHz: number;
  highHz: number;
  audio: JsonObject;
}
export interface Profiles {
  list: Named[];
  /** Mode family ('ssb', 'am', 'fm', 'data', 'rade') → profile name. */
  byFamily: Record<string, string>;
}

const KEY = 'hl2trx.txProfiles';
const FORMAT = 'hl2trx-tx-profiles';
export const FAMILIES = ['ssb', 'am', 'fm', 'data', 'rade'];

export function empty(): Profiles {
  return { list: [], byFamily: {} };
}

export function cleanName(s: string): string {
  return s.replace(/\s+/g, ' ').trim().slice(0, 40);
}

/** The settings now, as a named profile (null: nothing to take yet). */
export function capture(name: string, s: TxSettings | undefined): Named | null {
  const n = cleanName(name);
  if (!n || !s?.audio) return null;
  const audio = toJson(TxAudioSchema, s.audio) as JsonObject;
  delete audio.fmCtcssHz;
  delete audio.voiceEqOn;
  delete audio.voiceEq;
  return { name: n, lowHz: s.lowHz ?? 100, highHz: s.highHz ?? 2900, audio };
}

/** What to send to put a profile on. */
export function recall(n: Named): Partial<TxSettings> {
  const audio: TxAudio = fromJson(TxAudioSchema, n.audio, { ignoreUnknownFields: true });
  audio.fmCtcssHz = undefined;
  audio.voiceEqOn = undefined;
  audio.voiceEq = [];
  return { profile: TxProfile.PROFILE_CUSTOM, lowHz: n.lowHz, highHz: n.highHz, audio };
}

export function find(p: Profiles, name: string | undefined): Named | undefined {
  return name === undefined ? undefined : p.list.find((x) => x.name === name);
}

export function put(p: Profiles, n: Named): Profiles {
  const list = p.list.filter((x) => x.name !== n.name).concat(n);
  list.sort((a, b) => a.name.localeCompare(b.name));
  return { ...p, list };
}

export function remove(p: Profiles, name: string): Profiles {
  const byFamily = Object.fromEntries(Object.entries(p.byFamily).filter(([, v]) => v !== name));
  return { list: p.list.filter((x) => x.name !== name), byFamily };
}

export function setDefault(p: Profiles, fam: string, name: string | null): Profiles {
  const byFamily = { ...p.byFamily };
  if (name === null) delete byFamily[fam];
  else byFamily[fam] = name;
  return { ...p, byFamily };
}

/** The families a profile is put on for. */
export function familiesOf(p: Profiles, name: string): string[] {
  return FAMILIES.filter((f) => p.byFamily[f] === name);
}

/** The family's own profile, if it has one. */
export function forFamily(p: Profiles, fam: string): Named | undefined {
  return find(p, p.byFamily[fam]);
}

function valid(x: unknown): x is Named {
  const n = x as Named;
  return (
    !!n &&
    typeof n.name === 'string' &&
    !!cleanName(n.name) &&
    Number.isFinite(n.lowHz) &&
    Number.isFinite(n.highHz) &&
    !!n.audio &&
    typeof n.audio === 'object' &&
    !Array.isArray(n.audio)
  );
}

function checked(x: unknown): Named | null {
  if (!valid(x)) return null;
  try {
    // (it must make a message: unknown fields are let through for files from newer versions)
    fromJson(TxAudioSchema, x.audio, { ignoreUnknownFields: true });
  } catch {
    return null;
  }
  return { name: cleanName(x.name), lowHz: x.lowHz, highHz: x.highHz, audio: x.audio };
}

export function exportText(p: Profiles, names?: string[]): string {
  const list = names ? p.list.filter((x) => names.includes(x.name)) : p.list;
  const byFamily = Object.fromEntries(Object.entries(p.byFamily).filter(([, v]) => list.some((x) => x.name === v)));
  return JSON.stringify({ format: FORMAT, version: 1, profiles: list, byFamily }, null, 2);
}

/** A file's profiles added (same names replaced); its family choices taken where this browser has none. */
export function importText(p: Profiles, text: string): { profiles: Profiles; added: string[]; skipped: number } {
  let j: { format?: string; profiles?: unknown[]; byFamily?: Record<string, unknown> };
  try {
    j = JSON.parse(text);
  } catch {
    throw new Error('not a JSON file');
  }
  if (j?.format !== FORMAT || !Array.isArray(j.profiles)) throw new Error('not a TX profiles file');
  let out = p;
  const added: string[] = [];
  let skipped = 0;
  for (const x of j.profiles) {
    const n = checked(x);
    if (!n) {
      skipped++;
      continue;
    }
    out = put(out, n);
    added.push(n.name);
  }
  for (const [fam, name] of Object.entries(j.byFamily ?? {}))
    if (FAMILIES.includes(fam) && typeof name === 'string' && added.includes(name) && !out.byFamily[fam]) out = setDefault(out, fam, name);
  return { profiles: out, added, skipped };
}

export function load(): Profiles {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? 'null');
    if (v && Array.isArray(v.list)) {
      let p = empty();
      for (const x of v.list) {
        const n = checked(x);
        if (n) p = put(p, n);
      }
      for (const [fam, name] of Object.entries(v.byFamily ?? {})) if (typeof name === 'string' && find(p, name)) p = setDefault(p, fam, name);
      return p;
    }
  } catch {
    /* fall through */
  }
  return empty();
}

export function save(p: Profiles): void {
  localStorage.setItem(KEY, JSON.stringify(p));
}
