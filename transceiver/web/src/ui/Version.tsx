// A newer hl2trx, said in the sessions list and the Radios window, with how this server is updated; and the line at the
// foot of the Radios window: its version, a look for a newer one, and whether that's done each day. (No store here:
// see Start.tsx.)

import { useEffect, useRef, useState } from 'react';
import { copyText } from '../engine/password';
import { check, put, read, said, standing, steps, useVersion, type Version } from '../engine/version';

export function NewVersion() {
  const v = useVersion((s) => s.v);
  useEffect(() => {
    void read().catch(() => {}); // (a server away for a moment: nothing said)
  }, []);
  return v && said(v) ? <Newer v={v} /> : null;
}

export function Newer({ v }: { v: Version }) {
  const [copied, setCopied] = useState<'yes' | 'no' | null>(null);
  const line = useRef<HTMLElement>(null);
  const copy = (text: string) =>
    void copyText(text).then((ok) => {
      setCopied(ok ? 'yes' : 'no');
      if (!ok && line.current) window.getSelection()?.selectAllChildren(line.current);
      window.setTimeout(() => setCopied(null), ok ? 1500 : 4000);
    });
  return (
    <section className="new-version" aria-label="A newer hl2trx">
      <div className="new-version-head">
        <b role="status">hl2trx {v.newest} is available</b>
        <span>this server has {v.app}</span>
      </div>
      <p>{steps(v)}</p>
      {v.command && (
        <code className="invite-link" ref={line}>
          {v.command}
        </code>
      )}
      <p>The server stops for a moment, so not while you’re transmitting; pages come back to it by themselves. Settings and logbooks stay.</p>
      <div className="invite-btns">
        {v.command ? (
          <button className="btn on" type="button" onClick={() => copy(v.command!)}>
            {copied === 'yes' ? 'Copied' : 'Copy'}
          </button>
        ) : (
          v.url && (
            <a className="btn on" href={v.url} title={v.url}>
              Download
            </a>
          )
        )}
        {v.notes && (
          <a className="btn" href={v.notes} target="_blank" rel="noreferrer">
            What’s new
          </a>
        )}
        <button className="btn" type="button" title="Not said again until there’s another version" onClick={() => void put({ later: true }).catch(() => {})}>
          Not now
        </button>
      </div>
      {copied === 'no' && <p className="warn-text">It couldn’t be copied: it’s selected, to copy by hand.</p>}
    </section>
  );
}

/** The notice, at the head of the window, brought into view (once it's drawn). */
const show = () => window.setTimeout(() => document.querySelector('.new-version')?.scrollIntoView({ block: 'center' }), 50);

export function VersionLine() {
  const v = useVersion((s) => s.v);
  return v && <Line v={v} />;
}

export function Line({ v }: { v: Version }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = async (f: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await f();
    } catch (e) {
      setError((e as Error).message);
    }
    setBusy(false);
  };
  return (
    <section className="picker-section version-line" aria-label="hl2trx’s version">
      <h3>
        hl2trx <span className={v.newer ? 'warn-text' : 'ok-text'}>{v.app}</span>
      </h3>
      <p role="status">{standing(v)}</p>
      <div className="picker-line">
        {v.newer && v.later && (
          <button className="btn on" type="button" disabled={busy} onClick={() => void run(() => put({ later: false }).then(show))}>
            How to update
          </button>
        )}
        <button className="btn" type="button" disabled={busy} onClick={() => void run(check)}>
          {busy ? 'Checking…' : 'Check now'}
        </button>
        <label className="dec-check" title="Asks GitHub for the newest release. It’s only said here: nothing is installed by itself">
          <input type="checkbox" checked={v.daily} disabled={busy} onChange={(e) => void run(() => put({ daily: e.target.checked }))} />
          Every day
        </label>
      </div>
      {error && (
        <p className="dec-warn" role="alert">
          That didn’t work: {error}
        </p>
      )}
    </section>
  );
}
