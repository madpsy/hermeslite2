// Hardware controllers: this browser's (MIDI on or off, a tuning knob, an E-Coder, an RC-28 or a TM-2 added) and the
// server computer's (taken for this page's radio), each panel's settings, and the bindings: touch a control, choose
// what it does from the catalogue and how (its mapping), in which layer, on which deck's receiver; what its LED shows;
// meters on a controller's level LEDs; a device's bindings kept as a profile file.

import { useEffect, useRef, useState } from 'react';
import { useStore } from '../store';
import * as C from '../engine/controllers';
import * as Cat from '../engine/catalogue';
import * as M from '../engine/midi';
import { LED_WHATS } from '../engine/ecoder';
import * as ctl from './ctlctl';
import { EcoderSection } from './EcoderSection';
import { Rc28Section, Tm2Section } from './HidSections';
import { BindingEditor } from './TargetPicker';

export function ControllersDialog() {
  const open = useStore((s) => s.ctlOpen);
  if (!open) return null;
  return <Dialog />;
}

const KIND_NAME: Record<string, string> = { ecoder: 'E-Coder', rc28: 'RC-28', tm2: 'TM-2', midi: 'MIDI' };
const LAYER_NAME = (l: number) => (l ? `Layer ${l + 1}` : 'Base');
const DECK_NAME = (d: number) => (d ? `Receiver ${String.fromCharCode(64 + d)}` : 'The selected receiver');

