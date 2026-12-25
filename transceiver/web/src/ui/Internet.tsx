// The internet link on the sessions list: the server's Cloudflare tunnel, on and off, and its address. (No store here:
// see Start.tsx.)

import { useEffect, useRef, useState } from 'react';
import { ask, every, says, turn, type TunnelStatus } from '../engine/tunnel';
import { passwordProblem } from '../engine/password';
import { PasswordField } from './PasswordField';

export function Internet() {
  const [st, setSt] = useState<TunnelStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [leaving, setLeaving] = useState(false);
  const [gone, setGone] = useState(false);
  const [password, setPassword] = useState('');
  const [copied, setCopied] = useState(false);
  const link = useRef<HTMLAnchorElement>(null);

  const pace = every(st);
  useEffect(() => {
    if (gone) return;
    let on = true;
    const go = () =>
      void ask().then(
        (s) => on && setSt(s),
        () => {}, // (a page that may only listen isn't told; a server away for a moment is asked again)
      );
    go();
    const t = window.setInterval(go, pace);
    return () => {
      on = false;
      window.clearInterval(t);
    };
  }, [pace, gone]);

  if (gone)
    return (
      <section className="sessions-net" aria-label="Internet link">
        <p className="warn-text" role="status">
          The internet link is off, and this page is disconnected. To carry on, open the server from its own computer or network.
        </p>
      </section>
    );
  if (!st) return null;

  const set = async (on: boolean) => {
    const cut = !on && st.via;
    setBusy(true);
    setError(null);
    try {
      const s = await turn(on, !st.password && password ? password : undefined);
      setSt(s);
      setPassword('');
      if (cut) setGone(true);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
      setLeaving(false);
    }
  };
  const copy = () => {
    const nav = navigator as Navigator & { clipboard?: Clipboard };
    const done = () => {
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    };
    // (on a plain http page there's no clipboard: the link is selected, to copy by hand)
    const pick = () => link.current && window.getSelection()?.selectAllChildren(link.current);
    if (nav.clipboard && st.url) nav.clipboard.writeText(st.url).then(done, pick);
    else pick();
  };
  const needs = !st.on && !st.password;
  // (a password from before the rule, or given on the command line, too weak for the internet: changed first)
  const weak = !st.on && st.password && !!st.weak;
  const said = says(st);

  return (
    <section className="sessions-net" aria-label="Internet link">
      <div className="sessions-net-head">
        <span className="sessions-net-t">
          Internet link {st.state === 'up' && <span className="sessions-dot" aria-hidden />}
        </span>
        {!leaving && st.trusted && !(needs && st.local) && (
          <button className={`btn ${st.on ? '' : 'on'}`} disabled={busy || needs || weak} onClick={() => (st.on && st.via ? setLeaving(true) : void set(!st.on))}>
            {st.on ? 'Turn off' : 'Turn on'}
          </button>
        )}
      </div>
      {st.on ? (
        <>
          {st.url && (
            <div className="sessions-net-link">
              <a ref={link} href={st.url} target="_blank" rel="noreferrer">
                {st.url}
              </a>
              <button className="btn" onClick={copy}>
                {copied ? 'Copied' : 'Copy'}
              </button>
            </div>
          )}
          {said && (
            <p className={st.state === 'waiting' || st.state === 'failed' || (st.state === 'up' && st.note) ? 'warn-text' : ''} role="status">
              {said}
            </p>
          )}
          {st.url && <p>Opens this server from anywhere, with its password. The address is a new one each time the link or the server starts.</p>}
        </>
      ) : (
        <p>
          A web address that opens this server from anywhere, through Cloudflare’s free tunnel: no account, and nothing to set up on your router. Signing in takes the server’s password.
        </p>
      )}
      {needs &&
        (st.local ? (
          <form
            className="sessions-net-pw"
            onSubmit={(e) => {
              e.preventDefault();
              if (!passwordProblem(password.trim())) void set(true);
            }}
          >
            <PasswordField value={password} onChange={setPassword} label="Password for other computers" placeholder="First, a password" />
            <button className="btn on" type="submit" disabled={busy || passwordProblem(password.trim()) !== null}>
              Set and turn on
            </button>
          </form>
        ) : (
          <p className="warn-text">It needs a password, set from this page on the server’s own computer.</p>
        ))}
      {weak && <p className="warn-text">The password is too weak for the internet: change it first (click the radio’s name at the top left, then Remote access).</p>}
      {leaving && (
        <div className="sessions-net-leave" role="alertdialog" aria-label="Turn off the internet link">
          <p className="warn-text">You’re connected through this link. Turning it off disconnects you at once, and you can’t turn it on again from here: only from the server’s own computer or network.</p>
          <button className="btn warn" disabled={busy} onClick={() => void set(false)}>
            Turn off and disconnect
          </button>
          <button className="btn" autoFocus onClick={() => setLeaving(false)}>
            Stay connected
          </button>
        </div>
      )}
      {error && (
        <p className="warn-text" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
