// The page's start: sign in when the server asks for it, then choose the saved session to run. Everything the page
// remembers is kept on the server in that session (the browser keeps nothing), so any browser that picks it opens as
// it was left, and shares its radio. The session chosen goes in the address (?s=…): a reload carries on with it.
//
// This module must not import the store or anything that reads settings: those start only after a session is loaded.

import { useEffect, useRef, useState } from 'react';
import type { Saved } from '../engine/kv';
import { cleanCall, cleanLocator } from '../engine/station';
import { address, browser, tooMany, where, type Connected } from '../engine/visitors';
import * as invite from '../engine/invite';
import { AccessLog } from './AccessLog';
import { InstallButton } from './InstallHelp';
import { Internet } from './Internet';
import { Invite } from './Invite';
import { NewVersion } from './Version';
import { ReportingFields, UdpFields } from './SessionFields';
import { cleanUdp, sameUdp, saveUdp, type UdpConfig } from '../engine/wsjtxudp';

export interface Info {
  /** How this client gets in: local (open), token (signs in), listen (this network's; the server allows listening
   *  only), closed (the internet's, the server having no password: nothing). */
  auth: 'local' | 'token' | 'listen' | 'closed';
  /** What it may do now. */
  access: 'full' | 'listen' | 'none';
  /** May decide who gets in (one-time links, blocking, backups): not a sign-in by a one-time link. */
  trusted?: boolean;
  /** The fingerprint of the server's certificate authority, when this page's certificate comes from it. */
  ca?: string | null;
}

interface Listed {
  id: string;
  name: string;
  created_ms: number;
  used_ms: number;
  bytes: number;
  radio: string | null;
  clients: number;
  /** Its station ("" where not set yet: the page asks for them when it opens). */
  station: { call: string; locator: string };
  /** Its spots to PSK Reporter and WSPRnet (both on unless turned off). */
  reporting?: { psk: boolean; wsprnet: boolean; freedv?: boolean };
  /** Who's on it now (not told to a page that may only listen). */
  connected?: Connected[];
  /** Its WSJT-X UDP broadcasting (off unless turned on). */
  wsjtx_udp?: unknown;
}

/** The station fields, as the session list's forms take them. */
function StationFields({ call, locator, onCall, onLocator }: { call: string; locator: string; onCall: (v: string) => void; onLocator: (v: string) => void }) {
  return (
    <>
      <input placeholder="Callsign" aria-label="Callsign" maxLength={16} spellCheck={false} autoCapitalize="characters" value={call} onChange={(e) => onCall(cleanCall(e.target.value))} />
      <input
        placeholder="Locator"
        aria-label="Locator"
        maxLength={8}
        spellCheck={false}
        value={locator}
        className={locator && !cleanLocator(locator) ? 'bad' : ''}
        onChange={(e) => onLocator(e.target.value.trim())}
      />
    </>
  );
}

const stationOk = (call: string, locator: string) => call.length >= 3 && cleanLocator(locator) !== '';

const api = async <T,>(url: string, init?: RequestInit): Promise<T> => {
  const r = await fetch(url, { cache: 'no-store', ...init, headers: { 'content-type': 'application/json', ...init?.headers } });
  if (!r.ok) throw new Error(((await r.json().catch(() => null)) as { error?: string } | null)?.error ?? `the server said ${r.status}`);
  return (r.status === 204 ? undefined : await r.json()) as T;
};

/** The settings this browser kept before the server kept them (to bring into a session), if any. */
export function oldBrowserSettings(): Record<string, string> {
  const out: Record<string, string> = {};
  try {
    const st = window.localStorage;
    for (let i = 0; i < st.length; i++) {
      const k = st.key(i);
      if (k?.startsWith('hl2trx.') && k !== 'hl2trx.session' && k !== 'hl2trx.resetPending') out[k] = st.getItem(k) ?? '';
    }
  } catch {
    /* storage off */
  }
  return out;
}

function forgetOldBrowserSettings(): void {
  try {
    const st = window.localStorage;
    for (let i = st.length - 1; i >= 0; i--) {
      const k = st.key(i);
      if (k?.startsWith('hl2trx.')) st.removeItem(k);
    }
  } catch {
    /* storage off */
  }
}

