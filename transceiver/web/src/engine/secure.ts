// A page over plain http gets no audio from the browser (no AudioWorklet, no WebCodecs: secure pages only): no
// receive audio, no Monitor, none of our own transmission on the FT waterfalls (its audio comes as Opus). Said, with
// the way to the same page over https (the server's https port, from /api/info).

/** The page isn't a secure one (http, other than this computer's own). */
export const insecure = (w: { isSecureContext?: boolean } | undefined = typeof window === 'undefined' ? undefined : window): boolean => !!w && w.isSecureContext === false;

/** The same page over https on `port` (443: none written), or null (no https served). */
export function httpsUrl(loc: { hostname: string; pathname: string; search: string; hash: string }, port: number | null | undefined): string | null {
  if (!port) return null;
  const host = loc.hostname.includes(':') ? `[${loc.hostname}]` : loc.hostname;
  return `https://${host}${port === 443 ? '' : `:${port}`}${loc.pathname}${loc.search}${loc.hash}`;
}

/** Why audio couldn't start, in words. */
export function audioProblem(e: Error, isInsecure = insecure()): string {
  return isInsecure
    ? 'Audio couldn’t start: this page is plain http, and browsers give audio only to https pages. Open it over https (the bar at the top).'
    : `Audio couldn’t start: ${e.message}`;
}

/** The server's https port, or null (none, or not reached). */
export async function httpsPort(): Promise<number | null> {
  try {
    const r = await fetch('/api/info', { cache: 'no-store' });
    const j = (await r.json()) as { httpsPort?: unknown };
    return typeof j.httpsPort === 'number' && j.httpsPort > 0 ? j.httpsPort : null;
  } catch {
    return null;
  }
}
