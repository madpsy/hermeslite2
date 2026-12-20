// USB SDRs: a receiver on an SDR plugged into the server's own USB (an SDRplay RSP or an Airspy HF+). The server opens
// the device and runs its own receiver chain on its I/Q, so every receiver control works as on the radio's; any
// number of this server's receivers share one device (its window placed to cover them). The window (a dock panel; a
// dialog without a dock) lists what's plugged in and what's saved, checks each kind layer by layer (USB, its library,
// its service, a stream), names and calibrates a device and sets its controls (drawn from what its kind offers, so
// nothing here knows one kind from another; saved for everyone on this server, and applied at once to one that's
// open), and starts a receiver on one; its list is the new receiver window's USB SDR choice too (AddRx.tsx); the
// receiver's badge says how it's doing.

import { useEffect, useRef, useState } from 'react';
import { useStore } from '../store';
import * as D from '../engine/dock';
import * as U from '../engine/usbsdr';
import * as windows from '../engine/windows';
import { UsbCheckStep_State as Step, UsbRxState_Phase as Phase, type ReceiverParams, type ReceiverState, type UsbCheck, type UsbDevice } from '../wire/gen/control_pb';
import { edit as dockEdit, InPanel, useDock } from './Dock';
import { SourceMark } from './SourceLogo';
import * as usbctl from './usbctl';

/** Open the window: its panel in the dock (its window brought forward if it has one), or the dialog without one. */
export function openUsb(): void {
  if (useDock.getState().docked) {
    if (!windows.focus('p-usb')) dockEdit((l) => D.show(l, 'usb', true));
  } else useStore.getState().set({ usbOpen: true });
}

/** The window: in the dock (a panel), and over the page when asked for without one, or from the radio list. */
export function UsbHost() {
  const docked = useDock((s) => s.docked);
  const open = useStore((s) => s.usbOpen);
  const set = useStore((s) => s.set);
  useEffect(() => {
    if (!open) return;
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && set({ usbOpen: false });
    window.addEventListener('keydown', esc);
    return () => window.removeEventListener('keydown', esc);
  }, [open, set]);
  return (
    <>
      {docked && (
        <InPanel id="usb">
          <UsbPanel />
        </InPanel>
      )}
      {open && (
        <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && set({ usbOpen: false })}>
          <section className="picker ub kw usb" role="dialog" aria-label="USB SDRs">
            <header>
              <h2>
                <SourceMark kind="usb" size={16} /> USB SDRs
              </h2>
              <button className="btn" aria-label="Close" onClick={() => set({ usbOpen: false })}>
                ✕
              </button>
            </header>
            <UsbPanel />
          </section>
        </div>
      )}
    </>
  );
}

/** The listing, as asked for here: a fresh list on opening, Refresh and Check, and what went wrong. */
function useListing(full: boolean) {
  const [busy, setBusy] = useState<'list' | 'check' | null>(null);
  const [err, setErr] = useState('');
  const run = async (check: boolean) => {
    if (!full) return;
    setBusy(check ? 'check' : 'list');
    setErr('');
    try {
      await usbctl.list(check);
    } catch (e) {
      setErr((e as Error).message);
    } finally {
      setBusy(null);
    }
  };
  // (asked for each time it opens: what's plugged in changes)
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(() => void run(false), [full]);
  return { busy, err, run };
}

/** Refresh and Check, with what they're doing. */
function ListBar({ busy, err, count, run }: { busy: 'list' | 'check' | null; err: string; count: number | null; run: (check: boolean) => void }) {
  return (
    <>
      <div className="ub-bar">
        <span className="dim" role="status">
          {busy === 'check' ? 'Checking each kind (a few seconds: it streams briefly)…' : busy === 'list' ? 'Asking the drivers…' : count === null ? 'Not listed yet' : `${count} plugged in`}
        </span>
        <button className="btn" disabled={!!busy} title="List what’s plugged in again" onClick={() => run(false)}>
          Refresh
        </button>
        <button className="btn" disabled={!!busy} title="Check each kind layer by layer: USB, its library, its service, a short stream" onClick={() => run(true)}>
          {busy === 'check' ? 'Checking…' : 'Check'}
        </button>
      </div>
      {err && <p className="warn-text">{err}</p>}
    </>
  );
}

