/** A linear amplifier with a link to the server computer (a serial port): the families there are drivers for, the
 *  ports, a port's test, its state in words, and its readings standing in for the radio's while it transmits. What the
 *  page shows comes from what the family can do (`AmpCaps`), never from its name. */
import { AmpReading, AmpState, type AmpStatus, type TxStatus } from '../wire/gen/control_pb';
import { estimatedAmp, type AmpIn } from './smeter';

/** The amplifier transmitting through (in operate, keyed): its readings are the antenna's (the radio's bridge sees its
 *  input). */
export function through(st: TxStatus | null | undefined): AmpStatus | undefined {
  const a = st?.amp;
  return a && a.link === 'up' && a.state === AmpState.AMP_TRANSMITTING ? a : undefined;
}

/** The amplifier in line, for the meters: one with a link in Operate or transmitting (its readings), else one set up
 *  with a gain and no link (estimated); null in Standby, or with none. */
export function inLine(st: TxStatus | null | undefined, radio: { ampOn: boolean; ampGainDb: number; ampRatedW?: number } | undefined): AmpIn | null {
  const a = st?.amp;
  if (a && a.link === 'up') {
    if (a.state !== AmpState.AMP_OPERATE && a.state !== AmpState.AMP_TRANSMITTING) return null;
    const l = limits(a, radio?.ampRatedW ?? 0);
    return { w: a.fwdW, ratedW: l.fwd, maxW: l.fwdMax, est: false, model: a.model };
  }
  return radio?.ampOn && radio.ampGainDb > 0 ? estimatedAmp(st, radio.ampGainDb, radio.ampRatedW ?? 0) : null;
}

/** It gives this reading. */
export function has(a: AmpStatus | undefined, r: AmpReading): boolean {
  return !!a?.caps?.readings.includes(r);
}

/** The power and SWR at the antenna: the amplifier's while it transmits (its reflected power from the SWR where it
 *  doesn't read it), else the radio's own (in standby it's bypassed); the amplifier's name when its readings are the
 *  ones. */
export function antenna(st: TxStatus | null | undefined): { fwd: number; rev: number; swr: number | undefined; amp: string } {
  const a = through(st);
  if (a) {
    const swr = a.fwdW >= 1 && a.swr >= 1 ? a.swr : undefined;
    const g = swr !== undefined ? (swr - 1) / (swr + 1) : 0;
    const rev = has(a, AmpReading.AMP_REV) ? a.revW : a.fwdW * g * g;
    return { fwd: a.fwdW, rev, swr, amp: a.model };
  }
  const fwd = st?.fwdW ?? 0;
  return { fwd, rev: st?.revW ?? 0, swr: fwd > 0.05 ? st?.swr : undefined, amp: '' };
}

/** A family, as GET /api/amps lists it. */
export interface AmpFamily {
  kind: string;
  maker: string;
  family: string;
  bauds: number[];
  defaultBaud: number;
  baudAuto: boolean;
  powerOn: boolean;
  powerOnHow: string;
  powerOff: boolean;
  bandSet: boolean;
  guard: boolean;
  serialPtt: boolean;
  driveFullW: number;
  driveMaxW: number;
  note: string;
  /** Reached over the network: 'tcp' or 'http' ('' a serial port only), its default port; and by a serial port. */
  net: string;
  netPort: number;
  serial: boolean;
}

/** A serial device's name, not a network address: /dev/..., COM3, \\.\COM10 (as the server tells them apart). */
export function looksSerial(s: string): boolean {
  const t = s.trim();
  return t.startsWith('/') || t.startsWith('\\\\') || /^com\d+$/i.test(t);
}

/** Whether a family's port setting is a network address: always for a network-only family; for one with both, anything
 *  that isn't a serial device's name. */
export function isNet(f: { net: string; serial: boolean } | undefined, port: string): boolean {
  if (!f?.net) return false;
  return !f.serial || !looksSerial(port);
}

/** The families this server has drivers for; throws the server's words if it won't say. */
export async function families(): Promise<AmpFamily[]> {
  const r = await fetch('/api/amps', { cache: 'no-store' });
  const j = (await r.json().catch(() => ({}))) as { amps?: AmpFamily[] };
  if (!r.ok || !j.amps) throw new Error(`the server said ${r.status}`);
  return j.amps;
}

/** Families by maker, in the order given (each maker once, where it first comes). */
export function byMaker(l: AmpFamily[]): [string, AmpFamily[]][] {
  const m = new Map<string, AmpFamily[]>();
  for (const f of l) m.set(f.maker, [...(m.get(f.maker) ?? []), f]);
  return [...m.entries()];
}

export interface SerialPort {
  name: string;
  description: string;
}

