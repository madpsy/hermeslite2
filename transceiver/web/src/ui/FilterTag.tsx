// The overview's filter tag (top right, before its buttons): the filter board's receive filters switched in now, the
// high-pass and the low-pass by its bands, as the server reports them; nothing on a radio without a filter board.

import * as oc from '../engine/oc';
import { useStore } from '../store';

const mhz = (hz: number) => (hz / 1e6).toFixed(3).replace(/\.?0+$/, '');

export function FilterTag() {
  const board = useStore((s) => s.radios.find((x) => x.radioId === s.bound)?.filterBoard ?? '');
  const code = useStore((s) => s.status?.rxOc ?? null);
  const lo = useStore((s) => s.status?.rxPassLoHz ?? 0);
  const hi = useStore((s) => s.status?.rxPassHiHz ?? 0);
  const f = code === null ? null : oc.filtersIn(board, code);
  if (!f) return null;
  const passes = hi > 0 && lo >= hi ? 'passes nothing (the high-pass is above the low-pass)' : `passes ${lo > 0 ? mhz(lo) : '0'}–${hi > 0 ? mhz(hi) : '38.4'} MHz`;
  return (
    <span className="filt-tag" title={`Receive filters switched in: ${oc.rxFilterText(board, code!)}, ${passes} (the RX filters panel changes them)`}>
      {f.hpf && <span className="on">HPF</span>}
      {f.lpf && <span className="on">LPF {f.lpf} m</span>}
      {!f.hpf && !f.lpf && <span>No filter</span>}
    </span>
  );
}
