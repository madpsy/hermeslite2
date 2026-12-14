/** An ACOM amplifier on a serial port of the server computer: its ports, a port's test, and its state in words. */
import type { AcomStatus, TxStatus } from '../wire/gen/control_pb';

/** Transmitting (in operate, keyed). */
export const MODE_TX = 7;

/** An ACOM amplifier transmitting through: its readings are the antenna's (the radio's bridge sees its input). */
export function through(st: TxStatus | null | undefined): AcomStatus | undefined {
  const a = st?.acom;
  return a && a.link === 'up' && a.mode === MODE_TX ? a : undefined;
}

/** The power and SWR at the antenna: an ACOM's while it transmits, else the radio's own (in standby it's bypassed);
 *  the amplifier's name when its readings are the ones. */
export function antenna(st: TxStatus | null | undefined): { fwd: number; rev: number; swr: number | undefined; amp: string } {
  const a = through(st);
  if (a) return { fwd: a.fwdW, rev: a.revW, swr: a.fwdW >= 1 && a.swr >= 1 ? a.swr : undefined, amp: a.model };
  const fwd = st?.fwdW ?? 0;
  return { fwd, rev: st?.revW ?? 0, swr: fwd > 0.05 ? st?.swr : undefined, amp: '' };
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
  mode?: string;
  band?: string;
  error?: string;
}

/** Ask whatever is on `port` for an ACOM amplifier's versions (POST /api/serial/test): nothing else is sent. */
export async function test(port: string): Promise<TestResult> {
  const r = await fetch('/api/serial/test', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ port }) });
  const j = (await r.json().catch(() => ({}))) as TestResult;
  if (!r.ok) return { ok: false, error: j.error ?? `the server said ${r.status}` };
  return j;
}

export function testText(t: TestResult): string {
  if (!t.ok) return t.error ?? 'no answer';
  return [t.model, t.firmware && `firmware ${t.firmware}`, t.serial && `serial ${t.serial}`, t.mode, t.band].filter(Boolean).join(' · ');
}

/** The link's state in a line, and its tone. */
export function statusText(a: AcomStatus): { text: string; tone: '' | 'warn' | 'dim' } {
  if (a.link === 'opening') return a.error ? { text: `Can't open ${a.port}: ${a.error} (trying again)`, tone: 'warn' } : { text: `Opening ${a.port}…`, tone: 'dim' };
  if (a.powering) return { text: `Switching the amplifier on…`, tone: 'dim' };
  if (a.link === 'no answer') return { text: `${a.port} is open, but the amplifier doesn't answer (is it on?)`, tone: 'warn' };
  const parts = [a.model, a.modeName, a.band || 'band not known'];
  if (a.tempC > 0) parts.push(`${Math.round(a.tempC)} °C`);
  if (a.follow && a.want && a.want !== a.band) parts.push(`moving to ${a.want}`);
  if (a.fault) parts.push(`reports: ${a.fault}`);
  if (a.note) parts.push(a.note);
  return { text: parts.filter(Boolean).join(' · '), tone: a.note ? 'warn' : '' };
}

/** A model's meter limits (W): its rated output and the most it should give, the reflected power it's rated to take and
 *  the most it takes (ACOM Controller's, SM7IUN; ACOM Director's scales agree); and where its temperature is a warning
 *  (°C). Not known: none. */
export interface Limits {
  fwd: number;
  fwdMax: number;
  rev: number;
  revMax: number;
  hotC: number;
}

const LIMITS: Record<string, Limits> = {
  '500S': { fwd: 500, fwdMax: 600, rev: 99, revMax: 130, hotC: 65 },
  '600S': { fwd: 600, fwdMax: 700, rev: 114, revMax: 150, hotC: 65 },
  '700S': { fwd: 700, fwdMax: 800, rev: 129, revMax: 170, hotC: 65 },
  '1200S': { fwd: 1200, fwdMax: 1400, rev: 228, revMax: 300, hotC: 65 },
  '2020S': { fwd: 1800, fwdMax: 2000, rev: 228, revMax: 300, hotC: 65 },
};

/** The SWR an ACOM is rated to work into at full power (its rated reflected power: about 2.5:1), and where the meter
 *  turns amber. */
export const SWR_RATED = 2.5;
export const SWR_WARN = 2;

export function limits(model: string): Limits | null {
  const m = /(\d{3,4})S/.exec(model);
  return (m && LIMITS[`${m[1]}S`]) ?? null;
}

/** The model's rated output (W), from its name ("ACOM 700S": 700); 0 if not known. */
export function rated(model: string): number {
  const m = /(\d{3,4})S/.exec(model);
  return m?.[1] ? +m[1] : 0;
}
