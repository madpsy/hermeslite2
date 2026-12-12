import { useEffect, useRef, useState } from 'react';
import { useStore } from '../store';
import { callProblem, cleanCall, cleanLocator, saveStation, useStation } from '../engine/station';
import * as reporting from '../engine/reporting';
import { kv } from '../engine/kv';
import { UDP_DEFAULT, loadUdp, sameUdp, saveUdp, type UdpConfig, type UdpStatus } from '../engine/wsjtxudp';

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
            {st.locator && <span className="top-meta">{st.locator}</span>}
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
  const [call, setCall] = useState(st.call);
  const [loc, setLoc] = useState(st.locator);
  const rep = reporting.useSettings();
  const [psk, setPsk] = useState(rep.psk);
  const [wsprnet, setWsprnet] = useState(rep.wsprnet);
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
    return () => {
      live = false;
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
    if (psk !== rep.psk || wsprnet !== rep.wsprnet) reporting.saveSettings({ psk, wsprnet });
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
      {problem && <div className="st-l warn-text">{problem}: FT8 and FT4 may not be able to send it in full</div>}
      {!locOk && loc !== '' && <div className="st-l warn-text">A locator is 4, 6 or 8 characters: IO91, IO91wm</div>}
      <ReportingFields psk={psk} wsprnet={wsprnet} onPsk={setPsk} onWsprnet={setWsprnet} />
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
      {!required && <ReportingStatus udp={udpWas?.on ? udpStatus : null} />}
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

/** Whether the session's decoders' spots are reported (by the server, as this station: never its own calls). */
export function ReportingFields({ psk, wsprnet, onPsk, onWsprnet }: { psk: boolean; wsprnet: boolean; onPsk: (v: boolean) => void; onWsprnet: (v: boolean) => void }) {
  return (
    <div className="station-report" role="group" aria-label="Spot reporting">
      <span className="st-l">Report</span>
      <label title="FT8, FT4 and WSPR stations heard, to PSK Reporter (as this station, with the radio's antenna)">
        <input type="checkbox" checked={psk} onChange={(e) => onPsk(e.target.checked)} /> PSK Reporter
      </label>
      <label title="WSPR stations heard, to WSPRnet (as this station)">
        <input type="checkbox" checked={wsprnet} onChange={(e) => onWsprnet(e.target.checked)} /> WSPRnet
      </label>
    </div>
  );
}

interface Status {
  psk: { sent: number; send_errors: number; last_error: string } | null;
  wsprnet: { uploads: number; offered: number; added: number; waiting: number; last_reply: string; last_error: string };
}

/** A session's WSJT-X UDP broadcasting: on or off (off as a session starts), where to, and its id ("": the server
 *  makes one from the session's name; each session's must be its own). */
export function UdpFields({ v, onChange }: { v: UdpConfig; onChange: (v: UdpConfig) => void }) {
  return (
    <div className="station-report station-udp" role="group" aria-label="UDP decodes">
      <span className="st-l">Send</span>
      <label title="Every decode (FT8, FT4, WSPR) as UDP messages to a program that takes them (GridTracker, JTAlert, a logger), sent by the server">
        <input type="checkbox" checked={v.on} onChange={(e) => onChange({ ...v, on: e.target.checked })} /> UDP decodes
      </label>
      <input
        className="udp-host"
        aria-label="UDP host"
        title="Where the program listens: an address (127.0.0.1 on this server's computer, a multicast group such as 239.255.0.1) or a computer's name"
        placeholder="127.0.0.1"
        spellCheck={false}
        disabled={!v.on}
        value={v.host}
        maxLength={253}
        onChange={(e) => onChange({ ...v, host: e.target.value.trim() })}
      />
      <input
        className="udp-port"
        aria-label="UDP port"
        title="Its port (2237: the one these programs listen on unless set otherwise)"
        type="number"
        min={1}
        max={65535}
        disabled={!v.on}
        value={v.port}
        onChange={(e) => {
          const n = Math.round(Number(e.target.value));
          if (n >= 1 && n <= 65535) onChange({ ...v, port: n });
        }}
      />
      <input
        className="udp-id"
        aria-label="UDP id"
        title="The name the program knows these decodes by: each session's its own (leave it empty and one is made from the session's name)"
        placeholder="id: made for you"
        spellCheck={false}
        disabled={!v.on}
        value={v.id}
        maxLength={40}
        onChange={(e) => onChange({ ...v, id: e.target.value })}
      />
    </div>
  );
}

/** How the session's reporting is going (the server's counts since it started), read as the editor opens. */
function ReportingStatus({ udp }: { udp: UdpStatus | null }) {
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
      {udp && ` · UDP: ${udp.sent} sent${udp.to ? ` to ${udp.to}` : ''}${udp.last_error ? ` (${udp.last_error})` : ''}`}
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
