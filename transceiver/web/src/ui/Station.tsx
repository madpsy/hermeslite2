import { useEffect, useRef, useState } from 'react';
import { useStore } from '../store';
import { callProblem, cleanCall, cleanLocator, saveStation, useStation } from '../engine/station';

/** The station (call and locator) in the top bar beside the radio: part of the session, used by everything that
 *  needs them (CW memories, spots, the decoders' transmitting). A click edits them. */
export function StationChip() {
  const st = useStation();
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
  const locOk = cleanLocator(loc) !== '';
  const problem = call ? callProblem(call) : null;
  const ok = call.length >= 3 && locOk;
  const save = () => {
    if (!ok) return;
    saveStation({ call, locator: cleanLocator(loc) });
    onDone();
  };
  return (
    <form
      className={`station-edit ${required ? 'required' : ''}`}
      role="dialog"
      aria-label="Station"
      onSubmit={(e) => {
        e.preventDefault();
        save();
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
