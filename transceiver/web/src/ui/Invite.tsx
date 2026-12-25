// "Sign in another device": a one-time link and its QR code, on the sessions list and in the Radios window. The server
// makes the link's code; this shows it until it's used, given up or run out. (No store here: see Start.tsx.)

import { useEffect, useMemo, useRef, useState } from 'react';
import * as invite from '../engine/invite';
import { copyText, passwordProblem } from '../engine/password';
import { qr, qrPath } from '../engine/qr';
import { address, browser, where } from '../engine/visitors';
import { PasswordField } from './PasswordField';

export function QrCode({ text }: { text: string }) {
  const [n, d] = useMemo(() => {
    const q = qr(text);
    return q ? [q.length + 8, qrPath(q)] : [0, ''];
  }, [text]);
  if (!n) return null;
  // (dark on light whatever the theme: some cameras read no other)
  return (
    <svg className="invite-qr" viewBox={`0 0 ${n} ${n}`} role="img" aria-label="QR code of the one-time link" shapeRendering="crispEdges">
      <rect width={n} height={n} fill="#fff" />
      <path d={d} fill="#000" />
    </svg>
  );
}

const NAMES: Record<invite.Place, string> = { home: 'This network', internet: 'Internet' };

/** `start`: made at once (asked for from the server's icon). */
export function Invite({ start = false }: { start?: boolean }) {
  const [made, setMade] = useState<(invite.Made & { until: number }) | null>(null);
  const [st, setSt] = useState<invite.State | null>(null);
  const [place, setPlace] = useState<invite.Place | null>(null);
  const [asks, setAsks] = useState(false);
  const [password, setPassword] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState<'yes' | 'no' | null>(null);
  const [now, setNow] = useState(() => Date.now());
  const link = useRef<HTMLElement>(null);
  const box = useRef<HTMLElement>(null);
  const begun = useRef(false);

  const run = async (f: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await f();
    } catch (e) {
      if (e instanceof invite.NeedsPassword) setAsks(true);
      else setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };
  const make = (pw?: string) =>
    run(async () => {
      const m = await invite.make({ replaces: made?.id, password: pw });
      setMade({ ...m, until: Date.now() + m.left_s * 1000 });
      setNow(Date.now());
      setSt(null);
      setAsks(false);
      setPassword('');
      setCopied(null);
    });
  const close = () => {
    setMade(null);
    setSt(null);
  };
  /** Given up; or signed in by it, signed out. */
  const end = () =>
    run(async () => {
      if (made) await invite.end(made.id);
      close();
    });

  useEffect(() => {
    if (!start || begun.current) return;
    begun.current = true;
    void make().then(() => box.current?.scrollIntoView({ block: 'nearest' }));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [start]);

  const id = made?.id;
  const waiting = !!made && (st === null || st.state === 'waiting') && now < made.until;
  useEffect(() => {
    if (!id || !waiting) return;
    let on = true;
    const t = window.setInterval(() => {
      setNow(Date.now());
      void invite.state(id).then(
        (s) => on && setSt(s),
        () => {}, // (the server away for a moment)
      );
    }, 2000);
    return () => {
      on = false;
      window.clearInterval(t);
    };
  }, [id, waiting]);

  const pages = st?.state === 'waiting' ? st.pages : made?.pages;
  const to = pages ? invite.places(pages, location.origin) : [];
  const at = to.find((p) => p.place === place) ?? to[0];
  const copy = (text: string) =>
    void copyText(text).then((ok) => {
      setCopied(ok ? 'yes' : 'no');
      if (!ok && link.current) window.getSelection()?.selectAllChildren(link.current);
      window.setTimeout(() => setCopied(null), ok ? 1500 : 4000);
    });

  return (
    <section className="sessions-net invite" aria-label="Sign in another device" ref={box}>
      <div className="sessions-net-head">
        <span className="sessions-net-t">Sign in another device</span>
        {!made && !asks && (
          <button className="btn on" type="button" disabled={busy} onClick={() => void make()}>
            One-time link
          </button>
        )}
      </div>
      {!made && (
        <p>
          A link, and a QR code for a phone to scan, that sign in without the password. Each works once, within an hour. Whoever opens it can use the radios and transmit, until you sign them out.
        </p>
      )}
      {asks && !made && (
        <form
          className="sessions-net-pw"
          onSubmit={(e) => {
            e.preventDefault();
            if (!passwordProblem(password.trim())) void make(password.trim());
          }}
        >
          <PasswordField value={password} onChange={setPassword} label="Password for other computers" placeholder="First, a password" />
          <button className="btn on" type="submit" disabled={busy || passwordProblem(password.trim()) !== null}>
            Set and make a link
          </button>
        </form>
      )}
      {made && waiting && !at && (
        <>
          <p className="warn-text">
            Other devices can’t reach this server yet. Turn on the internet link, or let it in on this network: “Let other computers use it” in the server icon’s menu, or start it with --https 0.0.0.0:8443.
          </p>
          <div className="invite-btns">
            <button className="btn" type="button" disabled={busy} onClick={() => void end()}>
              Close
            </button>
          </div>
        </>
      )}
      {made && waiting && at && (
        <div className="invite-body">
          <QrCode text={invite.qrOf(at.url, made.code)} />
          <div className="invite-side">
            {to.length > 1 && (
              <div className="seg" role="group" aria-label="Where the device is">
                {to.map((p) => (
                  <button key={p.place} type="button" className={p === at ? 'on' : ''} aria-pressed={p === at} onClick={() => setPlace(p.place)}>
                    {NAMES[p.place]}
                  </button>
                ))}
              </div>
            )}
            <p role="status">
              Scan it with the phone’s camera, or open the link on the other device. Waiting for it: {invite.left((made.until - now) / 1000)}.
            </p>
            <code className="invite-link" ref={link}>
              {invite.linkOf(at.url, made.code)}
            </code>
            <div className="invite-btns">
              <button className="btn on" type="button" onClick={() => copy(invite.linkOf(at.url, made.code))}>
                {copied === 'yes' ? 'Copied' : 'Copy'}
              </button>
              <button className="btn" type="button" disabled={busy} title="Another link instead: this one stops working" onClick={() => void make()}>
                New link
              </button>
              <button className="btn" type="button" disabled={busy} title="This link stops working" onClick={() => void end()}>
                Cancel
              </button>
            </div>
            {copied === 'no' && <p className="warn-text">It couldn’t be copied: it’s selected, to copy by hand.</p>}
            {at.place === 'home' && (
              <p>
                The device has to be on this network.
                {at.url.startsWith('https:') && !pages?.proxied && ' The first time, its browser warns that it doesn’t know the server’s certificate: go on past that.'}
                {at.url.startsWith('http:') && ' It’s plain http, where browsers play no sound: start the server with --https for that.'}
              </p>
            )}
          </div>
        </div>
      )}
      {made && st?.state === 'used' && (
        <>
          <p className="ok-text" role="status">
            Signed in: <b>{browser(st.who.agent)}</b>, from {[address(st.who.ip), where(st.who)].filter(Boolean).join(' · ')}
          </p>
          <div className="invite-btns">
            <button className="btn on" type="button" autoFocus onClick={close}>
              Done
            </button>
            <button className="btn" type="button" disabled={busy} onClick={() => void make()}>
              Another link
            </button>
            <button className="btn warn" type="button" disabled={busy} title="Sign that device out at once" onClick={() => void end()}>
              Not mine: sign it out
            </button>
          </div>
        </>
      )}
      {made && !waiting && st?.state !== 'used' && (
        <>
          <p className="warn-text" role="status">
            This link no longer works.
          </p>
          <div className="invite-btns">
            <button className="btn on" type="button" disabled={busy} onClick={() => void make()}>
              New link
            </button>
            <button className="btn" type="button" onClick={close}>
              Close
            </button>
          </div>
        </>
      )}
      {error && (
        <p className="warn-text" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
