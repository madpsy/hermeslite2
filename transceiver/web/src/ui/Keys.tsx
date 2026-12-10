import { useEffect, useState } from 'react';
import { notify, useStore } from '../store';
import * as K from '../engine/keys';
import { run, type ActionContext } from './actions';

/** The keyboard shortcuts: a key anywhere outside a text field (or a control that used it) runs its action. */
export function Shortcuts({ ctx }: { ctx: ActionContext }) {
  useEffect(() => {
    const down = (e: KeyboardEvent) => {
      const st = useStore.getState();
      if (K.ignore(e) || st.bound === null) return;
      // While a dialog is open only its own keys (and ? to close the shortcuts).
      const c = K.chord(e);
      if (!c) return;
      const id = K.actionFor(st.keymap, c);
      if (!id) return;
      if (document.querySelector('.picker-wrap') && !(id === 'help' && st.keysOpen)) return;
      const a = K.ACTIONS.find((x) => x.id === id)!;
      e.preventDefault();
      if (e.repeat && !a.repeat) return;
      run(id, ctx);
    };
    window.addEventListener('keydown', down);
    return () => window.removeEventListener('keydown', down);
  }, [ctx]);
  return null;
}

/** The shortcuts, by group, each with its key: click a key to set another (press it; Escape to cancel; Delete
 * or Backspace to leave the action without one), and back to the defaults. */
export function KeysDialog() {
  const open = useStore((s) => s.keysOpen);
  const map = useStore((s) => s.keymap);
  const set = useStore((s) => s.set);
  const [rec, setRec] = useState<K.ActionId | null>(null);
  useEffect(() => {
    if (!open) return setRec(null);
    const key = (e: KeyboardEvent) => {
      if (rec) {
        e.preventDefault();
        e.stopPropagation();
        if (e.key === 'Escape') return setRec(null);
        if (e.key === 'Backspace' || e.key === 'Delete') {
          put(K.bind(map, rec, '').map);
          return setRec(null);
        }
        const c = K.chord(e);
        if (!c) return;
        if (K.RESERVED.includes(c)) return notify(`${K.label(c)} is kept for the app (Space is the PTT)`);
        const { map: m, took } = K.bind(map, rec, c);
        put(m);
        if (took) notify(`${K.label(c)} moved from “${K.ACTIONS.find((a) => a.id === took)!.label}” (now without a key)`);
        setRec(null);
      } else if (e.key === 'Escape') set({ keysOpen: false });
    };
    window.addEventListener('keydown', key, true);
    return () => window.removeEventListener('keydown', key, true);
  }, [open, rec, map]);
  if (!open) return null;
  const put = (m: K.Keymap) => {
    K.save(m);
    set({ keymap: m });
  };
  const groups = [...new Set(K.ACTIONS.map((a) => a.group))];
  const changed = K.ACTIONS.some((a) => map[a.id] !== a.key);
  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && set({ keysOpen: false })}>
      <section className="picker keys" role="dialog" aria-label="Keyboard shortcuts">
        <header>
          <h2>Keyboard shortcuts</h2>
          <span className="dim">Click a key to change it</span>
          <button className="btn" disabled={!changed} onClick={() => put(K.defaults())}>
            Defaults
          </button>
          <button className="btn" aria-label="Close" onClick={() => set({ keysOpen: false })}>
            ✕
          </button>
        </header>
        <div className="keys-body">
          {groups.map((g) => (
            <section key={g} className="keys-group">
              <h3>{g}</h3>
              {K.ACTIONS.filter((a) => a.group === g).map((a) => (
                <div key={a.id} className="keys-row">
                  <span>{a.label}</span>
                  <button
                    className={`btn keycap ${rec === a.id ? 'rec' : ''} ${map[a.id] ? '' : 'none'}`}
                    aria-label={`${a.label}: ${map[a.id] ? K.label(map[a.id]) : 'no key'}; change`}
                    onClick={() => setRec(rec === a.id ? null : a.id)}
                  >
                    {rec === a.id ? 'press a key…' : K.label(map[a.id])}
                  </button>
                </div>
              ))}
            </section>
          ))}
          <section className="keys-group">
            <h3>Fixed</h3>
            <div className="keys-row">
              <span>Push to talk (hold; CW: the key)</span>
              <span className="keycap fixed">Space</span>
            </div>
            <div className="keys-row">
              <span>Over a control: tune or step it (shift: coarse, alt: fine)</span>
              <span className="keycap fixed">wheel, ↑ ↓</span>
            </div>
          </section>
        </div>
      </section>
    </div>
  );
}
