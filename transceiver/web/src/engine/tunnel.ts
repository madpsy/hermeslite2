// The way in from the internet (the server's Cloudflare tunnel): how it is, as the server says, and in words. No
// store here: the sessions list, which shows it, comes before a session is loaded.

export interface TunnelStatus {
  on: boolean;
  state: 'off' | 'downloading' | 'starting' | 'checking' | 'up' | 'waiting' | 'failed';
  /** The link, once it answers. */
  url: string | null;
  /** Why it's waiting, or can't. */
  note: string | null;
  retry_s: number | null;
  received: number;
  total: number;
  /** Whether this page came by it. */
  via: boolean;
  /** Whether the remote-access password is set (it must be), and may be from here. */
  password: boolean;
  /** The password set is weaker than the rule: the link won't turn on with it. */
  weak?: boolean;
  local: boolean;
  /** It may turn it on and off (not one signed in by a one-time link). */
  trusted: boolean;
}

/** What it's doing, in a few words ("" when there's nothing to say: off, or the link speaks for itself). */
export function says(s: TunnelStatus): string {
  const mb = (n: number) => Math.round(n / 1e6);
  switch (s.state) {
    case 'off':
      return '';
    case 'downloading':
      return `Getting Cloudflare’s program, the first time only: ${mb(s.received)} of ${mb(s.total)} MB`;
    case 'starting':
      return 'Asking Cloudflare for a link…';
    case 'checking':
      return 'Link made: waiting for it to answer…';
    case 'up':
      return s.note ?? '';
    case 'waiting':
      return `${cap(s.note ?? 'No link')}. Trying again ${inTime(s.retry_s ?? 0)}.`;
    case 'failed':
      return `${cap(s.note ?? 'It can’t run here')}.`;
  }
}

const cap = (t: string) => t.charAt(0).toUpperCase() + t.slice(1).replace(/[.\s]+$/, '');
const inTime = (s: number) => (s <= 1 ? 'now' : s < 90 ? `in ${s} s` : `in ${Math.round(s / 60)} min`);

/** How long until the page asks again, ms: often while something's happening. */
export const every = (s: TunnelStatus | null): number => (!s || s.state === 'off' || s.state === 'up' || s.state === 'failed' ? 5000 : 1000);


const URL = '/api/tunnel';

async function answer(r: Response): Promise<TunnelStatus> {
  const j = (await r.json().catch(() => null)) as (TunnelStatus & { error?: string }) | null;
  if (!r.ok || !j) throw new Error(j?.error ?? `the server said ${r.status}`);
  return j;
}

export const ask = () => fetch(URL, { cache: 'no-store' }).then(answer);

export const turn = (on: boolean, password?: string) =>
  fetch(URL, { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify(password ? { on, password } : { on }) }).then(answer);
