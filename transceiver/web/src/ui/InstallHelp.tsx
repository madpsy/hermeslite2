// How to install the page as an app, from the login page: trusting the server's certificate authority first (with its
// download), then the browser's own way to install. Only on a page served over https with the server's own
// certificate: not through the internet link (its address changes, so an app installed from it would stop working) or
// another proxy, nor over plain http, which browsers don't install. It must not import the store (see Start.tsx).

import { useEffect, useState } from 'react';
import { bridge } from '../engine/desktop';
import { CA_FILE, DEVICES, INSTALL, TRUST, deviceOf, type Device } from '../engine/install';

/** The page is already running as an installed app, or in the desktop one. */
const installed = (): boolean => bridge() !== null || (typeof window !== 'undefined' && typeof window.matchMedia === 'function' && window.matchMedia('(display-mode: standalone)').matches);

/** The button, and the window it opens. `ca`: the fingerprint of the server's authority, when this page's certificate
 *  comes from it (null: it doesn't, and there's no button). */
export function InstallButton({ ca }: { ca: string | null }) {
  const [open, setOpen] = useState(false);
  if (!ca || installed()) return null;
  return (
    <>
      <button className="btn" type="button" aria-haspopup="dialog" onClick={() => setOpen(true)}>
        How to install as an app
      </button>
      {open && <InstallHelp ca={ca} device={deviceOf(navigator.userAgent, navigator.maxTouchPoints)} onClose={() => setOpen(false)} />}
    </>
  );
}

const Steps = ({ of }: { of: string[] }) => (
  <>
    {of.map((s) => (
      <li key={s}>{s}</li>
    ))}
  </>
);

export function InstallHelp({ ca, device, onClose }: { ca: string; device: Device; onClose: () => void }) {
  const [on, setOn] = useState(device);
  useEffect(() => {
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && onClose();
    window.addEventListener('keydown', esc);
    return () => window.removeEventListener('keydown', esc);
  }, [onClose]);
  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && onClose()}>
      <section className="picker install" role="dialog" aria-modal="true" aria-label="Install as an app">
        <header>
          <h2>Install as an app</h2>
          <button className="btn" type="button" autoFocus aria-label="Close" onClick={onClose}>
            ✕
          </button>
        </header>
        <div className="install-body">
          <p>hl2trx then has its own icon and window, without the browser’s bars.</p>
          <div className="seg" role="group" aria-label="Your device">
            {DEVICES.map((d) => (
              <button key={d.id} type="button" className={on === d.id ? 'on' : ''} aria-pressed={on === d.id} onClick={() => setOn(d.id)}>
                {d.name}
              </button>
            ))}
          </div>
          <h3>1. Trust this server’s certificate</h3>
          <p>The server made its own certificate, so your browser doesn’t know it. It won’t install the app until it does, even if you went on past its warning. You do this once on each device.</p>
          <ol>
            <li>
              {/* (an iPhone is offered the profile only when Safari opens it, not when it saves it) */}
              <a className="btn" href="/ca.crt" {...(on === 'ios' ? {} : { download: CA_FILE })}>
                Download the certificate
              </a>
            </li>
            <Steps of={TRUST[on]} />
          </ol>
          <details>
            <summary>Check it’s the right one</summary>
            <p>A device that trusts this certificate trusts any site its key signs, so be sure it came from your server. Its SHA-256 fingerprint, shown when you install it or look at it afterwards, should be the one the server writes in its log when it starts. This page was given:</p>
            <code>{ca}</code>
          </details>
          <h3>2. Install the app</h3>
          <ol>
            <Steps of={INSTALL[on]} />
          </ol>
        </div>
      </section>
    </div>
  );
}
