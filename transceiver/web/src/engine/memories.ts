// Memories: named frequencies with their mode and passband, kept in this browser (each browser is a user until
// accounts exist). Recalling one tunes the selected receiver; the transmitter follows it (unless split).

export interface Memory {
  name: string;
  /** Millihertz, as the receiver's `freqMhz` (a string: JSON has no bigint). */
  freq: string;
  mode: number;
  lowHz: number;
  highHz: number;
  /** The transverter it was saved on ('' or missing: none): recalled with it. */
  xvtr?: string;
}

export interface Store {
  getItem(k: string): string | null;
  setItem(k: string, v: string): void;
}

const KEY = 'hl2trx.memories';
export const MAX_MEMORIES = 200;

function valid(m: unknown): m is Memory {
  const x = m as Memory;
  return (
    !!x && typeof x.name === 'string' && typeof x.freq === 'string' && /^\d+$/.test(x.freq) &&
    Number.isFinite(x.mode) && Number.isFinite(x.lowHz) && Number.isFinite(x.highHz) &&
    (x.xvtr === undefined || typeof x.xvtr === 'string')
  );
}

export function load(s: Store): Memory[] {
  try {
    const v = JSON.parse(s.getItem(KEY) ?? '[]') as unknown;
    return Array.isArray(v) ? v.filter(valid) : [];
  } catch {
    return [];
  }
}

/** By frequency: a band's memories together. */
function sorted(list: Memory[]): Memory[] {
  return [...list].sort((a, b) => (BigInt(a.freq) < BigInt(b.freq) ? -1 : BigInt(a.freq) > BigInt(b.freq) ? 1 : a.name.localeCompare(b.name)));
}

/** The name a memory is kept under. */
export function nameOf(m: Memory): string {
  return m.name.trim().slice(0, 40) || defaultName(BigInt(m.freq));
}

/** Whether saving `m` would need room there isn't (one of the same name is replaced: that needs none). */
export function full(s: Store, m: Memory): boolean {
  const list = load(s);
  return list.length >= MAX_MEMORIES && !list.some((x) => x.name === nameOf(m));
}

/** Save one: a memory with the same name is replaced. Returns the new list (unchanged when `full`). */
export function save(s: Store, m: Memory): Memory[] {
  if (full(s, m)) return load(s);
  const name = nameOf(m);
  const list = load(s).filter((x) => x.name !== name);
  list.push({ ...m, name });
  const out = sorted(list).slice(0, MAX_MEMORIES);
  s.setItem(KEY, JSON.stringify(out));
  return out;
}

export function remove(s: Store, name: string): Memory[] {
  const out = load(s).filter((x) => x.name !== name);
  s.setItem(KEY, JSON.stringify(out));
  return out;
}

/** "14.205.000" style, from millihertz. */
export function defaultName(freq: bigint): string {
  const hz = Number(freq / 1000n);
  const mhz = Math.floor(hz / 1e6);
  const khz = Math.floor((hz % 1e6) / 1e3);
  const h = hz % 1e3;
  return `${mhz}.${String(khz).padStart(3, '0')}.${String(h).padStart(3, '0')}`;
}