/** The server computer's serial ports (GET /api/serial); throws the server's words if it won't say. */
export async function ports(): Promise<SerialPort[]> {
  const r = await fetch('/api/serial', { cache: 'no-store' });
  const j = (await r.json().catch(() => ({}))) as { ports?: SerialPort[]; error?: string };
  if (!r.ok || (j.error && !j.ports?.length)) throw new Error(j.error ?? `the server said ${r.status}`);
  return j.ports ?? [];
}

export interface TestResult {
  ok: boolean;
  /** A running radio's link has the port open: this is what it knows (the port wasn't opened again). */
  live?: boolean;
  model?: string;
  firmware?: string;
  serial?: string;
  baud?: number;
  mode?: string;
  band?: string;
  error?: string;
}

/** Ask whatever is on `port` what it is, as that family asks (POST /api/serial/test): nothing that changes it is sent.
 *  `baud` 0: the family's own speed, or each in turn where it finds its speed. */
export async function test(kind: string, port: string, baud: number): Promise<TestResult> {
  const r = await fetch('/api/serial/test', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ port, kind, baud }) });
  const j = (await r.json().catch(() => ({}))) as TestResult;
  if (!r.ok) return { ok: false, error: j.error ?? `the server said ${r.status}` };
  return j;
}

export function testText(t: TestResult): string {
  if (!t.ok) return t.error ?? 'no answer';
  return [t.model, t.firmware && `firmware ${t.firmware}`, t.serial && `serial ${t.serial}`, t.baud && `${t.baud} bit/s`, t.mode, t.band].filter(Boolean).join(' · ');
}

/** A temperature as it reads ("°" alone where it may be °C or °F). */
export function tempText(a: AmpStatus, t: number): string {
  return `${Math.round(t)} ${a.tempUnitUnknown ? '°' : '°C'}`;
}

/** Its port open and nothing answering: switched off, most likely (an ordinary state, said plainly; the port's name
 *  is in the panel's tooltip, not here). */
export function offText(a: AmpStatus): string {
  const c = a.caps;
  const on = c?.powerOn ? ' Power on switches it on from here.' : ' Once it’s switched on it connects by itself.';
  // (a speed that's set, not found: the other reason it might not answer; on the network, its address)
  const net = c && isNet(c, a.port);
  const speed = net ? ' If it is on, check its address in Radios.' : c && !c.baudAuto && c.bauds.length > 1 ? ` If it is on, check it’s set to ${a.baud || c.defaultBaud} bit/s, as in Radios.` : '';
  return `The amplifier isn’t answering: it’s probably switched off.${on}${speed}`;
}

/** The link's state in a line, and its tone. Everything it reports is in it, as its own display shows it. */
export function statusText(a: AmpStatus): { text: string; tone: '' | 'warn' | 'dim' } {
  if (a.link === 'opening') return a.error ? { text: `Can't open ${a.port}: ${a.error} (trying again)`, tone: 'warn' } : { text: `Opening ${a.port}…`, tone: 'dim' };
  if (a.powering) return { text: `Switching the amplifier on…`, tone: 'dim' };
  if (a.link === 'no answer') return { text: offText(a), tone: 'dim' };
  const parts = [a.model, a.stateName, a.band || 'band not known'];
  if (a.tempC > 0) parts.push(tempText(a, a.tempC));
  if (a.follow && a.want) parts.push(`moving to ${a.want}`);
  if (a.fault) parts.push(`fault: ${a.fault}`);
  if (a.warning) parts.push(a.warning);
  if (a.note) parts.push(a.note);
  return { text: parts.filter(Boolean).join(' · '), tone: a.note ? 'warn' : '' };
}

/** The meters' limits (W, °C): the model's where it gives them (its rated output as set in Radios, if it is), else from
 *  its rated output; the SWR it's rated to work
 *  into at full power (about 2.5:1) and where that meter turns amber. */
export const SWR_RATED = 2.5;
export const SWR_WARN = 2;

export interface Limits {
  fwd: number;
  fwdMax: number;
  rev: number;
  revMax: number;
  hotC: number;
}

export function limits(a: AmpStatus, ratedW = 0): Limits {
  // (the max power set in Radios, if any, in place of the model's: the most it should give as far above it as the
  // model's is above its own, else 15 %)
  const margin = a.ratedW > 0 && a.maxW > a.ratedW ? a.maxW / a.ratedW : 1.15;
  const fwd = ratedW > 0 ? ratedW : a.ratedW || 1000;
  const fwdMax = ratedW > 0 ? Math.round(ratedW * margin) : a.maxW || Math.round(fwd * 1.15);
  const rev = a.revRatedW || Math.round(fwd * 0.18);
  return { fwd, fwdMax, rev, revMax: a.revMaxW || Math.round(rev * 1.3), hotC: a.hotC || 65 };
}

/** The state's word for the pill. */
export function stateText(a: AmpStatus): string {
  if (a.powering) return 'Switching on…';
  if (a.link === 'no answer') return 'Off';
  if (a.link !== 'up') return 'Not connected';
  return a.stateName || '…';
}