function Dialog() {
  const set = useStore((s) => s.set);
  const c = useStore((s) => s.ctl);
  const last = useStore((s) => s.ctlLast);
  const devices = useStore((s) => s.ctlDevices);
  const [err, setErr] = useState('');
  const [layer, setLayer] = useState(0);
  const server = useStore((s) => s.ctlServer);
  const signedIn = useStore((s) => s.access) === 'full';
  // (the buttons touched lately: a jog wheel's touch-sensitive top is one)
  const buttons = useRef(new Map<string, string>());
  if (last?.input.kind === 'button') buttons.current.set(last.input.id, last.input.name);
  useEffect(() => {
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && set({ ctlOpen: false });
    window.addEventListener('keydown', esc);
    return () => window.removeEventListener('keydown', esc);
  }, [set]);
  const isCc = (id: string) => /:(cc|cc14|nrpn|rpn):/.test(id);
  const put = (b: C.Binding, p: Partial<C.Binding>) => ctl.setBindings(c.bindings.map((x) => (x === b ? { ...x, ...p } : x)));
  const boundTo = last ? c.bindings.find((b) => b.input === last.input.id && (b.layer ?? 0) === layer) : undefined;
  const byDevice = new Map<string, C.Binding[]>();
  for (const b of c.bindings) byDevice.set(C.deviceOf(b.input), [...(byDevice.get(C.deviceOf(b.input)) ?? []), b]);
  const devs = C.devicesIn(c);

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
              title="MIDI controllers (knobs, faders, buttons, pads, a DJ controller's jog wheels and crossfader)"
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
                <p className="dim">None plugged into the server computer (E-Coder panels, RC-28s, TM-2s and MIDI controllers there are found within a few seconds).</p>
              ) : (
                <ul className="ctls-list" aria-label="The server computer's devices">
                  {server.devices.map((d) => (
                    <li key={d.id} className="ctls-row">
                      <span className="ctls-name">
                        <b>{d.name}</b> · {KIND_NAME[d.kind] ?? d.kind}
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
              <p className="dim">A device there serves one radio at a time; the page of that radio focused last applies it with this window's bindings and settings. Its PTT (the E-Coder's footswitch and paddle, the RC-28's TX button, keys and MIDI controls bound to PTT) keys in the server.</p>
            </>
          )}
          <EcoderSection />
          <Rc28Section />
          <Tm2Section />
          <h3 className="ctls-h">MIDI and tuning knob bindings</h3>
          <section className="ctls-learn" aria-live="polite">
            <div className="spots-row">
              <span className="dim">Binding into</span>
              <div className="seg" role="group" aria-label="Layer">
                {Array.from({ length: Cat.LAYERS }, (_, l) => (
                  <button key={l} className={layer === l ? 'on' : ''} title={l ? `Used while a control bound to “Layer” has chosen ${LAYER_NAME(l)} (held or toggled)` : 'Used unless another layer is chosen'} onClick={() => setLayer(l)}>
                    {LAYER_NAME(l)}
                  </button>
                ))}
              </div>
            </div>
            {!last ? (
              <p className="dim">Move or press a control to bind it (controls do nothing while this is open).</p>
            ) : (
              <div className="spots-row">
                <span className="ctls-name">
                  <b>{last.input.name}</b> · {last.input.kind}
                  {last.enc ? ` (${M.ENC_NAME[last.enc]})` : ''}
                  {boundTo ? ` · now: ${Cat.boundLabel(boundTo)}` : ''}
                </span>
                <BindingEditor
                  kind={boundTo?.kind ?? last.input.kind}
                  label="Bind it to"
                  value={boundTo ? { fn: boundTo.fn, map: boundTo.map } : null}
                  none="Choose what it does…"
                  onChange={(t) =>
                    t &&
                    ctl.setBindings(C.bind(c.bindings, { ...(boundTo ?? {}), input: last.input.id, name: last.input.name, kind: boundTo?.kind ?? last.input.kind, ...(last.enc && !boundTo ? { enc: last.enc } : {}), ...(layer ? { layer } : {}), fn: t.fn, map: t.map }))
                  }
                />
              </div>
            )}
          </section>
          {c.bindings.length === 0 ? (
            <p className="picker-empty">No bindings yet.</p>
          ) : (
            [...byDevice].map(([dev, list]) => (
              <section key={dev} aria-label={dev}>
                <div className="spots-row">
                  <b>{dev.replace(/^(midi|hid):/, '')}</b>
                  <Profile device={dev} />
                </div>
                <ul className="ctls-list" aria-label={`Bindings: ${dev}`}>
                  {list.map((b) => (
                    <BindingRow key={`${b.input}|${b.layer ?? 0}`} b={b} put={(p) => put(b, p)} remove={() => ctl.setBindings(c.bindings.filter((x) => x !== b))} cc={isCc(b.input)} buttons={buttons.current} />
                  ))}
                </ul>
              </section>
            ))
          )}
          <Meters last={last} />
          {devs.length === 0 && <Profile device={last ? C.deviceOf(last.input.id) : ''} />}
        </div>
      </section>
    </div>
  );
}

