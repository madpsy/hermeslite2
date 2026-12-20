import { useEffect, useRef, useState } from 'react';
import { create } from '@bufbuild/protobuf';
import { useStore } from '../store';
import { AgcState, GainMode, RxGainSetSchema, type RxGainState } from '../wire/gen/control_pb';
import type { Store } from '../store';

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

/** The radio the bar's RF gain is for: the selected receiver's when it runs on another HL2 held beside this
 * session's radio (and that radio's gain has come), else this session's own (0). */
export function gainRadioOf(s: Pick<Store, 'selectedRx' | 'receivers' | 'rxGains' | 'bound'>): number {
  const r = s.selectedRx !== null ? s.receivers[s.selectedRx] : undefined;
  const id = r?.radioRx?.radioId ?? 0;
  return id && id !== s.bound && s.rxGains[id] ? id : 0;
}

/** A radio's RF gain as last sent: this session's own (0, or its id), or one held beside it. */
export function gainOf(s: Pick<Store, 'rxGain' | 'rxGains' | 'bound'>, radioId: number): RxGainState | null {
  return !radioId || radioId === s.bound ? s.rxGain : (s.rxGains[radioId] ?? null);
}

/** What the control is called: "RF gain" for this session's own radio, else with the radio's name. */
export function gainName(own: boolean, g: RxGainState | null, radioId: number): string {
  return own ? 'RF gain' : `RF gain · ${g?.radioName || `radio ${radioId}`}`;
}

/** The message setting a radio's RF gain: this session's own (0, or its id: sent as 0) or one held beside it. */
export function gainSet(radioId: number, bound: number | null, mode: GainMode, gainDb?: number) {
  const target = !radioId || radioId === bound ? 0 : radioId;
  return { case: 'rxGainSet' as const, value: create(RxGainSetSchema, gainDb === undefined ? { mode, radioId: target } : { mode, gainDb, radioId: target }) };
}

/** A radio's RF gain: AGC or Manual and the gain. `radioId`: this session's own (0) or an HL2 held beside it (a
 * receiver's, diversity's partner); `label`: what it's called here (the bar says the radio when it isn't its own). */
export function GainControl({ radioId = 0, label }: { radioId?: number; label?: string }) {
  const g = useStore((x) => gainOf(x, radioId));
  const own = useStore((x) => !radioId || radioId === x.bound);
  const send = useStore((x) => x.send);
  const bound = useStore((x) => x.bound);
  const [drag, setDrag] = useState<number | null>(null);
  const agc = g?.mode === GainMode.AGC;
  const value = drag ?? g?.gainDb ?? 0;
  const set = (mode: GainMode, gainDb?: number) => send(gainSet(radioId, bound, mode, gainDb));
  const name = label ?? gainName(own, g, radioId);
  return (
    <div
      className={`gain ${own ? '' : 'gain-other'}`}
      role="group"
      aria-label={name}
      title={`${own ? 'RF gain: the radio' : `RF gain of ${g?.radioName || 'the radio'} (the selected receiver's): its`}'s LNA, ahead of the ADC (one for all its receivers). AGC keeps the ADC out of overload; Manual holds it where you set it (kept for that radio)`}
    >
      <span className="st-l">{name}</span>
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
