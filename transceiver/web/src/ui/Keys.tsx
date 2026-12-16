import { useEffect, useState } from 'react';
import { notify, useStore } from '../store';
import * as K from '../engine/keys';
import * as Cat from '../engine/catalogue';
import { run, type ActionContext } from './actions';
import * as ctltargets from './ctltargets';
import { BindingEditor } from './TargetPicker';

/** The keyboard shortcuts: a key anywhere outside a text field (or a control that used it) runs its action; a key
 * with a catalogue entry does it as a controller's button would (held: until it's let go). */
export function Shortcuts({ ctx }: { ctx: ActionContext }) {
  useEffect(() => {
    // (the keys held now that do an entry, by their code: the release goes to the same)
    const held = new Map<string, K.Extra>();
    const letGo = (code: string) => {
      const x = held.get(code);
      held.delete(code);
      if (x) ctltargets.button(x, false, `key:${code}`, { device: 'keyboard' });
    };
    const up = (e: KeyboardEvent) => letGo(e.code || e.key);
    const blur = () => [...held.keys()].forEach(letGo);
    const down = (e: KeyboardEvent) => {
      const st = useStore.getState();
      if (K.ignore(e) || st.bound === null) return;
      // While a dialog is open only its own keys (and ? to close the shortcuts).
      const c = K.chord(e);
      if (!c) return;
      const id = K.actionFor(st.keymap, c);
      const x = id ? undefined : K.extraFor(st.keyExtra, c);
      if (x) {
        if (document.querySelector('.picker-wrap')) return;
        e.preventDefault();
        const code = e.code || e.key;
        if (e.repeat && !(x.map.m === 'step')) return;
        if (e.repeat) return ctltargets.button(x, true, `key:${code}`, { device: 'keyboard' });
        if (held.has(code)) letGo(code);
        held.set(code, x);
        ctltargets.button(x, true, `key:${code}`, { device: 'keyboard' });
        return;
      }
      if (!id) return;
      if (document.querySelector('.picker-wrap') && !(id === 'help' && st.keysOpen)) return;
      const a = K.ACTIONS.find((x) => x.id === id)!;
      e.preventDefault();
      if (e.repeat && !a.repeat) return;
      run(id, ctx);
    };
    window.addEventListener('keydown', down);
    window.addEventListener('keyup', up);
    window.addEventListener('blur', blur);
    return () => {
      window.removeEventListener('keydown', down);
      window.removeEventListener('keyup', up);
      window.removeEventListener('blur', blur);
      blur();
    };
  }, [ctx]);
  return null;
}

/** The shortcuts, by group, each with its key: click a key to set another (press it; Escape to cancel; Delete
 * or Backspace to leave the action without one), and back to the defaults. */
export function KeysDialog() {
  const open = useStore((s) => s.keysOpen);
  const map = useStore((s) => s.keymap);
  const extra = useStore((s) => s.keyExtra);
  const set = useStore((s) => s.set);
  const [rec, setRec] = useState<K.ActionId | number | null>(null);
  const [draft, setDraft] = useState<Cat.Bound | null>(null);
  useEffect(() => {
    if (!open) return setRec(null);
    const key = (e: KeyboardEvent) => {
      if (rec) {
        e.preventDefault();
        e.stopPropagation();
        if (e.key === 'Escape') return setRec(null);
        if (e.key === 'Backspace' || e.key === 'Delete') {
          if (typeof rec === 'number') putExtra(extra.filter((_, i) => i !== rec));
          else put(K.bind(map, rec, '').map);
          return setRec(null);
        }
        const c = K.chord(e);
        if (!c) return;
        if (K.RESERVED.includes(c)) return notify(`${K.label(c)} is kept for the app (Space is the PTT)`);
        if (typeof rec === 'number') {
          // (a new one: the entry chosen first, then its key)
          const b = rec < extra.length ? extra[rec]! : draft;
          if (!b) return setRec(null);
          const was = K.actionFor(map, c);
          const r = K.bindExtra(map, rec < extra.length ? extra.filter((_, i) => i !== rec) : extra, c, b);
          put(r.map);
          putExtra(r.list);
          setDraft(null);
          if (was) notify(`${K.label(c)} moved from “${K.ACTIONS.find((a) => a.id === was)!.label}” (now without a key)`);
          return setRec(null);
        }
        const { map: m, took, extra: ex } = K.bind(map, rec, c, extra);
        put(m);
        if (ex && ex.length !== extra.length) putExtra(ex);
        if (took) notify(`${K.label(c)} moved from “${K.ACTIONS.find((a) => a.id === took)!.label}” (now without a key)`);
        setRec(null);
      } else if (e.key === 'Escape') set({ keysOpen: false });
    };
    window.addEventListener('keydown', key, true);
    return () => window.removeEventListener('keydown', key, true);
  }, [open, rec, map, extra, draft]);
  if (!open) return null;
  const put = (m: K.Keymap) => {
    K.save(m);
    set({ keymap: m });
  };
  const putExtra = (l: K.Extra[]) => {
    K.saveExtra(l);
    set({ keyExtra: l });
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
          <section className="keys-group keys-extra">
            <h3>More shortcuts</h3>
            <p className="dim">Anything a controller's button can do, on a key: choose it, then press the key.</p>
            {extra.map((x, i) => (
              <div key={x.key} className="keys-row">
                <BindingEditor kind="button" label={`${K.label(x.key)}: what it does`} value={x} onChange={(b) => b && putExtra(extra.map((y, j) => (j === i ? { key: y.key, fn: b.fn, map: b.map } : y)))} />
                <button className={`btn keycap ${rec === i ? 'rec' : ''}`} aria-label={`${Cat.boundLabel(x)}: ${K.label(x.key)}; change`} onClick={() => setRec(rec === i ? null : i)}>
                  {rec === i ? 'press a key…' : K.label(x.key)}
                </button>
                <button className="btn" aria-label={`Remove ${K.label(x.key)}`} onClick={() => putExtra(extra.filter((_, j) => j !== i))}>
                  ✕
                </button>
              </div>
            ))}
            <div className="keys-row">
              <BindingEditor kind="button" label="A new shortcut" value={draft} none="Choose what it does…" onChange={setDraft} />
              <button className={`btn keycap ${rec === extra.length ? 'rec' : ''}`} disabled={!draft} onClick={() => setRec(rec === extra.length ? null : extra.length)}>
                {rec === extra.length ? 'press a key…' : 'Set its key'}
              </button>
            </div>
          </section>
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
