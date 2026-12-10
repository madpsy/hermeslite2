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
import './ui/style.css';
import { kv, type Saved } from './engine/kv';
import * as reset from './engine/reset';
import { Start, type Info } from './ui/Start';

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

const root = createRoot(document.getElementById('root')!);

/** A session chosen: its state becomes what the page reads and writes (the settings code reads `localStorage`: it is
 * this session's state, kept on the server, not the browser's storage), then the app starts. */
async function start(s: Saved, data: Record<string, string>, info: Info): Promise<void> {
  kv.load(s, data);
  Object.defineProperty(window, 'localStorage', { value: kv, configurable: true });
  // (a reset to defaults asked for: before anything reads a setting)
  reset.apply(kv);
  const [{ App }, { useStore }] = await Promise.all([import('./ui/App'), import('./store')]);
  useStore.getState().set({ access: info.access, auth: info.auth, savedSession: s });
  kv.onError = (e) => useStore.getState().set({ savedError: e });
  document.title = `${s.name} · hl2trx`;
  root.render(
    <StrictMode>
      <Failed>
        <App />
      </Failed>
    </StrictMode>,
  );
}

root.render(
  <StrictMode>
    <Failed>
      <Start onStart={(s, d, i) => void start(s, d, i)} />
    </Failed>
  </StrictMode>,
);