export function UsbPanel() {
  const full = useStore((s) => s.access) === 'full';
  const devices = useStore((s) => s.usbDevices);
  const checks = useStore((s) => s.usbChecks);
  const l = useListing(full);
  const present = devices ? devices.filter((d) => d.present).length : null;
  return (
    <div className="ub-body kw-body usb-body">
      <p className="dim kw-intro">
        An SDRplay RSP or an Airspy HF+ plugged into this server’s own USB. This server runs its own receiver on its I/Q, so every control works as on your radio’s; any number of
        receivers share one device, its window placed to cover them (one outside it is silent until tuned back in). No radio is needed to listen; you transmit on your radio as usual.
      </p>
      {!full && <p className="warn-text">Sign in to use this server’s USB SDRs.</p>}
      {full && <ListBar busy={l.busy} err={l.err} count={present} run={(c) => void l.run(c)} />}
      <section className="kw-sec" aria-label="Devices">
        <h3>Devices{devices?.length ? ` (${devices.length})` : ''}</h3>
        <DeviceList devices={devices ?? []} full={full} listed={devices !== null} />
      </section>
      {checks.length > 0 && (
        <section className="kw-sec" aria-label="Checks">
          <h3>Checks</h3>
          <Checks checks={checks} />
        </section>
      )}
    </div>
  );
}

/** The devices to listen on, for the new receiver window: those plugged in (one in use by another program greyed;
 * one open here already shared), Check when there are none, and Manage… beside it. */
export function UsbBrowse() {
  const full = useStore((s) => s.access) === 'full';
  const devices = useStore((s) => s.usbDevices);
  const checks = useStore((s) => s.usbChecks);
  const l = useListing(full);
  if (!full) return <p className="warn-text">Sign in to use this server’s USB SDRs.</p>;
  const list = U.listable(devices ?? []);
  return (
    <>
      <ListBar busy={l.busy} err={l.err} count={devices ? list.length : null} run={(c) => void l.run(c)} />
      {devices && !list.length && !l.busy && (
        <div className="ub-empty kw-empty">
          <p>Nothing plugged into this server’s USB that it can use.</p>
          <p className="dim">An SDRplay RSP (with SDRplay’s API installed on the server) or an Airspy HF+. Check says what’s missing.</p>
        </div>
      )}
      {list.length > 0 && <PickList devices={list} />}
      {checks.length > 0 && <Checks checks={checks} />}
    </>
  );
}

