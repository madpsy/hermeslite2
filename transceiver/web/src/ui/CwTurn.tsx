// The CW window's turn lamp: whose turn it is, as engine/cwturn.ts reads it from the decoder's copy, and the memory that
// fits marked on its button. It only shows: every send is still a key pressed.

import { useEffect, useState } from 'react';
import type { CwInstance } from '../engine/decoders/cw';
import * as M from '../engine/cwmem';
import * as K from '../engine/keys';
import * as T from '../engine/cwturn';
import { useStore } from '../store';

export interface Cue {
  i: number;
  how: 'now' | 'maybe';
}

/** The memory a turn marks, and how. */
export function cueFor(t: T.Turn, list: M.Memory[]): Cue | null {
  if (!('want' in t)) return null;
  const i = T.memoryFor(list, t.want);
  if (i < 0 || t.s === 'up') return null;
  return { i, how: t.s === 'unsure' || t.s === 'noreply' || t.s === 'probably' ? 'maybe' : 'now' };
}

/** Whose turn it is on a decoder, looked at four times a second while `on`. */
export function useTurn(inst: CwInstance | undefined, on: boolean, at: { me: string; their: string; split: boolean }): { turn: T.Turn; cue: Cue | null; key: string } {
  const [turn, setTurn] = useState<T.Turn>({ s: 'idle' });
  const [list, setList] = useState(() => M.load().list);
  useEffect(() => M.subscribe((key, m) => key === M.CW_BOOK.key && setList(m.list)), []);
  const { me, their, split } = at;
  useEffect(() => {
    if (!inst || !on) return;
    const look = () => {
      inst.over.setKeyed(useStore.getState().tx?.keyed ?? false);
      const t = inst.over.turn({ me, their, split });
      setTurn((was) => (JSON.stringify(was) === JSON.stringify(t) ? was : t));
    };
    look();
    const timer = setInterval(look, 250);
    return () => clearInterval(timer);
  }, [inst, on, me, their, split]);
  const cue = on ? cueFor(turn, list) : null;
  const k = cue ? list[cue.i]! : null;
  return { turn, cue, key: k ? [k.key && K.label(k.key), k.label].filter(Boolean).join(' ') : '' };
}

export function TurnLamp({ turn, lampKey }: { turn: T.Turn; lampKey: string }) {
  const w = T.say(turn, lampKey);
  return (
    <span className={`cwturn s-${turn.s}`} title={`${w.title}. Read from the decoder’s text, a second or two behind the air; it never sends`}>
      <span className="cwturn-mark" aria-hidden="true">
        {turn.s === 'waiting' ? <span className="cwturn-ring" style={{ '--left': turn.left } as React.CSSProperties} /> : w.mark}
      </span>
      {/* (said aloud only when it's worth it, not at every over's start) */}
      <span className="cwturn-text" aria-live={turn.s === 'yours' || turn.s === 'hold' || turn.s === 'probably' || turn.s === 'bye' ? 'polite' : 'off'}>
        {w.text}
      </span>
    </span>
  );
}
