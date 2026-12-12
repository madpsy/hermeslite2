// The access log, in the place of the sessions list: who has used this server and from where, who's on it now, and the
// addresses kept out. (No store here: see Start.tsx.)

import { useEffect, useState } from 'react';
import { address, askAccess, browser, did, lasted, place, setBlocked, when, where, type AccessLog as Log, type Visit } from '../engine/visitors';

export function AccessLog({ onClose }: { onClose: () => void }) {
  const [log, setLog] = useState<Log | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [asking, setAsking] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let on = true;
    const go = () =>
      void askAccess().then(
        (l) => on && setLog(l),
        (e: Error) => on && setError(e.message),
      );
    go();
    const t = window.setInterval(go, 5000);
    return () => {
      on = false;
      window.clearInterval(t);
    };
  }, []);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      if (asking !== null) setAsking(null);
      else onClose();
    };
    window.addEventListener('keydown', key);
    return () => window.removeEventListener('keydown', key);
  }, [asking, onClose]);

  const set = async (ip: string, blocked: boolean) => {
    setBusy(true);
    setError(null);
    try {
      setLog(await setBlocked(ip, blocked));
      setAsking(null);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  // (those here now first, then the last to leave)
  const visits = log ? [...log.visits.filter((v) => v.live), ...log.visits.filter((v) => !v.live)] : [];
  const now = log?.now_ms ?? 0;

  return (
    <div className="sessions">
      <section className="sessions-card access" aria-label="Access log">
        <header>
          <div className="access-head">
            <h1>Access log</h1>
            <button className="btn" autoFocus onClick={onClose}>
              Back to sessions
            </button>
          </div>
          <p>Who has used this server, over the last 90 days. A blocked address is cut off at once and gets nothing from the server. This computer and private networks can’t be blocked.</p>
        </header>
        {error && (
          <p className="warn-text access-error" role="alert">
            {error}
          </p>
        )}
        {log && log.blocks.length > 0 && (
          <div className="access-blocks">
            <h2>Blocked</h2>
            <ul>
              {log.blocks.map((b) => (
                <li key={b.ip}>
                  <span className="access-ip">{b.net}</span>
                  <span className="access-why">
                    {b.until_ms ? `Wrong passwords: can’t sign in for another ${lasted(Math.max(60_000, b.until_ms - now))}` : `Blocked ${when(b.at_ms, now)}`}
                  </span>
                  <button className="btn" disabled={busy} onClick={() => void set(b.ip, false)}>
                    Unblock
                  </button>
                </li>
              ))}
            </ul>
          </div>
        )}
        {log && (
          <div className="access-rows">
            <table>
              <thead>
                <tr>
                  <th>When</th>
                  <th>From</th>
                  <th>Browser</th>
                  <th>Session</th>
                  <th aria-label="Block" />
                </tr>
              </thead>
              <tbody>
                {visits.map((v) => (
                  <Row key={v.id} v={v} now={now} busy={busy} asking={asking === v.id} onAsk={(a) => setAsking(a ? v.id : null)} onBlock={() => void set(v.ip, true)} />
                ))}
              </tbody>
            </table>
            {visits.length === 0 && <p className="access-none">Nobody yet.</p>}
          </div>
        )}
      </section>
    </div>
  );
}

function Row({ v, now, busy, asking, onAsk, onBlock }: { v: Visit; now: number; busy: boolean; asking: boolean; onAsk: (a: boolean) => void; onBlock: () => void }) {
  return (
    <>
      <tr className={v.live ? 'live' : v.kind === 'refused' ? 'refused' : ''}>
        <td title={`${new Date(v.start_ms).toLocaleString()} to ${v.live ? 'now' : new Date(v.end_ms).toLocaleString()}`}>
          <span className="access-when">{when(v.start_ms, now)}</span>
          {v.live ? (
            <span className="access-sub">
              <span className="sessions-dot" aria-hidden /> now, {lasted(now - v.start_ms)}
            </span>
          ) : (
            v.kind === 'session' && <span className="access-sub">for {lasted(v.end_ms - v.start_ms)}</span>
          )}
        </td>
        <td>
          <span className="access-ip">{address(v.ip)}</span>
          <span className="access-sub">{[where(v), v.you && place(v.ip) !== 'here' ? 'you' : ''].filter(Boolean).join(' · ')}</span>
        </td>
        <td title={v.agent}>{browser(v.agent)}</td>
        <td className={v.kind === 'refused' ? 'warn-text' : ''}>{did(v)}</td>
        <td className="access-do">
          {v.blocked ? (
            <span className="access-sub">Blocked</span>
          ) : (
            v.can_block &&
            !asking && (
              <button className="btn" disabled={busy} onClick={() => onAsk(true)}>
                Block
              </button>
            )
          )}
        </td>
      </tr>
      {asking && !v.blocked && (
        <tr className="access-ask">
          <td colSpan={5}>
            <div role="alertdialog" aria-label={`Block ${v.ip}`}>
              <p>
                Block {v.ip}?{v.live ? ' It’s disconnected at once, and a transmission of its ends.' : ''} Everyone at that address is kept out until you unblock it.
                {v.kind !== 'refused' && v.full ? ' They know the password, so change it too: they could come back from another address.' : ''}
              </p>
              <button className="btn warn" disabled={busy} onClick={onBlock}>
                Block
              </button>
              <button className="btn" onClick={() => onAsk(false)}>
                Cancel
              </button>
            </div>
          </td>
        </tr>
      )}
    </>
  );
}
