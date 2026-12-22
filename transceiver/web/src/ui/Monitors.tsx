import { useEffect, useRef, useState } from 'react';
import { useStore } from '../store';
import * as mon from '../engine/monitors';
import * as mixer from '../engine/mixer';
import * as reset from '../engine/reset';

/** The monitoring layouts menu: recall one (its panes, receivers and mix), save the current one, delete. */
export function Monitors({ onRecall }: { onRecall: (m: mon.Monitor) => void }) {
  const [open, setOpen] = useState(false);
  const [list, setList] = useState(() => mon.load(localStorage));
  const [name, setName] = useState('');
  // Reset to defaults: armed by the first click, done by a second within 5 s.
  const [armed, setArmed] = useState(false);
  useEffect(() => {
    if (!armed) return;
    const t = window.setTimeout(() => setArmed(false), 5000);
    return () => window.clearTimeout(t);
  }, [armed, open]);
  useEffect(() => {
    if (!open) setArmed(false);
  }, [open]);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const close = (e: PointerEvent) => !ref.current?.contains(e.target as Node) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && setOpen(false);
    document.addEventListener('pointerdown', close);
    document.addEventListener('keydown', esc);
    return () => {
      document.removeEventListener('pointerdown', close);
      document.removeEventListener('keydown', esc);
    };
  }, [open]);

  const save = () => {
    const st = useStore.getState();
    const n = name.trim();
    if (!n) return;
    const receivers = Object.values(st.receivers).map((r) => ({
      freq: Number(r.params?.freqMhz ?? 0n) / 1000,
      mode: r.params?.mode ?? 0,
      lowHz: r.params?.lowHz ?? 0,
      highHz: r.params?.highHz ?? 0,
      // (muted only by its decoder, which the layout doesn't have: heard)
      strip: { ...mixer.strip(st.mix, r.receiverId), ...(st.decoders[r.receiverId]?.muted ? { mute: false } : {}) },
    }));
    const m = mon.cleanMonitor({ name: n, layout: st.layout, receivers });
    if (!m) return;
    setList(mon.save(localStorage, m));
    setName('');
  };

  return (
    <div className="monitors" ref={ref}>
      <button aria-haspopup="menu" aria-expanded={open} title="Monitoring layouts: panes, receivers and their mix" onClick={() => setOpen(!open)}>
        Layouts
      </button>
      {open && (
        <div className="monitors-menu" role="menu">
          {list.length === 0 && <div className="st-l">No saved layouts yet</div>}
          {list.map((m) => (
            <div key={m.name} className="monitors-row">
              <button
                role="menuitem"
                className="monitors-name"
                title={`${m.layout.panes.length} pane${m.layout.panes.length > 1 ? 's' : ''}, ${m.receivers.length} receiver${m.receivers.length === 1 ? '' : 's'}`}
                onClick={() => {
                  setOpen(false);
                  onRecall(m);
                }}
              >
                {m.name}
                <span className="st-l">
                  {m.layout.panes.length} pane{m.layout.panes.length > 1 ? "s" : ""} · {m.receivers.length} rx
                </span>
              </button>
              <button aria-label={`Delete ${m.name}`} title="Delete" onClick={() => setList(mon.remove(localStorage, m.name))}>
                ✕
              </button>
            </div>
          ))}
          <form
            className="monitors-save"
            onSubmit={(e) => {
              e.preventDefault();
              save();
            }}
          >
            <input value={name} maxLength={40} placeholder="Save this layout as…" aria-label="Layout name" onChange={(e) => setName(e.target.value)} />
            <button type="submit" disabled={!name.trim()}>
              Save
            </button>
          </form>
          <div className="monitors-reset">
            <button
              role="menuitem"
              className={armed ? 'armed' : ''}
              title={`Every setting back to its default, then the page reloads. Kept: ${Object.values(reset.KEEP).slice(1).join(', ')}.`}
              onClick={() => {
                if (!armed) return setArmed(true);
                reset.request();
                location.reload();
              }}
            >
              {armed ? 'Click again to reset everything' : 'Reset to defaults…'}
            </button>
            {armed && <div className="st-l">Every setting, receiver and panel goes back to its default. Kept: {Object.values(reset.KEEP).slice(1).join(', ')}.</div>}
          </div>
        </div>
      )}
    </div>
  );
}
