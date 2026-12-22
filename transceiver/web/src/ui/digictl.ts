// The Digital view's state (a phone's: ui/Digital.tsx): the receiver whose decoder it shows, and whether the modes are
// being chosen from instead. What's running is the store's `decoders`.

import { create } from 'zustand';
import * as D from '../engine/decoders/spec';
import { DIGITAL } from '../engine/phone';
import { setPhonePanel, useDock } from './Dock';
import { current } from '../engine/digi';
import { useStore } from '../store';

export const useDigi = create<{ rx: number | null; pick: boolean }>(() => ({ rx: null, pick: false }));

/** The view, on receiver `rx`'s decoder. */
export function showDigital(rx: number): void {
  useDigi.setState({ rx, pick: false });
  setPhonePanel(DIGITAL);
}

/** The receiver whose decoder a window's id names ("d3"), if it's one. */
export function decoderOf(id: unknown): number | null {
  const m = typeof id === 'string' ? /^d(\d+)$/.exec(id) : null;
  return m ? Number(m[1]) : null;
}

/** Its tab's name while something decodes ("FT8", "FT8 +1"); '' with nothing running. */
export function tabOf(decoders: Record<number, D.DecoderSpec>): string {
  const all = Object.values(decoders);
  return all.length ? `${D.label(all[0]!)}${all.length > 1 ? ` +${all.length - 1}` : ''}` : '';
}

/** The receiver whose decoder the view shows now; null with the view shut (or the modes being chosen from). */
export function useShown(): number | null {
  const open = useDock((s) => s.phone === DIGITAL);
  const { rx, pick } = useDigi();
  const sel = useStore((s) => s.selectedRx);
  const decoders = useStore((s) => s.decoders);
  return open && !pick ? current(Object.keys(decoders).map(Number), rx, sel) : null;
}
