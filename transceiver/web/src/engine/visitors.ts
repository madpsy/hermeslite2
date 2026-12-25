// Who uses the server (its access log and the addresses it keeps out), in words. No store here: the sessions list, which
// shows it, comes before a session is loaded.

/** Someone on a session now. */
export interface Connected {
  ip: string;
  /** Two letters, where the internet link gives them. */
  country: string;
  /** The browser, as it names itself. */
  agent: string;
  /** By the internet link. */
  tunnel: boolean;
  since_ms: number;
  /** The connection's own number. */
  id: number;
  /** On the server's own computer. */
  local: boolean;
  /** This browser. */
  you: boolean;
  /** Signed in by a one-time link. */
  link: boolean;
  /** Signed in, and somebody else: they can be signed out. */
  can_kick: boolean;
}

export interface Visit {
  id: number;
  /** A page with a session open; signed in but opened none; wrong passwords. */
  kind: 'session' | 'in' | 'refused';
  ip: string;
  country: string;
  agent: string;
  tunnel: boolean;
  /** Not only listening. */
  full: boolean;
  session: string;
  start_ms: number;
  end_ms: number;
  /** Connections, or wrong passwords. */
  count: number;
  live: boolean;
  /** The address asking. */
  you: boolean;
  blocked: boolean;
  can_block: boolean;
}

export interface Block {
  ip: string;
  /** As shown: an IPv6 one is a network. */
  net: string;
  at_ms: number;
  /** 0: until it's unblocked; else after wrong passwords, until then. */
  until_ms: number;
}

export interface AccessLog {
  now_ms: number;
  visits: Visit[];
  blocks: Block[];
}

/** A browser and its system, from what it calls itself ("Chrome on macOS"); anything else by its first word. */
export function browser(agent: string): string {
  const has = (re: RegExp) => re.test(agent);
  const name = has(/\bEdg(e|A|iOS)?\//)
    ? 'Edge'
    : has(/\bOPR\//)
      ? 'Opera'
      : has(/SamsungBrowser\//)
        ? 'Samsung Internet'
        : has(/\b(Firefox|FxiOS)\//)
          ? 'Firefox'
          : has(/\b(Chrome|CriOS|Chromium)\//)
            ? 'Chrome'
            : has(/\bSafari\//) && has(/\bVersion\//)
              ? 'Safari'
              : '';
  const os = has(/\biPhone\b/)
    ? 'iPhone'
    : has(/\biPad\b/)
      ? 'iPad'
      : has(/\bAndroid\b/)
        ? 'Android'
        : has(/\bWindows\b/)
          ? 'Windows'
          : has(/\bCrOS\b/)
            ? 'ChromeOS'
            : has(/\bMac OS X\b|\bMacintosh\b/)
              ? 'macOS'
              : has(/\bLinux\b/)
                ? 'Linux'
                : '';
  if (name) return os ? `${name} on ${os}` : name;
  const first = agent.split(/[\s/]/)[0]?.slice(0, 24);
  return first && first !== 'Mozilla' ? first : os ? `A browser on ${os}` : 'Not a browser it names';
}

/** An address in this computer, or a private network (as the server has it: never blocked). */
export function place(ip: string): 'here' | 'network' | 'internet' {
  if (/^127\./.test(ip) || ip === '::1') return 'here';
  if (/^(10\.|192\.168\.|169\.254\.|172\.(1[6-9]|2\d|3[01])\.)/.test(ip) || /^f[cd][0-9a-f]{2}:|^fe[89ab][0-9a-f]:/i.test(ip)) return 'network';
  return 'internet';
}

/** An address, as shown. */
export const address = (ip: string): string => (place(ip) === 'here' ? 'This computer' : ip === '0.0.0.0' ? 'Unknown address' : ip);

/** Where it came from, beside the address ("" for this computer). */
export function where(v: { ip: string; country: string; tunnel: boolean }): string {
  const p = place(v.ip);
  if (p === 'here') return '';
  const how = v.tunnel ? 'internet link' : p === 'network' ? 'local network' : 'internet';
  return v.country ? `${v.country} · ${how}` : how;
}

/** How long, to a glance: "40 s", "12 min", "3 h 5 min", "2 days". */
export function lasted(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  if (s < 60) return `${s} s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60);
  if (h < 48) return m % 60 ? `${h} h ${m % 60} min` : `${h} h`;
  return `${Math.floor(h / 24)} days`;
}

/** What a visit was. */
export function did(v: Visit): string {
  if (v.kind === 'refused') return v.count === 1 ? 'Wrong password' : `${v.count} wrong passwords`;
  if (v.kind === 'in') return 'Signed in, opened no session';
  return (v.session || 'No session') + (v.full ? '' : ' (listening only)');
}

/** When, from `now`: the time today, the day too before. */
export function when(ms: number, now: number): string {
  const d = new Date(ms);
  const t = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  return d.toDateString() === new Date(now).toDateString() ? t : `${d.toLocaleDateString([], { day: 'numeric', month: 'short' })}, ${t}`;
}

/** A refused sign-in, in words: too many wrong passwords, with how long to wait (`Retry-After`, s). */
export function tooMany(retryAfter: string | null): string {
  const s = Number(retryAfter) || 300;
  return `Too many wrong passwords. This address can try again in ${s > 90 ? `${Math.ceil(s / 60)} minutes` : `${s} seconds`}.`;
}

const URL = '/api/access';

async function answer(r: Response): Promise<AccessLog> {
  const j = (await r.json().catch(() => null)) as (AccessLog & { error?: string }) | null;
  if (!r.ok || !j) throw new Error(j?.error ?? `the server said ${r.status}`);
  return j;
}

export const askAccess = () => fetch(URL, { cache: 'no-store' }).then(answer);

export const setBlocked = (ip: string, blocked: boolean) =>
  fetch(URL, { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ ip, blocked }) }).then(answer);