function BindingRow({ b, put, remove, cc, buttons }: { b: C.Binding; put: (p: Partial<C.Binding>) => void; remove: () => void; cc: boolean; buttons: Map<string, string> }) {
  const [more, setMore] = useState(false);
  return (
    <li className="ctls-row ctls-binding">
      <span className="ctls-name">
        {b.name}
        {b.layer ? <span className="dim"> · {LAYER_NAME(b.layer)}</span> : null}
      </span>
      {cc ? (
        <select value={b.kind} aria-label={`${b.name}: kind`} title="What the control is (learned from what it sends)" onChange={(e) => put({ kind: e.target.value as C.Kind, ...Cat.bound(Cat.fnsFor(e.target.value as C.Kind)[0]!.id, e.target.value as C.Kind)! })}>
          <option value="knob">knob (relative)</option>
          <option value="fader">fader / pot (absolute)</option>
          <option value="button">button</option>
        </select>
      ) : (
        <span className="dim">{b.kind}</span>
      )}
      {b.kind === 'knob' && cc && (
        <select value={b.enc ?? 'twos'} aria-label={`${b.name}: encoding`} onChange={(e) => put({ enc: e.target.value as C.Enc })} title="How the knob says which way it turned">
          {M.ENCS.map((k) => (
            <option key={k} value={k}>
              {M.ENC_NAME[k]}
            </option>
          ))}
        </select>
      )}
      <span className="ctls-arrow">→</span>
      <BindingEditor kind={b.kind} label={b.name} value={{ fn: b.fn, map: b.map }} onChange={(t) => t && put({ fn: t.fn, map: t.map })} />
      {b.kind !== 'button' && (
        <button className={`btn ${b.invert ? 'on' : ''}`} aria-pressed={!!b.invert} title="The other way round" onClick={() => put({ invert: !b.invert })}>
          ⇄
        </button>
      )}
      <button className={`btn ${more ? 'on' : ''}`} aria-expanded={more} title="Its receiver, hold and double press, jog touch, LED" onClick={() => setMore(!more)}>
        ⋯
      </button>
      <button className="btn" aria-label={`Remove ${b.name}`} onClick={remove}>
        ✕
      </button>
      {more && (
        <div className="ctls-more">
          <label title="Deck A and deck B as two receivers: a control on a deck works its receiver whichever is selected">
            Acts on{' '}
            <select value={b.deck ?? 0} onChange={(e) => put({ deck: Number(e.target.value) || undefined })}>
              {Array.from({ length: C.DECKS + 1 }, (_, d) => (
                <option key={d} value={d}>
                  {DECK_NAME(d)}
                </option>
              ))}
            </select>
          </label>
          {b.kind === 'button' && (
            <>
              <span className="ctls-sub">
                Held (600 ms):{' '}
                <BindingEditor kind="button" label={`${b.name} held`} value={b.second ?? null} none="Nothing more" onChange={(t) => put({ second: t ?? undefined })} />
              </span>
              <span className="ctls-sub" title="A single press then waits 300 ms, to be sure no second press follows">
                Pressed twice:{' '}
                <BindingEditor kind="button" label={`${b.name} pressed twice`} value={b.double ?? null} none="Nothing more" onChange={(t) => put({ double: t ?? undefined })} />
              </span>
            </>
          )}
          {b.kind === 'knob' && (
            <label title="A jog wheel's touch-sensitive top: touched, the wheel goes fine (or turns only then); let go, it stops">
              Touch{' '}
              <select value={b.touch ?? ''} onChange={(e) => put({ touch: e.target.value || undefined, touchMode: e.target.value ? (b.touchMode ?? 'fine') : undefined })}>
                <option value="">none</option>
                {[...buttons].map(([id, name]) => (
                  <option key={id} value={id}>
                    {name}
                  </option>
                ))}
                {b.touch && !buttons.has(b.touch) && <option value={b.touch}>{b.touch}</option>}
              </select>
              {b.touch && (
                <select value={b.touchMode ?? 'fine'} aria-label="Touched" onChange={(e) => put({ touchMode: e.target.value as 'fine' | 'only' })}>
                  <option value="fine">fine while touched</option>
                  <option value="only">turns only while touched</option>
                </select>
              )}
            </label>
          )}
          {b.input.startsWith('midi:') && (
            <label title="What the control's LED (or ring) shows, sent back to the controller">
              LED{' '}
              <select value={b.led?.when ?? ''} onChange={(e) => put({ led: e.target.value ? { ...(b.led ?? {}), when: e.target.value } : undefined })}>
                <option value="">off (nothing sent)</option>
                <option value="fn">what it does (on, chosen, held)</option>
                {b.kind !== 'button' && <option value="value">its value (a ring, a motor fader)</option>}
                {LED_WHATS.filter((w) => w.v !== 'shift' && !w.v.startsWith('second')).map((w) => (
                  <option key={w.v} value={w.v}>
                    {w.label}
                  </option>
                ))}
              </select>
              {b.led && b.led.when !== 'value' && (
                <>
                  <label>
                    <input type="checkbox" checked={!!b.led.blink} onChange={(e) => put({ led: { ...b.led!, blink: e.target.checked } })} /> blink
                  </label>
                  <input className="numin" type="number" min={0} max={127} value={b.led.on ?? 127} title="Sent lit (many controllers take a colour here)" aria-label="Lit value" onChange={(e) => put({ led: { ...b.led!, on: Number(e.target.value) } })} />
                  <input className="numin" type="number" min={0} max={127} value={b.led.off ?? 0} title="Sent dark" aria-label="Dark value" onChange={(e) => put({ led: { ...b.led!, off: Number(e.target.value) } })} />
                </>
              )}
            </label>
          )}
        </div>
      )}
    </li>
  );
}

