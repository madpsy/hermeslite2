// The server computer's own audio devices (server/src/hostaudio.rs): each receiver can play on one instead of this
// browser (it still comes here, for the decoders and recordings: only not played here), and the microphone can be
// one of them instead of this browser's. Named by the server: no browser permission needed. Chosen per receiver
// letter and for the microphone (prefs); a device that has gone plays on (or takes from) the server's default
// instead, and the page is told.

import { create } from 'zustand';
import * as P from './prefs';

export interface HostDev {
  id: string;
  name: string;
  default: boolean;
}

export interface HostList {
  system: string;
  inputs: HostDev[];
  outputs: HostDev[];
  error?: string | null;
}

interface HostState {
  /** The server's devices (null: not read yet, or not allowed: `denied` says why). */
  list: HostList | null;
  denied: string;
  /** The choices (prefs), kept here so what depends on them follows a change. */
  out: Record<string, string>;
  input: string;
}

export const useHost = create<HostState>(() => ({ list: null, denied: '', out: P.get('hostOut'), input: P.get('hostIn') }));

let reading: Promise<void> | null = null;

/** The server's devices read again (they come and go). */
export function refresh(): Promise<void> {
  reading ??= (async () => {
    try {
      const r = await fetch('/api/audio/host', { cache: 'no-store' });
      const j = (await r.json().catch(() => ({}))) as HostList & { error?: string };
      if (!r.ok) useHost.setState({ list: null, denied: j.error ?? `the server said ${r.status}` });
      else useHost.setState({ list: j, denied: '' });
    } catch {
      useHost.setState({ denied: 'the server can’t be reached' });
    } finally {
      reading = null;
    }
  })();
  return reading;
}

/** The device receiver `letter` plays on ('': this browser). */
export const outOf = (letter: string, out = useHost.getState().out): string => out[letter] ?? '';

export function setOut(letter: string, id: string): void {
  const out = { ...useHost.getState().out };
  if (id) out[letter] = id;
  else delete out[letter];
  P.put('hostOut', out);
  useHost.setState({ out });
}

export function setInput(id: string): void {
  P.put('hostIn', id);
  useHost.setState({ input: id });
}

/** A device's name among the server's ('' if it isn't listed: gone, or the list not read). */
export function nameOf(id: string, kind: 'inputs' | 'outputs', l = useHost.getState().list): string {
  return l?.[kind].find((d) => d.id === id)?.name ?? '';
}

export interface Route {
  device: string;
  gain: number;
  pan: number;
  /** The page sends this receiver's audio (RADE's speech, decoded here): the server plays that instead. */
  pageAudio?: boolean;
}

/** What to send for a receiver's route: null if it's what was last sent (the mix moves often; the device rarely). A
 * gain or pan change under a hundredth isn't worth a message. */
export function routeChange(last: Route | undefined, now: Route): Route | null {
  if (!last) return now.device ? now : null;
  if (last.device !== now.device) return now;
  if (!now.device) return null;
  if (!!last.pageAudio !== !!now.pageAudio) return now;
  return Math.abs(last.gain - now.gain) >= 0.005 || Math.abs(last.pan - now.pan) >= 0.005 ? now : null;
}

/** The routes sent on this connection, by receiver id (cleared when it's a new one: its receivers are new). */
const sent = new Map<number, Route>();

export function resetRoutes(): void {
  sent.clear();
}

/** Receiver `id`'s route as the mix has it now, sent if it changed. */
export function route(id: number, now: Route, send: (m: { case: 'hostAudioRoute'; value: { receiverId: number; device: string; gain: number; pan: number; pageAudio: boolean } }) => void): void {
  const c = routeChange(sent.get(id), now);
  if (!c) return;
  sent.set(id, c);
  send({ case: 'hostAudioRoute', value: { receiverId: id, device: c.device, gain: c.gain, pan: c.pan, pageAudio: !!c.pageAudio } });
}

/** Whether the server is told it gets this receiver's audio from the page now (frames sent then, not otherwise). */
export function pageAudio(id: number): boolean {
  const r = sent.get(id);
  return !!r?.device && !!r.pageAudio;
}

/** Receivers gone: their routes forgotten (the server dropped them with the receivers). */
export function prune(ids: number[]): void {
  for (const id of [...sent.keys()]) if (!ids.includes(id)) sent.delete(id);
}
