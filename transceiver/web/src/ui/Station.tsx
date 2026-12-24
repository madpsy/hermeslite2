import { useEffect, useRef, useState } from 'react';
import { useStore } from '../store';
import { callProblem, cleanCall, cleanLocator, keptStation, movedTo, saveStation, useStation } from '../engine/station';
import * as reporting from '../engine/reporting';
import { kv } from '../engine/kv';
import { UDP_DEFAULT, loadUdp, sameUdp, saveUdp, udpLine, type UdpConfig, type UdpStatus } from '../engine/wsjtxudp';
import { ReportingFields, UdpFields } from './SessionFields';

/** The station (call and locator) in the top bar beside the radio: part of the session, used by everything that
 *  needs them (CW memories, spots, the decoders' transmitting). A click edits them. */
export function StationChip() {
  const st = useStation();
  // (the radio's antenna, where there's room)
  const antenna = useStore((s) => s.radios.find((r) => r.radioId === s.bound)?.antenna ?? '');
  const open = useStore((s) => s.stationOpen);
  const set = useStore((s) => s.set);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const close = (e: PointerEvent) => !ref.current?.contains(e.target as Node) && set({ stationOpen: false });
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && set({ stationOpen: false });
    document.addEventListener('pointerdown', close);
    document.addEventListener('keydown', esc);
    return () => {
      document.removeEventListener('pointerdown', close);
      document.removeEventListener('keydown', esc);
    };
  }, [open, set]);
  return (
    <div className="station" ref={ref}>
      <button
        className={`radio-chip ${st.call ? '' : 'unset'}`}
        aria-haspopup="dialog"
        aria-expanded={open}
        title="This session's station: your callsign and locator (click to change)"
        onClick={() => set({ stationOpen: !open })}
      >
        {st.call ? (
          <>
            <span className="top-name">{st.call}</span>
            {st.locator && <span className="top-meta top-loc">{st.locator}</span>}
            {antenna && (
              <span className="top-meta top-ant" title={`The radio's antenna: ${antenna}`}>
                {antenna}
              </span>
            )}
          </>
        ) : (
          'Set your call'
        )}
      </button>
      {open && <StationEditor onDone={() => set({ stationOpen: false })} />}
    </div>
  );
}

/** The editor: call and locator, checked as typed, kept on Save; both are required. `required`: no Cancel (a session
 *  without them can't be used until they're set). */
