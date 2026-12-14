// The audio devices this browser uses: where the receivers' audio plays and the microphone it takes (a virtual audio
// cable's ends, for digital-mode programs), kept here; '' is the system's default.

export interface Devices {
  input: string;
  output: string;
}

const KEY = 'hl2trx.devices';

export function load(): Devices {
  try {
    const j = JSON.parse(localStorage.getItem(KEY) ?? 'null') as Partial<Devices> | null;
    return { input: typeof j?.input === 'string' ? j.input : '', output: typeof j?.output === 'string' ? j.output : '' };
  } catch {
    return { input: '', output: '' };
  }
}

export function save(d: Devices): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(d));
  } catch {
    /* (kept for the page) */
  }
}

/** An audio context to an output device ('' the default), where the browser can choose. */
export async function sinkTo(ctx: AudioContext | null, id: string): Promise<void> {
  const c = ctx as (AudioContext & { setSinkId?: (id: string) => Promise<void> }) | null;
  if (c?.setSinkId) await c.setSinkId(id);
}

/** Whether this browser can send audio to a chosen output (Chrome and Edge can; Safari and Firefox not yet). */
export function canPickOutput(): boolean {
  return typeof AudioContext !== 'undefined' && 'setSinkId' in AudioContext.prototype;
}

export interface Listed {
  id: string;
  label: string;
}

/** The inputs and outputs, named (names need the microphone allowed once: `named` false until then). */
export async function list(): Promise<{ inputs: Listed[]; outputs: Listed[]; named: boolean }> {
  const all = await navigator.mediaDevices.enumerateDevices();
  const pick = (k: MediaDeviceKind) =>
    all
      .filter((d) => d.kind === k && d.deviceId && d.deviceId !== 'default' && d.deviceId !== 'communications')
      .map((d, i) => ({ id: d.deviceId, label: d.label || `${k === 'audioinput' ? 'Input' : 'Output'} ${i + 1}` }));
  return { inputs: pick('audioinput'), outputs: pick('audiooutput'), named: all.some((d) => d.label) };
}

// The lists shown follow the devices: as one comes or goes, and as their names become known.
const followers = new Set<() => void>();
let watching = false;

/** Told when the devices, or what may be known of them, change; returns the way to stop. */
export function follow(f: () => void): () => void {
  followers.add(f);
  if (!watching) {
    watching = true;
    navigator.mediaDevices?.addEventListener?.('devicechange', relist);
    // (allowed, or not, from the browser's own controls)
    navigator.permissions
      ?.query({ name: 'microphone' as PermissionName })
      .then((p) => (p.onchange = relist))
      .catch(() => undefined);
  }
  return () => void followers.delete(f);
}

/** The lists read again (the microphone was just allowed: the names can be had). */
export function relist(): void {
  for (const f of followers) f();
}

/** The microphone asked for and let go of at once: it's what makes a browser tell the devices' names, the speakers'
 * too. Throws if it isn't allowed. */
export async function askNames(): Promise<void> {
  const s = await navigator.mediaDevices.getUserMedia({ audio: true });
  for (const t of s.getTracks()) t.stop();
  relist();
}

let asked = false;

/** The names had without being asked for by hand: nothing to do where they're known, else the browser asks the user,
 * once a page, and not where they've said no. */
export async function ensureNames(): Promise<void> {
  if (asked || !navigator.mediaDevices) return;
  asked = true;
  try {
    if ((await list()).named) return relist();
    const p = await navigator.permissions?.query({ name: 'microphone' as PermissionName }).catch(() => null);
    if (p?.state === 'denied') return;
    await askNames();
  } catch {
    /* (refused, or no microphone: the lists say "Show the devices' names", and why if it's asked) */
  }
}

/** A device's name among those listed, or "Default" ('' or one that has gone). */
export function nameOf(id: string, l: Listed[]): string {
  return (id && l.find((d) => d.id === id)?.label) || 'Default';
}

/** Whether a device's name looks like a virtual audio cable's (to suggest it for programs). */
export function looksVirtual(label: string): boolean {
  return /blackhole|vb-?audio|cable|loopback|soundflower|virtual|pulse.*monitor|null sink/i.test(label);
}