const ago = (ms: number): string => {
  const s = Math.max(0, (Date.now() - ms) / 1000);
  if (s < 90) return 'just now';
  if (s < 5400) return `${Math.round(s / 60)} min ago`;
  if (s < 129600) return `${Math.round(s / 3600)} h ago`;
  if (s < 3888000) return `${Math.round(s / 86400)} days ago`;
  return new Date(ms).toLocaleDateString();
};

/** The one-time link this page was opened by, if it was (taken out of the address as the page loads). */
const arrived = typeof location === 'undefined' ? null : invite.take(location, history);
/** Opened from the server's icon, to sign in a phone ("?connect"): the sessions list, with a one-time link made. */
const connect = (() => {
  if (typeof location === 'undefined') return false;
  const u = new URL(location.href);
  if (!u.searchParams.has('connect')) return false;
  u.searchParams.delete('connect');
  history.replaceState(null, '', u);
  return true;
})();

/** Signs in if it must, then lists the saved sessions; `onStart` once one is chosen and loaded. */
export function Start({ onStart }: { onStart: (s: Saved, data: Record<string, string>, info: Info) => void }) {
  const [info, setInfo] = useState<Info | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [link, setLink] = useState(arrived);
  const [spent, setSpent] = useState(false);
  const ask = () =>
    fetch('/api/info', { cache: 'no-store' })
      .then((r) => r.json() as Promise<Info>)
      .then(setInfo)
      .catch((e: unknown) => setFailed(String(e)));
  const enter = (code: string) =>
    invite
      .use(code)
      .then((r) => {
        setLink(null);
        setSpent(r !== 'in');
        return ask();
      })
      .catch((e: unknown) => setFailed(String(e)));
  const begun = useRef(false);
  useEffect(() => {
    if (begun.current) return;
    begun.current = true;
    // (a QR code, scanned: signed in at once, and by it even if it was already)
    void (link && !link.ask ? enter(link.code) : ask());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  // (a one-time link opened in a tab that has this page: only what's after the # changes, and nothing loads)
  useEffect(() => {
    const f = () => invite.codeIn(location.hash) && location.reload();
    window.addEventListener('hashchange', f);
    return () => window.removeEventListener('hashchange', f);
  }, []);
  if (failed)
    return (
      <div className="failed">
        <h1>Can’t reach the server</h1>
        <p>{failed}</p>
        <button className="btn" onClick={() => location.reload()}>
          Retry
        </button>
      </div>
    );
  if (!info) return null;
  if (info.access === 'none' && info.auth === 'closed') return <Closed />;
  if (info.access !== 'full' && link) return <ByLink onIn={() => enter(link.code)} />;
  if (info.access === 'none') return <SignIn ca={info.ca ?? null} spent={spent} onIn={() => void ask()} />;
  return <Sessions full={info.access === 'full'} trusted={!!info.trusted} onStart={(s, d) => onStart(s, d, info)} />;
}

/** From the internet, to a server with no password: nothing to sign in with, and nothing open without one. */
function Closed() {
  return (
    <div className="signin">
      <div>
        <h1>Not open to the internet</h1>
        <p>This server has no password set, so it takes nobody from outside its own network. Its operator sets one on the server’s own computer (in its page there: click the radio’s name at the top left, then Remote access); then reload this page and sign in.</p>
        <button className="btn" onClick={() => location.reload()}>
          Reload
        </button>
      </div>
    </div>
  );
}

/** Opened by a one-time link: asked first, as what carried the link (a mail's or a chat's scanner) may open it too. */
export function ByLink({ onIn }: { onIn: () => Promise<void> }) {
  const [busy, setBusy] = useState(false);
  return (
    <div className="signin">
      <form
        onSubmit={(e) => {
          e.preventDefault();
          setBusy(true);
          void onIn();
        }}
      >
        <h1>Sign in to hl2trx</h1>
        <p>This one-time link signs in this device, without the password. It works once, and this browser then stays signed in for 30 days.</p>
        <button className="btn on" type="submit" autoFocus disabled={busy}>
          {busy ? 'Signing in…' : 'Sign in on this device'}
        </button>
      </form>
    </div>
  );
}

export function SignIn({ ca, spent, onIn }: { ca: string | null; /** Opened by a one-time link that no longer works. */ spent?: boolean; onIn: () => void }) {
  const [token, setToken] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  return (
    <div className="signin">
      <form
        onSubmit={(e) => {
          e.preventDefault();
          setBusy(true);
          setError(null);
          fetch('/api/login', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ token }) })
            .then((r) => {
              if (r.ok) onIn();
              else setError(r.status === 401 ? 'That isn’t this server’s password.' : r.status === 429 ? tooMany(r.headers.get('retry-after')) : `The server refused (${r.status}).`);
            })
            .catch((e: unknown) => setError(String(e)))
            .finally(() => setBusy(false));
        }}
      >
        <h1>Sign in</h1>
        {spent && (
          <p className="warn-text" role="alert">
            That one-time link has been used, or has run out. Ask for a new one, or sign in with the password.
          </p>
        )}
        <p>You are connecting from another computer. Enter the password set on the server’s own computer (in its page there: click the radio’s name at the top left, then Remote access). This browser then stays signed in for 30 days.</p>
        {/* (a name for a password manager to keep it under) */}
        <input type="text" name="username" autoComplete="username" value="hl2trx" readOnly hidden />
        <input type="password" name="password" autoComplete="current-password" autoFocus aria-label="Password" value={token} onChange={(e) => setToken(e.target.value)} />
        {error && (
          <p className="warn-text" role="alert">
            {error}
          </p>
        )}
        <button className="btn on" type="submit" disabled={busy || !token}>
          {busy ? 'Signing in…' : 'Sign in'}
        </button>
        <InstallButton ca={ca} />
      </form>
    </div>
  );
}