export function StationEditor({ onDone, required = false }: { onDone: () => void; required?: boolean }) {
  const st = useStation();
  const [call, setCall] = useState(() => keptStation().call);
  const [loc, setLoc] = useState(() => keptStation().locator);
  const rep = reporting.useSettings();
  const [psk, setPsk] = useState(rep.psk);
  const [wsprnet, setWsprnet] = useState(rep.wsprnet);
  const [freedv, setFreedv] = useState(rep.freedv);
  const locOk = cleanLocator(loc) !== '';
  const problem = call ? callProblem(call) : null;
  // (WSJT-X UDP: the server's setting, read as the editor opens)
  const [udpWas, setUdpWas] = useState<UdpConfig | null>(null);
  const [udp, setUdp] = useState<UdpConfig>(UDP_DEFAULT);
  const [udpStatus, setUdpStatus] = useState<UdpStatus | null>(null);
  const [udpError, setUdpError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  useEffect(() => {
    const id = kv.session?.id;
    if (!id) return;
    let live = true;
    loadUdp(id)
      .then((r) => {
        if (!live) return;
        setUdpWas(r.config);
        setUdp(r.config);
        setUdpStatus(r.status);
      })
      .catch(() => {});
    // (which programs talk to it: kept up while this is open)
    const t = window.setInterval(() => void loadUdp(id).then((r) => live && setUdpStatus(r.status), () => {}), 3000);
    return () => {
      live = false;
      window.clearInterval(t);
    };
  }, []);
  const ok = call.length >= 3 && locOk && !saving;
  const save = async () => {
    if (!ok) return;
    const id = kv.session?.id;
    if (id && udpWas && !sameUdp(udp, udpWas)) {
      setSaving(true);
      try {
        await saveUdp(id, udp);
      } catch (e) {
        setUdpError((e as Error).message);
        setSaving(false);
        return;
      }
      setSaving(false);
    }
    saveStation({ call, locator: cleanLocator(loc) });
    if (psk !== rep.psk || wsprnet !== rep.wsprnet || freedv !== rep.freedv) reporting.saveSettings({ psk, wsprnet, freedv });
    onDone();
  };
  return (
    <form
      className={`station-edit ${required ? 'required' : ''}`}
      role="dialog"
      aria-label="Station"
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <label>
        <span className="st-l">Callsign</span>
        <input autoFocus value={call} spellCheck={false} autoCapitalize="characters" aria-label="Callsign" onChange={(e) => setCall(cleanCall(e.target.value))} />
      </label>
      <label>
        <span className="st-l">Locator</span>
        <input value={loc} spellCheck={false} aria-label="Locator" placeholder="IO91wm" className={locOk || loc === '' ? '' : 'bad'} onChange={(e) => setLoc(e.target.value.trim().slice(0, 8))} />
      </label>
      {problem && <div className="st-l warn-text">{problem}: FT8, FT4 and FT2 may not be able to send it in full</div>}
      {movedTo() && <div className="st-l">Now {movedTo()}, given by the program on WSJT-X UDP: this one again when it stops, or when you change it</div>}
      {!locOk && loc !== '' && <div className="st-l warn-text">A locator is 4, 6 or 8 characters: IO91, IO91wm</div>}
      <ReportingFields psk={psk} wsprnet={wsprnet} freedv={freedv} onPsk={setPsk} onWsprnet={setWsprnet} onFreedv={setFreedv} />
      {udpWas && (
        <UdpFields
          v={udp}
          onChange={(v) => {
            setUdp(v);
            setUdpError(null);
          }}
        />
      )}
      {udpError && <div className="st-l warn-text">{udpError}</div>}
      {udpWas?.on && udpStatus && (
        <div className="st-l station-udp-line" role="status">
          {udpLine(udpWas, udpStatus, Date.now())}
        </div>
      )}
      {!required && <ReportingStatus />}
      <div className="st-l">Kept with this session: every page on it is this station. The decoders send them, CW memories and the DX cluster use the call.</div>
      <div className="station-btns">
        <button type="submit" className="on" disabled={!ok}>
          Save
        </button>
        {!required && (
          <button type="button" onClick={onDone}>
            Cancel
          </button>
        )}
      </div>
    </form>
  );
}

interface Status {
  psk: { sent: number; send_errors: number; last_error: string } | null;
  wsprnet: { uploads: number; offered: number; added: number; waiting: number; last_reply: string; last_error: string };
}

/** How the session's reporting is going (the server's counts since it started), read as the editor opens. */
function ReportingStatus() {
  const [st, setSt] = useState<Status | null>(null);
  useEffect(() => {
    const id = kv.session?.id;
    if (!id) return;
    let live = true;
    fetch(`/api/sessions/${encodeURIComponent(id)}/reporting`, { cache: 'no-store' })
      .then((r) => (r.ok ? (r.json() as Promise<Status>) : null))
      .then((j) => live && setSt(j))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, []);
  if (!st) return null;
  const p = st.psk;
  const w = st.wsprnet;
  const psk = p ? `${p.sent} spot${p.sent === 1 ? '' : 's'} sent${p.last_error ? ` (${p.last_error})` : ''}` : 'none yet';
  const wn = w.uploads
    ? `${w.added} of ${w.offered} added${w.waiting ? `, ${w.waiting} waiting` : ''}${w.last_error ? ` (${w.last_error})` : ''}`
    : w.waiting
      ? `${w.waiting} waiting${w.last_error ? ` (${w.last_error})` : ''}`
      : 'none yet';
  return (
    <div className="st-l station-report-status" title={w.last_reply ? `WSPRnet said: ${w.last_reply}` : undefined}>
      PSK Reporter: {psk} · WSPRnet: {wn}
    </div>
  );
}

/** A session without a call and locator: asked for before anything else (they're part of the session). */
export function StationRequired() {
  const st = useStation();
  if (st.call && st.locator) return null;
  return (
    <div className="picker-wrap station-required">
      <div className="station-req-card">
        <h2>Your station</h2>
        <p className="st-l">This session has no callsign or locator yet. Every session is a station: set them to carry on (they can be changed later from the top bar).</p>
        <StationEditor required onDone={() => {}} />
      </div>
    </div>
  );
}
