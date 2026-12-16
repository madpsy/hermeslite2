// "Match my voice", under the TX equaliser: start a measurement, see it gather, and the correction in force (set
// by this page when the run it started finishes), with Clear and Match again. Nothing here starts on its own.
import { useEffect, useState } from 'react';
import { notify } from '../store';
import type { VoiceMatchState } from '../wire/gen/control_pb';
import { dbText, hzText, step, summary, VOICE_HZ, VOICE_MAX_DB, type Wait } from './vmatch';

export function VoiceMatch({
  vm,
  eq,
  hearing,
  blocked,
  onStart,
  onCancel,
  onApply,
  onClear,
}: {
  vm: VoiceMatchState | undefined;
  /** The correction in force (empty: none). */
  eq: number[];
  /** The chain is running on the mic (on the air or rehearsing): what's said is heard. */
  hearing: boolean;
  /** Why a measurement can't start now. */
  blocked?: string;
  onStart: () => void;
  onCancel: () => void;
  onApply: (gains: number[]) => void;
  onClear: () => void;
}) {
  const [wait, setWait] = useState<Wait | null>(null);
  useEffect(() => {
    const r = step(wait, vm, performance.now());
    if (r.apply) {
      onApply(r.apply);
      notify(`Voice matched: ${summary(r.apply)}`);
    }
    if (r.wait !== wait) setWait(r.wait);
  });
  const start = () => {
    if (blocked) return notify(blocked);
    setWait({ from: vm?.done ?? 0, seen: false, at: performance.now() });
    onStart();
  };
  const listening = !!vm?.running || (wait !== null && !wait.seen);
  const has = eq.length === VOICE_HZ.length;
  const need = vm?.needS || 20;
  const how = `Talk normally for a while, on the air or with Rehearse on, until it has ${need} s of speech (pauses don’t count). It then sets an EQ ahead of the profile’s that brings your voice and microphone to standard speech, so the profiles sound as they’re meant to. It stays until you clear it or match again, whatever the profile.`;
  return (
    <div className="vmatch">
      <div className="vmatch-row">
        <span className="vmatch-name">Voice match</span>
        {listening ? (
          <>
            <span className="vmatch-read" role="status">
              Listening: {Math.floor(vm?.speechS ?? 0)} of {need} s of speech
            </span>
            <span className="vmatch-prog" aria-hidden>
              <span style={{ width: `${Math.min(100, (100 * (vm?.speechS ?? 0)) / need)}%` }} />
            </span>
            {!hearing && <span className="txa-hint">talk on the air, or turn Rehearse on</span>}
            <button
              className="btn"
              onClick={() => {
                setWait(null);
                onCancel();
              }}
            >
              Cancel
            </button>
          </>
        ) : (
          <>
            <span className={has ? 'vmatch-read' : 'txa-hint'}>{has ? summary(eq) : 'off'}</span>
            <button className={`btn ${blocked ? 'blocked' : ''}`} aria-disabled={!!blocked || undefined} title={blocked ?? how} onClick={start}>
              {has ? 'Match again…' : 'Match my voice…'}
            </button>
            {has && (
              <button className="btn" title="Remove the correction: the microphone as it is" onClick={onClear}>
                Clear
              </button>
            )}
          </>
        )}
      </div>
      {has && !listening && (
        <div className="vmatch-bars" role="img" aria-label={`The correction: ${eq.map((g, i) => `${dbText(g)} at ${hzText(VOICE_HZ[i]!)}`).join(', ')}`}>
          {eq.map((g, i) => {
            const h = (50 * Math.min(VOICE_MAX_DB, Math.abs(g))) / VOICE_MAX_DB;
            return (
              <span key={i} className="vmatch-bar" title={`${hzText(VOICE_HZ[i]!)}: ${dbText(g)}`}>
                <span className="vmatch-col">
                  <span className={g >= 0 ? 'up' : 'down'} style={g >= 0 ? { bottom: '50%', height: `${h}%` } : { top: '50%', height: `${h}%` }} />
                </span>
                <span className="vmatch-hz">{VOICE_HZ[i]! >= 1000 ? `${VOICE_HZ[i]! / 1000}k` : VOICE_HZ[i]}</span>
              </span>
            );
          })}
        </div>
      )}
    </div>
  );
}
