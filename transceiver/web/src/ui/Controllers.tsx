// Hardware controllers: MIDI on or off, a tuning knob added, and the bindings: touch a control, choose what it does.

import { useEffect, useState } from 'react';
import { useStore } from '../store';
import * as C from '../engine/controllers';
import * as ctl from './ctlctl';

export function ControllersDialog() {
  const open = useStore((s) => s.ctlOpen);
  if (!open) return null;
  return <Dialog />;
}

const ENC_NAME: Record<C.Enc, string> = { twos: '1 / 127', offset: '65 / 63', signbit: '1 / 65' };

function Dialog() {
  const set = useStore((s) => s.set);
  const c = useStore((s) => s.ctl);
  const last = useStore((s) => s.ctlLast);
  const devices = useStore((s) => s.ctlDevices);
  const [err, setErr] = useState('');
  const fits = last ? C.targetsFor(last.input.kind) : [];
  const [pick, setPick] = useState(0);
  useEffect(() => setPick(0), [last?.input.id, last?.input.kind]);
  useEffect(() => {
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && set({ ctlOpen: false });
    window.addEventListener('keydown', esc);
    return () => window.removeEventListener('keydown', esc);
  }, [set]);
  const boundTo = last ? c.bindings.find((b) => b.input === last.input.id) : undefined;
  const isCc = (id: string) => id.includes(':cc:');
  const put = (b: C.Binding, p: Partial<C.Binding>) => ctl.setBindings(c.bindings.map((x) => (x === b ? { ...x, ...p } : x)));

  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && set({ ctlOpen: false })}>
      <section className="picker ctls" role="dialog" aria-label="Controllers">
        <header>
          <h2>Controllers</h2>
          <span className="dim">{devices.length ? devices.join(', ') : 'none connected'}</span>
          <button className="btn" aria-label="Close" onClick={() => set({ ctlOpen: false })}>
            ✕
          </button>
        </header>
        <div className="ctls-body">
          <div className="spots-row">
            <button
              className={`btn ${c.midi ? 'on' : ''}`}
              aria-pressed={c.midi}
              disabled={!ctl.midiSupported()}
              title="MIDI controllers (knobs, faders, buttons, a DJ controller's jog wheel)"
              onClick={() => void ctl.setMidi(!c.midi).then((e) => setErr(e ?? ''))}
            >
              MIDI
            </button>
            <button className="btn" disabled={!ctl.hidSupported()} title="A ShuttleXpress, ShuttlePRO or PowerMate (the browser asks which)" onClick={() => void ctl.addHid().then((e) => setErr(e ?? ''))}>
              Add a tuning knob…
            </button>
            {err && <span className="spots-state closed">{err}</span>}
          </div>
          <section className="ctls-learn" aria-live="polite">
            {!last ? (
              <p className="dim">Move or press a control to bind it (controls do nothing while this is open).</p>
            ) : (
              <div className="spots-row">
                <span className="ctls-name">
                  <b>{last.input.name}</b> · {last.input.kind}
                  {last.enc ? ` (${ENC_NAME[last.enc]})` : ''}
                  {boundTo ? ` · now: ${C.targetLabel(boundTo.target)}` : ''}
                </span>
                <select value={pick} onChange={(e) => setPick(Number(e.target.value))} aria-label="What it does">
                  {fits.map((f, i) => (
                    <option key={i} value={i}>
                      {f.label}
                    </option>
                  ))}
                </select>
                <button
                  className="btn primary"
                  onClick={() => ctl.setBindings(C.bind(c.bindings, { input: last.input.id, name: last.input.name, kind: last.input.kind, enc: last.enc, target: fits[pick]!.target }))}
                >
                  Bind
                </button>
              </div>
            )}
          </section>
          {c.bindings.length === 0 ? (
            <p className="picker-empty">No bindings yet.</p>
          ) : (
            <ul className="ctls-list" aria-label="Bindings">
              {c.bindings.map((b) => (
                <li key={b.input} className="ctls-row">
                  <span className="ctls-name">{b.name}</span>
                  {isCc(b.input) ? (
                    <select value={b.kind} aria-label={`${b.name}: kind`} onChange={(e) => put(b, { kind: e.target.value as C.Kind, target: C.targetsFor(e.target.value as C.Kind)[0]!.target })}>
                      <option value="knob">knob</option>
                      <option value="fader">fader</option>
                      <option value="button">button</option>
                    </select>
                  ) : (
                    <span className="dim">{b.kind}</span>
                  )}
                  {b.kind === 'knob' && isCc(b.input) && (
                    <select value={b.enc ?? 'twos'} aria-label={`${b.name}: encoding`} onChange={(e) => put(b, { enc: e.target.value as C.Enc })} title="How the knob says which way it turned">
                      {(Object.keys(ENC_NAME) as C.Enc[]).map((k) => (
                        <option key={k} value={k}>
                          {ENC_NAME[k]}
                        </option>
                      ))}
                    </select>
                  )}
                  <span className="ctls-arrow">→</span>
                  <span className="ctls-target">{C.targetLabel(b.target)}</span>
                  {b.kind !== 'button' && (
                    <button className={`btn ${b.invert ? 'on' : ''}`} aria-pressed={!!b.invert} title="The other way round" onClick={() => put(b, { invert: !b.invert })}>
                      ⇄
                    </button>
                  )}
                  <button className="btn" aria-label={`Remove ${b.name}`} onClick={() => ctl.setBindings(c.bindings.filter((x) => x !== b))}>
                    ✕
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
      </section>
    </div>
  );
}
