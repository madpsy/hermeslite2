import { useEffect, useRef, useState } from 'react';
import { create } from '@bufbuild/protobuf';
import { useStore } from '../store';
import { AgcState, GainMode, RxGainSetSchema } from '../wire/gen/control_pb';

const STATE: Record<number, string> = {
  [AgcState.RAISING]: 'raising',
  [AgcState.HOLDING]: 'holding',
  [AgcState.CLIPPING]: 'clipping',
  [AgcState.CEILING]: 'ceiling',
  [AgcState.PRE_EMPT]: 'pre-empt',
  [AgcState.TX_FROZEN]: 'frozen (TX)',
};

/** ADC overload: lit for 1.5 s after any clipped sample, so a single clip is never missed between updates. */
export function OverloadLamp() {
  const s = useStore((x) => x.status);
  const [lit, setLit] = useState(false);
  const timer = useRef<number | null>(null);
  useEffect(() => {
    if ((s?.adcClips ?? 0) > 0) {
      setLit(true);
      if (timer.current !== null) clearTimeout(timer.current);
      timer.current = window.setTimeout(() => setLit(false), 1500);
    }
  }, [s]);
  return (
    <span className={`lamp ${lit ? 'lit' : ''}`} title={`ADC overload: clipped samples in the last second${lit && s?.adcClips ? ` (${s.adcClips})` : ''}`} role="status">
      OVL
    </span>
  );
}

export function GainControl() {
  const g = useStore((x) => x.rxGain);
  const send = useStore((x) => x.send);
  const [drag, setDrag] = useState<number | null>(null);
  const agc = g?.mode === GainMode.AGC;
  const value = drag ?? g?.gainDb ?? 0;
  const set = (mode: GainMode, gainDb?: number) =>
    send({ case: 'rxGainSet', value: create(RxGainSetSchema, gainDb === undefined ? { mode } : { mode, gainDb }) });
  return (
    <div className="gain" role="group" aria-label="RF gain" title="RF gain: the radio's LNA, ahead of the ADC (one for all receivers). AGC keeps the ADC out of overload; Manual holds it where you set it">
      <span className="st-l">RF gain</span>
      <span className="seg" role="radiogroup">
        <button role="radio" aria-checked={agc} disabled={!g} className={agc ? 'on' : ''} onClick={() => set(GainMode.AGC)}>
          AGC
        </button>
        <button
          role="radio"
          aria-checked={!!g && !agc}
          disabled={!g}
          className={g && !agc ? 'on' : ''}
          onClick={() => set(GainMode.MANUAL)}
        >
          Manual
        </button>
      </span>
      <input
        type="range"
        min={-12}
        max={48}
        step={1}
        value={value}
        disabled={!g}
        aria-label="RF gain, dB"
        aria-valuetext={`${value} dB`}
        onChange={(e) => setDrag(Number(e.target.value))}
        onPointerUp={() => {
          if (drag !== null) set(GainMode.MANUAL, drag);
          setDrag(null);
        }}
        onKeyUp={() => {
          if (drag !== null) set(GainMode.MANUAL, drag);
          setDrag(null);
        }}
      />
      <span className="st-v gain-v">{g ? `${value > 0 ? '+' : ''}${value.toFixed(0)} dB` : '---'}</span>
      {/* (its room kept, whatever it says and in Manual too: what follows in the bar stays put) */}
      <span className="st-l agc-st" title={(agc && g?.reason) || undefined}>
        {agc && g ? STATE[g.agcState] ?? '' : ''}
        {agc && g && g.agcState === AgcState.CEILING && Number.isFinite(g.ceilingDb) ? ` ≤ ${g.ceilingDb.toFixed(0)}` : ''}
      </span>
    </div>
  );
}