/** Meters on a controller's level LEDs: the last control touched shows one. */
function Meters({ last }: { last: { input: C.Input } | null }) {
  const meters = useStore((s) => s.ctl.meters);
  const can = !!last && last.input.id.startsWith('midi:') && M.out(last.input.id, 0) !== null;
  return (
    <section aria-label="Meters">
      <div className="spots-row">
        <b>Meters on a controller</b>
        <button
          className="btn"
          disabled={!can}
          title={can ? `A meter on ${last!.input.name}'s LEDs` : 'Touch the control whose LEDs show it (a CC or note a VU meter takes)'}
          onClick={() => last && ctl.setMeters([...meters.filter((m) => m.to !== last.input.id), { to: last.input.id, name: last.input.name, what: 'smeter' }])}
        >
          Show a meter on the last control
        </button>
      </div>
      {meters.length > 0 && (
        <ul className="ctls-list" aria-label="Meters">
          {meters.map((m) => (
            <li key={m.to} className="ctls-row">
              <span className="ctls-name">{m.name}</span>
              <select value={m.what} aria-label={`${m.name}: meter`} onChange={(e) => ctl.setMeters(meters.map((x) => (x === m ? { ...x, what: e.target.value as C.MeterWhat } : x)))}>
                {C.METER_WHATS.map((w) => (
                  <option key={w.v} value={w.v}>
                    {w.label}
                  </option>
                ))}
              </select>
              <label title="Its LEDs (0: a smooth value)">
                LEDs <input className="numin" type="number" min={0} max={127} value={m.segments ?? 0} onChange={(e) => ctl.setMeters(meters.map((x) => (x === m ? { ...x, segments: Number(e.target.value) || undefined } : x)))} />
              </label>
              <button className="btn" aria-label={`Remove ${m.name}`} onClick={() => ctl.setMeters(meters.filter((x) => x !== m))}>
                ✕
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

/** A device's bindings and meters saved to a file, or loaded from one (in place of its own). */
function Profile({ device }: { device: string }) {
  const c = useStore((s) => s.ctl);
  const file = useRef<HTMLInputElement>(null);
  const [msg, setMsg] = useState('');
  if (!device) return null;
  const name = device.replace(/^(midi|hid):/, '');
  const save = () => {
    const a = document.createElement('a');
    a.href = URL.createObjectURL(new Blob([C.exportProfile(c, device, name)], { type: 'application/json' }));
    a.download = `${name.replace(/[^\w.-]+/g, '_')}.controller.json`;
    a.click();
    URL.revokeObjectURL(a.href);
  };
  const load = (f: File) =>
    f.text().then((t) => {
      try {
        ctl.importProfile(device, t);
        setMsg(`${f.name}: loaded`);
      } catch (e) {
        setMsg(`${f.name}: ${(e as Error).message}`);
      }
    });
  return (
    <span className="ctls-profile">
      <button className="btn" title={`${name}'s bindings and meters as a file (to keep, share, or load on another computer)`} onClick={save}>
        Save profile…
      </button>
      <button className="btn" title={`Bindings and meters for ${name} from a profile file (in place of its own)`} onClick={() => file.current?.click()}>
        Load profile…
      </button>
      <input ref={file} type="file" accept=".json,application/json" hidden onChange={(e) => e.target.files?.[0] && void load(e.target.files[0])} />
      {msg && <span className="dim">{msg}</span>}
    </span>
  );
}