/** The plugged-in devices as choices: each one's name, what it is, and how it is. */
export function PickList({ devices }: { devices: UsbDevice[] }) {
  return (
    <table className="ub-table">
      <tbody>
        {devices.map((d) => {
          const why = U.listenReason(d);
          return (
            <tr key={d.key} className={why ? 'ub-full' : ''}>
              <td>
                <SourceMark kind="usb" size={12} /> <b>{U.nameOf(d)}</b>
                <div className="dim ub-url">
                  {U.modelLine(d)}
                  {d.detail && ` · ${d.detail}`}
                  <StateChip d={d} />
                </div>
              </td>
              <td className="ub-acts">
                <button className="btn primary" disabled={!!why} title={why || (d.ours ? 'Another receiver on it: they share it' : undefined)} onClick={() => usbctl.listen(d.key)}>
                  Listen
                </button>
              </td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

/** How a device is now, as a chip. */
function StateChip({ d }: { d: UsbDevice }) {
  const s = U.stateOf(d);
  return <span className={`ub-chip ${s === 'busy' || s === 'unplugged' ? 'warn' : ''}`}>{U.STATE_TEXT[s]}</span>;
}

/** Every device, plugged in or saved: what each is and how it is, Listen, and its settings. */
export function DeviceList({ devices, full, listed }: { devices: UsbDevice[]; full: boolean; listed: boolean }) {
  const [edit, setEdit] = useState<string | null>(null);
  if (!devices.length)
    return <p className="dim ub-empty">{listed ? 'None plugged in or saved. Check says what this server can and can’t see.' : 'Not listed yet.'}</p>;
  return (
    <table className="ub-table">
      <tbody>
        {devices.map((d) => {
          const why = U.listenReason(d);
          return (
            <tr key={d.key}>
              <td>
                <SourceMark kind="usb" size={12} /> <b>{U.nameOf(d)}</b>
                <div className="dim ub-url">
                  {U.modelLine(d)}
                  {d.detail && ` · ${d.detail}`}
                  <StateChip d={d} />
                  {d.saved && <span className="ub-chip">saved</span>}
                  {d.calDb !== 0 && (
                    <span className="ub-chip">
                      cal {d.calDb > 0 ? '+' : ''}
                      {+d.calDb.toFixed(1)} dB
                    </span>
                  )}
                </div>
                {edit === d.key && <DeviceEdit d={d} onDone={() => setEdit(null)} />}
              </td>
              <td className="ub-acts">
                <button className="btn primary" disabled={!full || !!why} title={why || undefined} onClick={() => usbctl.listen(d.key)}>
                  Listen
                </button>
                <button className="btn" disabled={!full} aria-expanded={edit === d.key} onClick={() => setEdit(edit === d.key ? null : d.key)}>
                  Settings
                </button>
              </td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

const dbIn = (s: string, lo: number, hi: number): number | null => {
  const v = Number(s.trim());
  return s.trim() !== '' && Number.isFinite(v) && v >= lo && v <= hi ? Math.round(v * 10) / 10 : null;
};

/** A device's name, calibration and controls; Save (applied at once if it's open), Forget for a saved one. */
export function DeviceEdit({ d, onDone }: { d: UsbDevice; onDone: () => void }) {
  const opts = U.optionsOf(d.optionsJson);
  const [name, setName] = useState(d.label);
  const [cal, setCal] = useState(String(+d.calDb.toFixed(1)));
  const [values, setValues] = useState<U.Settings>(() => U.settingsOf(d.settingsJson));
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState('');
  const [done, setDone] = useState('');
  const [forgetting, setForgetting] = useState(false);
  const calV = dbIn(cal, -40, 40);
  const run = async (f: () => Promise<unknown>, said: string, close = false) => {
    setBusy(true);
    setErr('');
    setDone('');
    try {
      await f();
      if (close) onDone();
      else setDone(said);
    } catch (e) {
      setErr((e as Error).message);
    } finally {
      setBusy(false);
    }
  };
  // (an unplugged one has no options: its settings sent back as they are)
  const settings = opts ? U.settingsJson(opts.controls, values) : d.settingsJson;
  return (
    <div className="ub-edit usb-edit">
      <label className="rot-row">
        Name
        <input value={name} maxLength={60} placeholder={U.defaultName(d)} onChange={(e) => setName(e.target.value)} />
      </label>
      <label className="rot-row" title="Added to its levels (dBm): this device’s own calibration, against a known signal">
        Calibration
        <input className="kw-num" type="number" step={0.1} min={-40} max={40} value={cal} onChange={(e) => setCal(e.target.value)} /> dB
      </label>
      {opts ? (
        <Controls controls={opts.controls} values={values} onChange={(id, v) => setValues({ ...values, [id]: v })} />
      ) : (
        <p className="dim">Its controls show while it’s plugged in.</p>
      )}
      {opts?.note && <p className="dim usb-note">{opts.note}</p>}
      {opts && opts.hiHz > opts.loHz && (
        <p className="dim usb-note">
          Tunes {U.rangeMHz(opts.loHz, opts.hiHz)}
          {opts.maxSpanHz > 0 && `, up to ${U.spanText(opts.maxSpanHz)} at once`}.
        </p>
      )}
      <div className="rot-row">
        <button className="btn primary" disabled={busy || calV === null} title="Saved for everyone on this server, and applied at once if it’s open" onClick={() => void run(() => usbctl.save(d.key, name.trim(), calV!, settings), 'Saved')}>
          {busy ? 'Saving…' : 'Save'}
        </button>
        {d.saved && (
          <button className="btn" disabled={busy} onClick={() => setForgetting(true)}>
            Forget…
          </button>
        )}
        <button className="btn" onClick={onDone}>
          Close
        </button>
        {done && (
          <span className="dim" role="status">
            {done}
          </span>
        )}
      </div>
      {forgetting && (
        <div className="kw-delete">
          <p>Forget {U.nameOf(d)}’s name, calibration and settings for everyone on this server? It’s still listed while it’s plugged in; receivers on it now stay.</p>
          <div className="rot-row">
            <button className="btn danger" disabled={busy} onClick={() => void run(() => usbctl.forget(d.key), 'Forgotten', true)}>
              Forget it
            </button>
            <button className="btn" onClick={() => setForgetting(false)}>
              Keep it
            </button>
          </div>
        </div>
      )}
      {err && <p className="warn-text">{err}</p>}
    </div>
  );
}

/** A device's controls, as its kind describes them: those shown now (some only while another has a value). */
export function Controls({ controls, values, onChange }: { controls: U.Control[]; values: U.Settings; onChange: (id: string, v: U.Scalar) => void }) {
  if (!controls.length) return null;
  return (
    <div className="usb-ctls">
      {U.shownControls(controls, values).map((c) => (
        <ControlRow key={c.id} c={c} v={U.valueOf(values, c)} onChange={(v) => onChange(c.id, v)} />
      ))}
    </div>
  );
}

function ControlRow({ c, v, onChange }: { c: U.Control; v: U.Scalar; onChange: (v: U.Scalar) => void }) {
  const title = c.help || undefined;
  if (c.kind === 'toggle')
    return (
      <label className="rot-row usb-ctl" title={title}>
        <input type="checkbox" checked={v === true} onChange={(e) => onChange(e.target.checked)} /> {c.label}
      </label>
    );
  if (c.kind === 'select') {
    const i = U.choiceIndex(c, v);
    return (
      <label className="rot-row usb-ctl" title={title}>
        {c.label}
        <select value={String(i)} onChange={(e) => onChange(c.choices[Number(e.target.value)]!.value)}>
          {i < 0 && (
            <option value="-1" disabled>
              {String(v)}
            </option>
          )}
          {c.choices.map((x, k) => (
            <option key={k} value={String(k)}>
              {x.label}
              {c.unit && typeof x.value === 'number' && !x.label.includes(c.unit) ? ` ${c.unit}` : ''}
            </option>
          ))}
        </select>
      </label>
    );
  }
  const n = typeof v === 'number' ? v : Number(v) || 0;
  return (
    <label className="rot-row usb-ctl" title={title}>
      {c.label}
      <input type="range" min={c.min} max={c.max} step={c.step} value={n} onChange={(e) => onChange(U.rangeValue(c, e.target.value))} />
      <span className="usb-val">
        {n}
        {c.unit && ` ${c.unit}`}
      </span>
    </label>
  );
}

/** Each kind's check: its steps (state, what it found, what to do) and its summary. */
export function Checks({ checks }: { checks: UsbCheck[] }) {
  return (
    <div className="usb-checks">
      {checks.map((c) => (
        <div key={c.kind} className="ub-card usb-check" role="status">
          <b>{U.kindName(c.kind)}</b>
          <ul>
            {c.steps.map((s, i) => (
              <li key={i} className={`usb-step s-${U.STEP_TEXT[s.state]}`}>
                <span className="usb-step-state">{U.STEP_TEXT[s.state]}</span> <span>{s.name}</span>
                {s.detail && <span className="dim">: {s.detail}</span>}
                {s.fix && s.state !== Step.OK && <div className="usb-fix">{s.fix}</div>}
              </li>
            ))}
          </ul>
          {c.summary && <p className="dim">{c.summary}</p>}
        </div>
      ))}
    </div>
  );
}

/** The receiver's source, beside its dial: which device, how it's doing (an overload, outside its window). */
export function UsbBadge({ r, update }: { r: ReceiverState; update?: (p: Partial<ReceiverParams>) => void }) {
  const st = r.usbRx!;
  const [now, setNow] = useState(Date.now());
  const [opts, setOpts] = useState(false);
  const box = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    const t = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(t);
  }, []);
  // (its details close on a click elsewhere, or Escape)
  useEffect(() => {
    if (!opts) return;
    const out = (e: PointerEvent) => !box.current?.contains(e.target as Node) && setOpts(false);
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && setOpts(false);
    window.addEventListener('pointerdown', out, true);
    window.addEventListener('keydown', esc);
    return () => {
      window.removeEventListener('pointerdown', out, true);
      window.removeEventListener('keydown', esc);
    };
  }, [opts]);
  return (
    <span ref={box} className={`ub-badge ub-${U.phaseClass(st)}`} role="status" aria-label={`USB SDR receiver ${st.label}`}>
      <button className="ub-name" title={U.badgeTitle(st, now)} onClick={() => setOpts(!opts)}>
        <SourceMark kind="usb" size={12} /> {st.label}
      </button>
      <span className="ub-state" title={U.outsideText(st) || U.phaseText(st, now)}>
        {U.phaseText(st, now)}
      </span>
      {st.overload && (
        <span className="kw-ovl" title="The device overloaded in the last second: less gain (its settings), or less antenna">
          OVL
        </span>
      )}
      {opts && <UsbDetails r={r} now={now} update={update} />}
    </span>
  );
}

/** The badge's details: the device, hear while transmitting, its window, gain, losses, who shares it, its settings. */
export function UsbDetails({ r, now, update }: { r: ReceiverState; now: number; update?: (p: Partial<ReceiverParams>) => void }) {
  const st = r.usbRx!;
  const devices = useStore((s) => s.usbDevices);
  const d = devices?.find((x) => x.key === st.key);
  const win = U.windowText(st);
  const outside = U.outsideText(st);
  const dropped = U.droppedText(st.dropped);
  const shared = U.sharedText(st.receivers);
  return (
    <span className="ub-opts">
      <span className="ub-opts-head">
        <b>
          <SourceMark kind="usb" size={12} /> USB SDR · {st.label}
        </b>
        <span className="dim ub-url">{d ? U.modelLine(d) : st.key}</span>
      </span>
      <span className="dim">{U.phaseText(st, now)}</span>
      {update && (
        <label title="Hear it while you transmit: your own signal as the device hears it. Off: muted while transmitting, as the radio’s receivers are.">
          <input type="checkbox" checked={!!r.params?.keepDuringTx} onChange={(e) => update({ keepDuringTx: e.target.checked })} /> Hear while transmitting
        </label>
      )}
      {outside && <span className="warn-text usb-outside">{outside}</span>}
      {win && <span className="dim">Window: {win}</span>}
      {st.phase === Phase.LIVE && <span className="dim">Gain: {U.gainText(st.gainDb)} ahead of its ADC</span>}
      {st.overload && <span className="warn-text">Overload in the last second</span>}
      {dropped && <span className="warn-text">{dropped}</span>}
      {shared && <span className="dim">{shared[0]!.toUpperCase() + shared.slice(1)}</span>}
      <button className="btn" onClick={openUsb}>
        Its settings…
      </button>
      <span className="dim kw-opts-note">Every receiver control works here: the device sends I/Q and this server runs the receiver.</span>
    </span>
  );
}
