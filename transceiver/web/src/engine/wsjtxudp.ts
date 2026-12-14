// A session's WSJT-X UDP broadcasting: the server sends its decoders' decodes, as WSJT-X does, to a program
// listening on a host and port (GridTracker, JTAlert, a logger), under an id of the session's own. Kept by the server
// (its own call, not the page's state: the id is checked against every other session's).

export interface UdpConfig {
  on: boolean;
  host: string;
  port: number;
  /** "": the server makes one from the session's name. */
  id: string;
}

export interface UdpStatus {
  to: string | null;
  sent: number;
  errors: number;
  last_error: string;
}

export const UDP_DEFAULT: UdpConfig = { on: false, host: '127.0.0.1', port: 2237, id: '' };

/** A setting as the server gives it (anything missing: the default). */
export function cleanUdp(v: unknown): UdpConfig {
  const o = (v && typeof v === 'object' ? v : {}) as Partial<Record<keyof UdpConfig, unknown>>;
  const port = Number(o.port);
  return {
    on: o.on === true,
    host: typeof o.host === 'string' && o.host ? o.host : UDP_DEFAULT.host,
    port: Number.isInteger(port) && port > 0 && port < 65536 ? port : UDP_DEFAULT.port,
    id: typeof o.id === 'string' ? o.id : '',
  };
}

export function sameUdp(a: UdpConfig, b: UdpConfig): boolean {
  return a.on === b.on && a.host.trim() === b.host.trim() && a.port === b.port && a.id.trim() === b.id.trim();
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
  return call(session, { method: 'PUT', body: JSON.stringify({ on: c.on, host: c.host.trim(), port: c.port, id: c.id.trim() }) });
}
