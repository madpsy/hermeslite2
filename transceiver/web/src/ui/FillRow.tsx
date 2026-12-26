// The log's entry filled in from what CW, RTTY or PSK reads (engine/autofill.ts): on or off, which side of the QSO
// we're on, and the calls heard, each a click to work it instead.

import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import * as A from '../engine/autofill';
import * as M from '../engine/cwmem';
import * as P from '../engine/prefs';
import * as vfo from '../engine/vfo';
import { useStore } from '../store';

const none = () => () => {};
const noCalls: A.Seen[] = [];

export const dialNow = (rx: number) => () => vfo.rxHz(useStore.getState().receivers[rx]?.params);

/** A setting this and the log window both show, followed. */
export function useLogPref<K extends 'logFill' | 'logSide' | 'logEsm'>(k: K): [ReturnType<typeof P.get<K>>, (v: ReturnType<typeof P.get<K>>) => void] {
  const v = useSyncExternalStore(A.onPrefs, () => P.get(k), () => P.get(k));
  return [
    v,
    (x) => {
      P.put(k, x as never);
      A.prefsChanged();
    },
  ];
}

export function SideSwitch() {
  const [side, setSide] = useLogPref('logSide');
  return (
    <div className="seg" role="radiogroup" aria-label="Which side">
      {(
        [
          ['run', 'Calling CQ', 'You call CQ, others answer: their call and exchange are looked for. Enter (ESM) sends CQ, the exchange, TU'],
          ['answer', 'Answering', 'You answer others’ CQs: the call of who calls CQ is looked for, then their exchange to you. Enter (ESM) sends your call, then your exchange'],
        ] as const
      ).map(([k, label, title]) => (
        <button key={k} type="button" role="radio" aria-checked={side === k} className={`btn ${side === k ? 'on' : ''}`} title={title} onClick={() => setSide(k)}>
          {label}
        </button>
      ))}
    </div>
  );
}

export function FillRow({ inst, book, hz, sameHz, keyed, can }: { inst: A.Source | undefined; book: M.Book; /** Where it listens: the dial and the place in the audio. */ hz: () => number; sameHz: number; keyed: () => boolean; can: boolean }) {
  const at = useRef({ book, hz, keyed, can });
  at.current = { book, hz, keyed, can };
  const [fill, setFill] = useLogPref('logFill');
  const [side] = useLogPref('logSide');
  const [auto, setAuto] = useState<A.AutoFill | null>(null);
  useEffect(() => {
    if (!inst) return;
    const a = new A.AutoFill(inst, A.pageEnv({ book: () => at.current.book, hz: () => at.current.hz(), sameHz, keyed: () => at.current.keyed(), can: () => at.current.can }));
    setAuto(a);
    return () => {
      a.close();
      setAuto(null);
    };
  }, [inst, sameHz]);
  useEffect(() => auto?.sideChanged(), [auto, side]);
  const seen = useSyncExternalStore(auto?.subscribe ?? none, auto?.get ?? (() => noCalls), auto?.get ?? (() => noCalls));
  const call = useSyncExternalStore(M.subscribeCall, () => M.getCall(book), () => M.getCall(book));
  return (
    <div className="txrow fillrow" role="group" aria-label="Fill in the log">
      <label className="dec-check" title="Their call, report and exchange go into the log’s entry as they’re read. What you type stays; nothing is sent or logged by itself">
        <input type="checkbox" checked={fill} onChange={(e) => setFill(e.target.checked)} />
        Fill in the log
      </label>
      <SideSwitch />
      <span className="fillrow-calls" role="status">
        {seen.length === 0
          ? fill && (side === 'run' ? 'Listening for who answers' : 'Listening for a CQ')
          : seen.map((s) => (
              <button
                key={s.call}
                type="button"
                className={`btn ${s.call === call ? 'on' : ''} ${s.solid ? '' : 'doubt'}`}
                title={`${side === 'run' ? 'Answering' : 'Calling CQ'}: work ${s.call}${s.listed ? ' (in your logs or the Super Check Partial list)' : s.solid ? '' : ' (not read well: check it)'}`}
                onClick={() => auto?.pick(s.call)}
              >
                {s.call}
                {s.solid ? '' : '?'}
              </button>
            ))}
      </span>
    </div>
  );
}
