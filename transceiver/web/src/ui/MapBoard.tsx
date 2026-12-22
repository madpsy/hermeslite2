// The maps' boards (the figures over a map's corner: Heard, Hearing, Worked): shown or put away. On a phone, where one
// covers most of the map, they start put away, for all three at once, and the button stays in its corner.

import { useState } from 'react';
import * as P from '../engine/prefs';
import { available } from '../engine/windows';

type Board = 'heardBoard' | 'hearBoard' | 'workedBoard';

export function useBoard(which: Board): [boolean, (on: boolean) => void] {
  const phone = !available();
  const [on, setOn] = useState(() => (phone ? P.get('phoneBoard') : P.get(which)));
  return [on, (v) => (phone ? P.put('phoneBoard', v) : P.put(which, v), setOn(v))];
}

/** Shows the board; on a phone, puts it away too (elsewhere the board has its own ✕). */
export function BoardButton({ on, put }: { on: boolean; put: (on: boolean) => void }) {
  if (on && available()) return null;
  return (
    <button type="button" className={`btn hr-board-show ${on ? 'on' : ''}`} aria-expanded={on} title={on ? 'The map alone' : 'The figures over the map'} onClick={() => put(!on)}>
      Stats
    </button>
  );
}

export function BoardClose({ put }: { put: (on: boolean) => void }) {
  return (
    <button type="button" className="hr-tool hr-x" aria-label="Hide the figures" title="Hide the figures (the map alone)" onClick={() => put(false)}>
      ✕
    </button>
  );
}