/** Who's on a session now, and signing one out (a second click does it). */
export function Users({ of, kicking, onKick }: { of: Connected[]; kicking: number | null; onKick: (id: number) => void }) {
  return (
    <ul className="sessions-users" aria-label="Using it now">
      {of.map((c) => (
        <li key={c.id} title={`Connected since ${new Date(c.since_ms).toLocaleString()}\n${c.agent}`}>
          <span className="sessions-who">
            <b>{address(c.ip)}</b> {[where(c), browser(c.agent), c.link && 'one-time link', c.you && 'you'].filter(Boolean).join(' · ')}
          </span>
          {c.can_kick && (
            <button
              className={`btn ${kicking === c.id ? 'warn' : ''}`}
              title="Disconnect them at once, and sign them out: they need the password, or a new one-time link, to come back"
              onClick={() => onKick(c.id)}
            >
              {kicking === c.id ? 'Click to kick' : 'Kick'}
            </button>
          )}
        </li>
      ))}
    </ul>
  );
}

function Sessions({ full, trusted, onStart }: { full: boolean; trusted: boolean; onStart: (s: Saved, data: Record<string, string>) => void }) {
  const [list, setList] = useState<Listed[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [name, setName] = useState('');
  const [call, setCall] = useState('');
  const [locator, setLocator] = useState('');
  const [old] = useState(oldBrowserSettings);
  const hasOld = Object.keys(old).length > 0;
  const [bringOld, setBringOld] = useState(true);
  const [renaming, setRenaming] = useState<{
    id: string;
    name: string;
    was: string;
    call: string;
    locator: string;
    psk: boolean;
    wsprnet: boolean;
    freedv: boolean;
    udp: UdpConfig;
    udpWas: UdpConfig;
    udpError?: string;
  } | null>(null);
  const [deleting, setDeleting] = useState<string | null>(null);
  const [kicking, setKicking] = useState<number | null>(null);
  const [log, setLog] = useState(false);

  const refresh = () =>
    api<{ sessions: Listed[] }>('/api/sessions')
      .then((r) => setList(r.sessions))
      .catch((e: Error) => setError(e.message));

  const open = async (id: string) => {
    setBusy(true);
    setError(null);
    try {
      const s = await api<{ id: string; name: string; data: Record<string, string> }>(`/api/sessions/${encodeURIComponent(id)}`);
      const u = new URL(location.href);
      u.searchParams.set('s', s.id);
      history.replaceState(null, '', u);
      onStart({ id: s.id, name: s.name }, s.data);
    } catch (e) {
      setError((e as Error).message);
      setBusy(false);
      const u = new URL(location.href);
      if (u.searchParams.has('s')) {
        u.searchParams.delete('s');
        history.replaceState(null, '', u);
      }
      void refresh();
    }
  };

  useEffect(() => {
    // (the session in the address: carry on with it, without asking)
    const s = new URL(location.href).searchParams.get('s');
    if (s && !connect) void open(s);
    else void refresh();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // (who's on each, kept right while it's looked at; refused altogether: signed out or blocked, which loading says)
  const shown = list !== null && !busy && !log;
  useEffect(() => {
    if (!shown) return;
    const t = window.setInterval(() => {
      void fetch('/api/sessions', { cache: 'no-store' }).then(
        async (r) => {
          if (r.ok) setList(((await r.json()) as { sessions: Listed[] }).sessions);
          else if (r.status === 403) location.reload();
        },
        () => {}, // (away for a moment)
      );
    }, 5000);
    return () => window.clearInterval(t);
  }, [shown]);

  const create = async (copy?: Listed) => {
    setBusy(true);
    setError(null);
    try {
      const body = copy
        ? { name: `${copy.name} (copy)`, copy: copy.id }
        : { name: name.trim(), call, locator: cleanLocator(locator), data: hasOld && bringOld ? old : {} };
      const s = await api<Listed>('/api/sessions', { method: 'POST', body: JSON.stringify(body) });
      if (!copy && hasOld && bringOld) forgetOldBrowserSettings();
      if (copy) {
        setBusy(false);
        return void refresh();
      }
      await open(s.id);
    } catch (e) {
      setError((e as Error).message);
      setBusy(false);
    }
  };

  const rename = async () => {
    if (!renaming) return;
    try {
      if (renaming.name.trim() !== renaming.was) {
        await api(`/api/sessions/${encodeURIComponent(renaming.id)}/name`, { method: 'PUT', body: JSON.stringify({ name: renaming.name }) });
      }
      await api(`/api/sessions/${encodeURIComponent(renaming.id)}/station`, {
        method: 'PUT',
        body: JSON.stringify({ call: renaming.call, locator: cleanLocator(renaming.locator), psk: renaming.psk, wsprnet: renaming.wsprnet, freedv: renaming.freedv }),
      });
      if (!sameUdp(renaming.udp, renaming.udpWas)) {
        try {
          await saveUdp(renaming.id, renaming.udp);
        } catch (e) {
          // (the rest is saved: the form stays, saying why this wasn't)
          setRenaming({ ...renaming, was: renaming.name.trim(), udpError: (e as Error).message });
          void refresh();
          return;
        }
      }
      setRenaming(null);
      void refresh();
    } catch (e) {
      setError((e as Error).message);
    }
  };

  const remove = async (id: string) => {
    try {
      await api(`/api/sessions/${encodeURIComponent(id)}`, { method: 'DELETE' });
      setDeleting(null);
      void refresh();
    } catch (e) {
      setError((e as Error).message);
    }
  };

  const kick = async (id: number) => {
    setKicking(null);
    setError(null);
    try {
      await api(`/api/connected/${id}`, { method: 'DELETE' });
    } catch (e) {
      setError((e as Error).message);
    }
    void refresh();
  };
  useEffect(() => {
    if (kicking === null) return;
    const t = window.setTimeout(() => setKicking(null), 5000);
    return () => window.clearTimeout(t);
  }, [kicking]);

  useEffect(() => {
    if (!deleting) return;
    const t = window.setTimeout(() => setDeleting(null), 5000);
    return () => window.clearTimeout(t);
  }, [deleting]);

  if (!list && !error) return null;
  if (log)
    return (
      <AccessLog
        onClose={() => {
          setLog(false);
          void refresh();
        }}
      />
    );
  return (
    <div className="sessions">
      <div className="sessions-card">
        <header>
          <div className="access-head">
            <h1>hl2trx</h1>
            {full && (
              <button className="btn" onClick={() => setLog(true)} title="Who has used this server and from where; block an address">
                Access log
              </button>
            )}
          </div>
          <p>Choose a session. Each one keeps everything the page remembers on the server: its layout, receivers, profiles and memories. Open the same one in another browser and it looks the same, on the same radio.</p>
        </header>
        {trusted && <NewVersion />}
        {list && list.length > 0 && (
          <ul className="sessions-list">
            {list.map((s) => (
              <li key={s.id} className={s.radio ? 'live' : ''}>
                {renaming?.id === s.id ? (
                  <form
                    className="sessions-rename"
                    onSubmit={(e) => {
                      e.preventDefault();
                      void rename();
                    }}
                  >
                    <input autoFocus maxLength={40} value={renaming.name} aria-label="Session name" onChange={(e) => setRenaming({ ...renaming, name: e.target.value })} onKeyDown={(e) => e.key === 'Escape' && setRenaming(null)} />
                    <StationFields call={renaming.call} locator={renaming.locator} onCall={(v) => setRenaming({ ...renaming, call: v })} onLocator={(v) => setRenaming({ ...renaming, locator: v })} />
                    <ReportingFields
                      psk={renaming.psk}
                      wsprnet={renaming.wsprnet}
                      freedv={renaming.freedv}
                      onPsk={(v) => setRenaming({ ...renaming, psk: v })}
                      onWsprnet={(v) => setRenaming({ ...renaming, wsprnet: v })}
                      onFreedv={(v) => setRenaming({ ...renaming, freedv: v })}
                    />
                    <UdpFields v={renaming.udp} onChange={(v) => setRenaming({ ...renaming, udp: v, udpError: undefined })} />
                    {renaming.udpError && <div className="st-l warn-text sessions-udp-error">{renaming.udpError}</div>}
                    <button className="btn on" type="submit" disabled={!renaming.name.trim() || !stationOk(renaming.call, renaming.locator)}>
                      Save
                    </button>
                    <button className="btn" type="button" onClick={() => setRenaming(null)}>
                      Cancel
                    </button>
                  </form>
                ) : (
                  <>
                    <button className="sessions-open" disabled={busy} onClick={() => void open(s.id)}>
                      <span className="sessions-name">
                        {s.name}
                        {s.station.call ? (
                          <span className="sessions-station">
                            {s.station.call} · {s.station.locator}
                          </span>
                        ) : (
                          <span className="sessions-station warn-text">no station yet</span>
                        )}
                      </span>
                      <span className="sessions-meta">
                        {s.radio ? (
                          <>
                            <span className="sessions-dot" /> on {s.radio} now{s.clients > 1 ? ` · ${s.clients} pages` : ''}
                          </>
                        ) : (
                          s.connected?.length ? 'open now' : `used ${ago(s.used_ms)}`
                        )}
                      </span>
                    </button>
                    <span className="sessions-tools">
                      <button
                        className="btn"
                        title="Its name, station (callsign and locator), spot reporting and WSJT-X UDP"
                        onClick={() =>
                          setRenaming({
                            id: s.id,
                            name: s.name,
                            was: s.name,
                            call: s.station.call,
                            locator: s.station.locator,
                            psk: s.reporting?.psk !== false,
                            wsprnet: s.reporting?.wsprnet !== false,
                            freedv: s.reporting?.freedv !== false,
                            udp: cleanUdp(s.wsjtx_udp),
                            udpWas: cleanUdp(s.wsjtx_udp),
                          })
                        }
                      >
                        Edit
                      </button>
                      <button className="btn" title="A new session starting from this one" onClick={() => void create(s)}>
                        Copy
                      </button>
                      <button
                        className={`btn ${deleting === s.id ? 'warn' : ''}`}
                        title={s.radio ? 'It’s using a radio: release it first' : 'Remove this session and everything it keeps'}
                        disabled={!!s.radio}
                        onClick={() => (deleting === s.id ? void remove(s.id) : setDeleting(s.id))}
                      >
                        {deleting === s.id ? 'Click to remove' : 'Remove'}
                      </button>
                    </span>
                    {!!s.connected?.length && <Users of={s.connected} kicking={kicking} onKick={(id) => (kicking === id ? void kick(id) : setKicking(id))} />}
                  </>
                )}
              </li>
            ))}
          </ul>
        )}
        <form
          className="sessions-new"
          onSubmit={(e) => {
            e.preventDefault();
            if (name.trim() && stationOk(call, locator)) void create();
          }}
        >
          <label htmlFor="sessions-name">{list && list.length > 0 ? 'Or start a new session' : 'Start your first session'}</label>
          <div>
            <input id="sessions-name" placeholder="A name: yours, or the station’s" maxLength={40} value={name} autoFocus={!list?.length} onChange={(e) => setName(e.target.value)} />
            <StationFields call={call} locator={locator} onCall={setCall} onLocator={setLocator} />
            <button className="btn on" type="submit" disabled={busy || !name.trim() || !stationOk(call, locator)} title="A name, your callsign and your locator">
              Start
            </button>
          </div>
          {hasOld && (
            <label className="sessions-old">
              <input type="checkbox" checked={bringOld} onChange={(e) => setBringOld(e.target.checked)} />
              Start from the settings this browser kept before ({Object.keys(old).length}); they then move to the server
            </label>
          )}
        </form>
        {error && (
          <p className="warn-text" role="alert">
            {error}
          </p>
        )}
        {trusted && <Invite start={connect} />}
        <Internet />
      </div>
    </div>
  );
}
