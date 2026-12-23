// A radio's MAC address, changed from the Radios window. Hermes-Lites often leave the factory with the same one, and
// two of them on a network clash. Only the last two bytes can change; the server stores them in the radio, which
// restarts with them.

import type { RadioInfo } from '../wire/gen/control_pb';
import { macKey } from './kept';

export const PREFIX = '00:1c:c0:a2:';
/** As they ship (the second with some I/O boards). */
export const SHIPPED = ['00:1c:c0:a2:13:dd', '00:1c:c0:a2:13:df'];
export const isShipped = (mac: string): boolean => SHIPPED.includes(mac);

export interface MacJob {
  radio: number;
  radio_name: string;
  from: string;
  to: string;
  moves: boolean;
  stage: 'check' | 'store' | 'restart' | 'done' | 'failed';
  error: string | null;
  stored: boolean;
  address: string | null;
  was_at: string | null;
  warnings: string[];
  started_ms: number;
  ended_ms: number | null;
}

/** What was typed as a whole address: the last two bytes ("3f:16", "3f-16", "3f16"), or all six. Null: not one. */
export function read(s: string): string | null {
  let t = s.trim().toLowerCase().replace(/-/g, ':');
  if (t.startsWith(PREFIX)) t = t.slice(PREFIX.length);
  if (/^[0-9a-f]{4}$/.test(t)) t = `${t.slice(0, 2)}:${t.slice(2)}`;
  const m = /^([0-9a-f]{1,2}):([0-9a-f]{1,2})$/.exec(t);
  return m ? `${PREFIX}${m[1]!.padStart(2, '0')}:${m[2]!.padStart(2, '0')}` : null;
}

type Known = Pick<RadioInfo, 'radioId' | 'mac' | 'name'>;

/** Why this can't be the radio's new address ("" it can). */
export function problem(typed: string, radio: number, radios: readonly Known[]): string {
  if (!typed.trim()) return '';
  const mac = read(typed);
  if (!mac) return 'Two pairs of hexadecimal digits, such as 3f:16.';
  if (isShipped(mac)) return 'That’s the address they ship with, the one that clashes: choose another.';
  const other = radios.find((r) => macKey(r.mac) === mac);
  if (other) return other.radioId === radio ? 'That’s its address already.' : `That’s ${other.name}’s address: choose another.`;
  return '';
}

/** The last two bytes of an address no radio here has, at random. */
export function suggest(radios: readonly Known[], random: () => number = Math.random): string {
  for (;;) {
    const b = () => Math.floor(random() * 254 + 1).toString(16).padStart(2, '0');
    const tail = `${b()}:${b()}`;
    if (!isShipped(PREFIX + tail) && !radios.some((r) => macKey(r.mac) === PREFIX + tail)) return tail;
  }
}

async function api(init?: RequestInit): Promise<MacJob | null> {
  const r = await fetch('/api/radio-mac', { cache: 'no-store', ...init });
  const j = (await r.json().catch(() => ({}))) as { job?: MacJob | null; error?: string };
  if (!r.ok) throw new Error(j.error ?? `the server said ${r.status}`);
  return j.job ?? null;
}

export const job = () => api();
export const change = (radio: number, mac: string, moves: boolean) =>
  api({ method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ radio, mac, moves }) });

export const running = (j: MacJob | null | undefined): boolean => !!j && j.ended_ms === null;

/** Where a change has got to, in words. */
export function stageText(j: MacJob): string {
  switch (j.stage) {
    case 'check':
      return 'Checking the radio…';
    case 'store':
      return 'Storing the new address in the radio, and reading it back…';
    case 'restart':
      return 'Waiting for the radio to restart with it…';
    case 'done':
      return `Done: ${j.moves ? j.radio_name : 'the radio'} is now ${j.to}${j.address ? `, at ${j.address}${j.was_at ? ` (it was at ${j.was_at})` : ''}` : ''}.`;
    case 'failed':
      return j.error ?? 'It failed.';
  }
}

/** The addresses that changed in a radio list, against those the connection showed before (`seen`, by radio id,
 *  brought up to date): [from, to]. */
export function changed(seen: Map<number, string>, radios: readonly Known[]): [string, string][] {
  const out: [string, string][] = [];
  for (const r of radios) {
    const now = macKey(r.mac);
    const was = seen.get(r.radioId);
    if (was && was !== now) out.push([was, now]);
    seen.set(r.radioId, now);
  }
  return out;
}

/** What a session keeps for a radio (under its address, or naming it), kept for its new one: the server has done the
 *  same to the saved session, and a page open on it holds its own copy. */
export function follow(store: Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>, all: Record<string, string>, from: string, to: string): void {
  for (const [k, v] of Object.entries(all)) {
    const k2 = k.replaceAll(from, to);
    const v2 = v.replaceAll(from, to);
    if (k2 !== k) store.removeItem(k);
    if (k2 !== k || v2 !== v) store.setItem(k2, v2);
  }
}
