// A session's WSJT-X UDP messages: the server sends its decoders' decodes, their QSOs as they go and those logged, as
// WSJT-X does, to a program listening on a host and port (GridTracker, JTAlert, a logger), under an id of the
// session's own, and takes what it asks back if that's switched on. Kept by the server
// (its own call, not the page's state: the id is checked against every other session's).

export interface UdpConfig {
  on: boolean;
  host: string;
  port: number;
  /** "": the server makes one from the session's name. */
  id: string;
  /** The program's requests taken (answer a decode, stop transmitting, clear, highlight...). */
  accept: boolean;
  /** And they may transmit. */
  transmit: boolean;
}

export interface UdpStatus {
  to: string | null;
  sent: number;
  errors: number;
  last_error: string;
  /** Requests can come from there (one computer, not a group's address), and are taken. */
  hears: boolean;
  taken: number;
  refused: number;
  last_refused: string;
  /** The programs that have sent something back, the latest first. */
  heard: { from: string; says: string; at_ms: number; asked: string }[];
}

export const UDP_DEFAULT: UdpConfig = { on: false, host: '127.0.0.1', port: 2237, id: '', accept: false, transmit: false };

/** A setting as the server gives it (anything missing: the default). */
export function cleanUdp(v: unknown): UdpConfig {
  const o = (v && typeof v === 'object' ? v : {}) as Partial<Record<keyof UdpConfig, unknown>>;
  const port = Number(o.port);
  return {
    on: o.on === true,
    host: typeof o.host === 'string' && o.host ? o.host : UDP_DEFAULT.host,
    port: Number.isInteger(port) && port > 0 && port < 65536 ? port : UDP_DEFAULT.port,
    id: typeof o.id === 'string' ? o.id : '',
    accept: o.accept === true,
    transmit: o.accept === true && o.transmit === true,
  };
}

export function sameUdp(a: UdpConfig, b: UdpConfig): boolean {
  return a.on === b.on && a.host.trim() === b.host.trim() && a.port === b.port && a.id.trim() === b.id.trim() && a.accept === b.accept && a.transmit === b.transmit;
}

async function call(id: string, init?: RequestInit): Promise<{ config: UdpConfig; status: UdpStatus | null }> {
  const r = await fetch(`/api/sessions/${encodeURIComponent(id)}/wsjtx-udp`, { cache: 'no-store', headers: { 'content-type': 'application/json' }, ...init });
  if (!r.ok) {
    const t = await r.text().catch(() => '');
    let e = t;
    try {
      e = ((JSON.parse(t) as { error?: string }).error ?? t) || '';
    } catch {
      /* (plain text) */
    }
    throw new Error(e || `HTTP ${r.status}`);
  }
  const j = (await r.json()) as { config: unknown; status: UdpStatus | null };
  return { config: cleanUdp(j.config), status: j.status };
}

/** The session's setting, and how it's going (null: not running). */
export function loadUdp(session: string): Promise<{ config: UdpConfig; status: UdpStatus | null }> {
  return call(session);
}

/** The setting changed: the server's answer (its id, made if none was given), or why not (an id another session has). */
export function saveUdp(session: string, c: UdpConfig): Promise<{ config: UdpConfig; status: UdpStatus | null }> {
  return call(session, { method: 'PUT', body: JSON.stringify({ on: c.on, host: c.host.trim(), port: c.port, id: c.id.trim(), accept: c.accept, transmit: c.accept && c.transmit }) });
}

const ago = (ms: number) => (ms < 90_000 ? `${Math.max(0, Math.round(ms / 1000))} s ago` : ms < 5_400_000 ? `${Math.round(ms / 60_000)} min ago` : `${Math.round(ms / 3_600_000)} h ago`);

/** How it's going, in a line: which programs talk to it. */
export function udpLine(c: UdpConfig, s: UdpStatus, now: number): string {
  if (s.last_error && !s.sent) return `Can’t send to ${c.host}:${c.port}: ${s.last_error}`;
  const p = s.heard;
  if (p.length) {
    const who = p.map((x) => `${x.from}${x.says ? ` (${x.says})` : ''}`).join(', ');
    const last = p[0]!;
    const what = last.asked ? `, last asked “${last.asked}” ${ago(now - last.at_ms)}` : `, last heard ${ago(now - last.at_ms)}`;
    return `${p.length === 1 ? 'A program' : `${p.length} programs`} talking to it: ${who}${what}${c.accept || !last.asked ? '' : ' (not done: its requests are off)'}`;
  }
  const to = `${s.sent} message${s.sent === 1 ? '' : 's'} sent to ${s.to ?? `${c.host}:${c.port}`}`;
  if (c.accept && !s.hears && s.to) return `${to}. A group address takes no requests: give the program’s own address for that`;
  if (c.accept && s.refused) return `${to}. Requests refused: ${s.last_refused}`;
  return `${to}. No program has sent anything back yet`;
}
