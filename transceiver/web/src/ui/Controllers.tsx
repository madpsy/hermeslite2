// Hardware controllers: this browser's (MIDI on or off, a tuning knob or an E-Coder added) and the server computer's
// (taken for this page's radio), the E-Coder panel's settings, and the bindings: touch a control, choose what it does.

import { useEffect, useState } from 'react';
import { useStore } from '../store';
import * as C from '../engine/controllers';
import * as ctl from './ctlctl';
import { EcoderSection } from './EcoderSection';
import { TargetPicker } from './TargetPicker';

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
  const server = useStore((s) => s.ctlServer);
  const signedIn = useStore((s) => s.access) === 'full';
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
          <span className="dim">{devices.length ? devices.join(', ') : 'none in this browser'}</span>
          <button className="btn" aria-label="Close" onClick={() => set({ ctlOpen: false })}>
            ✕
          </button>
        </header>
        <div className="ctls-body">
          <h3 className="ctls-h">This browser's devices</h3>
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
          <h3 className="ctls-h">The server computer's devices</h3>
          {!server ? (
            <p className="dim">Not told yet.</p>
          ) : !server.available ? (
            <p className="dim">The server doesn't look for controllers{server.error ? `: ${server.error}` : ' (started with --no-controllers)'}.</p>
          ) : (
            <>
              {server.error && <p className="spots-state closed">{server.error}</p>}
              {server.devices.length === 0 ? (
                <p className="dim">None plugged into the server computer (E-Coder panels and MIDI controllers there are found within a few seconds).</p>
              ) : (
                <ul className="ctls-list" aria-label="The server computer's devices">
                  {server.devices.map((d) => (
                    <li key={d.id} className="ctls-row">
                      <span className="ctls-name">
                        <b>{d.name}</b> · {d.kind === 'ecoder' ? 'E-Coder' : 'MIDI'}
                      </span>
                      <span className="dim">{!d.radio ? 'serves no radio' : d.here ? (d.applying ? 'serves this radio: applied by this page' : 'serves this radio: applied by another of its pages (focused last)') : `serves ${d.radioName || d.radio}`}</span>
                      {d.here ? (
                        <button className="btn" disabled={!signedIn} title="It serves no radio, until a page takes it again" onClick={() => ctl.assign(d.id, false)}>
                          Let go
                        </button>
                      ) : (
                        <button className="btn" disabled={!signedIn || useStore.getState().bound === null} title={signedIn ? "It serves this page's radio (one radio at a time; the radio's page focused last applies it)" : 'Sign in to use the server computer’s controllers'} onClick={() => ctl.assign(d.id, true)}>
                          Use with this radio
                        </button>
                      )}
                    </li>
                  ))}
                </ul>
              )}
              <p className="dim">A device there serves one radio at a time; the page of that radio focused last applies it with this window's bindings (MIDI) and settings (E-Coder). Its footswitch and paddle key in the server.</p>
            </>
          )}
          <EcoderSection />
          <h3 className="ctls-h">MIDI and tuning knob bindings</h3>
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
                <TargetPicker
                  kind={last.input.kind}
                  label="Bind it to"
                  value={boundTo?.target ?? null}
                  none="Choose what it does…"
                  onChange={(t) => t && ctl.setBindings(C.bind(c.bindings, { input: last.input.id, name: last.input.name, kind: last.input.kind, enc: last.enc, target: t }))}
                />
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
