// The page starts on the start page (sign in, choose a saved session); the app itself loads only then, once the
// session's state is in hand: everything the page remembers is kept on the server, the browser keeps nothing.
import { Component, StrictMode, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import '@fontsource/ibm-plex-sans/400.css';
import '@fontsource/ibm-plex-sans/500.css';
import '@fontsource/ibm-plex-sans/600.css';
import '@fontsource/ibm-plex-sans-condensed/500.css';
import '@fontsource/ibm-plex-mono/400.css';
import '@fontsource/ibm-plex-mono/500.css';
// (Leaflet's, here: the windows of our own load this page's styles, not the App's; the lookup window's map)
import 'leaflet/dist/leaflet.css';
import './ui/style.css';
import { kv, type Saved } from './engine/kv';
import * as desktop from './engine/desktop';
import * as reset from './engine/reset';
import { narrowOnly } from './engine/narrow';
import { Start, type Info } from './ui/Start';
import * as theme from './engine/theme';

/** A start-up failure (no WebGL2, most often) says what went wrong, instead of a blank page. */
class Failed extends Component<{ children: ReactNode }, { error: Error | null }> {
  override state = { error: null as Error | null };
  static getDerivedStateFromError(error: Error) {
    return { error };
  }
  override render() {
    const e = this.state.error;
    if (!e) return this.props.children;
    const gl = /webgl/i.test(e.message);
    return (
      <div className="failed">
        <h1>hl2trx couldn’t start</h1>
        <p>{e.message}</p>
        {gl && <p>The waterfall needs WebGL2: turn on hardware acceleration in the browser’s settings, or try a current Chrome, Edge, Firefox or Safari.</p>}
        <button className="btn" onClick={() => location.reload()}>
          Reload
        </button>
      </div>
    );
  }
}

/** A panel's window looks as the panel does docked: narrow, it's still not a phone. The styles for narrow pages (the
 * main window's phone layout) are taken out of it. */
function noPhoneStyles(): void {
  for (const sheet of document.styleSheets) {
    try {
      for (const r of sheet.cssRules) if (r instanceof CSSMediaRule && narrowOnly(r.media.mediaText)) r.media.mediaText = 'not all';
    } catch {
      /* (another origin's: not ours) */
    }
  }
}

/** A window of our own (?popout=<id>: engine/windows.ts): it starts nothing of its own; the main window that opened it
 * draws into it. Without one (opened by hand, or the main window gone) it says so. */
function popoutPage(key: string): void {
  const host = document.getElementById('root')!;
  host.id = 'popout';
  if (key.startsWith('p-')) noPhoneStyles();
  // (the windows opened from a click in this one are brought forward by it, in its own code: engine/windows.ts)
  (window as Window & { hl2trxFocus?: (w: Window) => void }).hl2trxFocus = (w: Window) => w.focus();
  // (its opener: the main window; or another of its windows, opened from a click there (the main window's then
  // that one's opener); or, shown inside it (pop-ups blocked), the page it's framed in)
  type Host = Window & { hl2trxPopout?: (key: string, w: Window) => boolean };
  let ok = false;
  try {
    let w = window as Host;
    for (let i = 0; i < 4 && !ok; i++) {
      const up = (w.opener ?? (w.parent !== w ? w.parent : null)) as Host | null;
      if (!up) break;
      if (up.hl2trxPopout) ok = !!up.hl2trxPopout(key, window);
      w = up;
    }
  } catch {
    /* (another origin, or gone) */
  }
  if (!ok) {
    const d = document.createElement('div');
    d.className = 'failed';
    const h = document.createElement('h1');
    h.textContent = 'This window has no main window';
    const t = document.createElement('p');
    t.textContent = 'It shows part of hl2trx’s main window (a receiver, a panel, a decoder…), which has closed or reloaded. Close this one, and open it again from the main window.';
    d.append(h, t);
    host.append(d);
  }
}

// (in the desktop app: whether each window can be seen is the app's to say)
desktop.follow();

const popout = new URLSearchParams(location.search).get('popout');
const root = popout === null ? createRoot(document.getElementById('root')!) : null;
if (popout !== null) popoutPage(popout);

/** A session chosen: its state becomes what the page reads and writes (the settings code reads `localStorage`: it is
 * this session's state, kept on the server, not the browser's storage), then the app starts. */
async function start(s: Saved, data: Record<string, string>, info: Info): Promise<void> {
  kv.load(s, data);
  Object.defineProperty(window, 'localStorage', { value: kv, configurable: true });
  // (a reset to defaults asked for: before anything reads a setting)
  reset.apply(kv);
  const [{ App }, { useStore }] = await Promise.all([import('./ui/App'), import('./store')]);
  useStore.getState().set({ access: info.access, auth: info.auth, trusted: !!info.trusted, savedSession: s });
  // (its colours, before anything is drawn in them)
  theme.show(useStore.getState().theme, [document]);
  kv.onError = (e) => useStore.getState().set({ savedError: e });
  document.title = `${s.name} · hl2trx`;
  root!.render(
    <StrictMode>
      <Failed>
        <App />
      </Failed>
    </StrictMode>,
  );
}

root?.render(
  <StrictMode>
    <Failed>
      <Start onStart={(s, d, i) => void start(s, d, i)} />
    </Failed>
  </StrictMode>,
);
