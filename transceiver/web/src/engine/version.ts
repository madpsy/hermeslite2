// A newer hl2trx: the server asks GitHub once a day (server/src/updates.rs) and says so here, to those who decide who
// gets in. Told in the sessions list and the Radios window. (No store here: the sessions list comes before a session
// is loaded.)

import { create } from 'zustand';

export interface Version {
  /** The server's own version. */
  app: string;
  /** The newest release's (null: not known yet). */
  newest: string | null;
  newer: boolean;
  /** The newest one's release notes. */
  notes: string | null;
  /** How this server was installed, and so is updated. */
  how: 'deb' | 'script' | 'mac' | 'windows' | 'program';
  /** Its file, when there's a newer one with one for that computer. */
  url: string | null;
  /** The line that updates it (deb, script). */
  command: string | null;
  /** The server's computer, by name ("": not known). */
  host: string;
  /** This page is on that computer. */
  here: boolean;
  /** GitHub is asked once a day. */
  daily: boolean;
  /** The newest was put off ("Not now"). */
  later: boolean;
  /** When GitHub last answered, ms (0: never). */
  checked_ms: number;
  error: string;
}

export const useVersion = create<{ v: Version | null }>(() => ({ v: null }));

async function call(path: string, method: string, body?: object): Promise<Version> {
  const r = await fetch(`/api/version${path}`, { method, cache: 'no-store', headers: body && { 'content-type': 'application/json' }, body: body && JSON.stringify(body) });
  const j = (await r.json().catch(() => null)) as (Version & { error?: string }) | null;
  if (!r.ok || !j) throw new Error(j?.error || `the server said ${r.status}`);
  useVersion.setState({ v: j });
  return j;
}

export const read = () => call('', 'GET');
/** GitHub asked now. */
export const check = () => call('/check', 'POST');
export const put = (p: { daily?: boolean; later?: boolean }) => call('', 'PUT', p);

/** Said by itself: a newer one, not put off. */
export const said = (v: Version): boolean => v.newer && !v.later;

/** What there is to do, in words, before the command or the download. */
export function steps(v: Pick<Version, 'how' | 'here' | 'host' | 'command' | 'url'>): string {
  const there = v.host ? `the server’s computer (${v.host})` : 'the server’s computer';
  const at = v.here ? 'this computer' : there;
  if (v.command) return `To update it, run this in a terminal on ${at}:`;
  if (!v.url) return `To update it, get the new one from its release page, on ${at}.`;
  const get = v.here ? 'Download it' : `Download it on ${there}`;
  switch (v.how) {
    case 'mac':
      return `${get}, quit hl2trx server from its icon in the menu bar, drag the new one into Applications, and open it.`;
    case 'windows':
      return `${get} and run it: it takes this one’s place.`;
    default:
      return `${get}, and put the program in this one’s place.`;
  }
}

/** Where it stands, for the line under the radios. */
export function standing(v: Version): string {
  if (v.newer) return `${v.newest} is available.`;
  if (!v.newest) return v.error ? `It couldn’t look for a newer one: ${v.error}.` : 'It hasn’t looked for a newer one yet.';
  const at = new Date(v.checked_ms).toLocaleString('en-GB', { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
  const is = v.newest === v.app ? 'The newest' : `Newer than the release (${v.newest})`;
  return `${is}, as of ${at}.${v.error ? ` The last look failed: ${v.error}.` : ''}`;
}
