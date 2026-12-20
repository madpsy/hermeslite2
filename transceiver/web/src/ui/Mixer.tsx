import { useStore } from '../store';
import * as mixer from '../engine/mixer';
import * as V from '../engine/vfos';
import { MODES } from './Receiver';
import { SourceLogo } from './SourceLogo';

/** The receivers' mix: a strip each (its letter, frequency and mode; level, pan, mute, solo). */
export function Mixer() {
  const receivers = useStore((s) => s.receivers);
  const mix = useStore((s) => s.mix);
  const sel = useStore((s) => s.selectedRx);
  const set = useStore((s) => s.set);
  const hear = useStore((s) => s.hear);
  const track = useStore((s) => s.track);
  const list = Object.values(receivers);
  if (list.length < 2) return null;
  const ids = list.map((r) => r.receiverId);
  const o = V.order(ids);
  const pair: [number, number][] = [];
  if (track) pair.push([track.a, track.b]);
  if (o.length > 1 && V.isStereo(mix, o[0]!, o[1]!)) pair.push([o[0]!, o[1]!]);
  const only = hear === 'sel' ? mixer.heardOnly(ids, sel, pair) : null;
  const soloing = !only && list.some((r) => mixer.strip(mix, r.receiverId).solo);
  const put = (id: number, p: Partial<mixer.Strip>) => set({ mix: { ...mixer.prune(mix, list.map((r) => r.receiverId)), [id]: { ...mixer.strip(mix, id), ...p } } });
  return (
    <div className="mixer" role="group" aria-label="Receiver mix">
      <div className="mix-hear">
        <span className="mix-hear-l">Hear</span>
        <span className="seg" role="radiogroup" aria-label="What's heard">
          <button
            className={`btn ${hear === 'sel' ? 'on' : ''}`}
            role="radio"
            aria-checked={hear === 'sel'}
            title="Only the selected receiver (with its dual-watch or stereo partner): selecting another switches what you hear"
            onClick={() => set({ hear: 'sel' })}
          >
            Selected
          </button>
          <button
            className={`btn ${hear === 'all' ? 'on' : ''}`}
            role="radio"
            aria-checked={hear === 'all'}
            title="Every receiver at once, as mixed below (mute and solo pick)"
            onClick={() => set({ hear: 'all' })}
          >
            All
          </button>
        </span>
      </div>
      {list.map((r, i) => {
        const s = mixer.strip(mix, r.receiverId);
        const f = Number(r.params?.freqMhz ?? 0n) / 1e6;
        const mode = MODES.find(([m]) => m === r.params?.mode)?.[1] ?? '';
        const quiet = s.mute || (only ? !only.includes(r.receiverId) : soloing && !s.solo);
        const letter = String.fromCharCode(65 + i);
        return (
          <div key={r.receiverId} className={`mix ${r.receiverId === sel ? 'sel' : ''} ${quiet ? 'quiet' : ''}`}>
            <button
              className="mix-id"
              aria-current={r.receiverId === sel ? 'true' : undefined}
              onClick={() => set({ selectedRx: r.receiverId })}
              title={r.receiverId === sel ? `${letter}: the active receiver (the dial, mode and DSP controls are its)` : `Make ${letter} the active receiver`}
            >
              <b>{letter}</b> <SourceLogo rx={r.receiverId} /> {f.toFixed(3)} {mode}
            </button>
            <input
              type="range"
              min={0}
              max={1.5}
              step={0.01}
              value={s.level}
              aria-label={`${letter} level`}
              title={`Level ${Math.round(s.level * 100)}%`}
              onChange={(e) => put(r.receiverId, { level: Number(e.target.value) })}
              onDoubleClick={() => put(r.receiverId, { level: 1 })}
            />
            <input
              type="range"
              className="mix-pan"
              min={-1}
              max={1}
              step={0.05}
              value={s.pan}
              aria-label={`${letter} pan`}
              title={`Pan ${s.pan === 0 ? 'centre' : s.pan < 0 ? `L ${Math.round(-s.pan * 100)}` : `R ${Math.round(s.pan * 100)}`} (double-click: centre)`}
              onChange={(e) => put(r.receiverId, { pan: Number(e.target.value) })}
              onDoubleClick={() => put(r.receiverId, { pan: 0 })}
            />
            <button
              className="btn mix-pv"
              aria-label={`${letter}: heard ${s.pan === 0 ? 'in the centre' : s.pan < 0 ? 'left' : 'right'}; change`}
              title="One tap: left, centre, right in turn (the slider for anything between)"
              onClick={() => put(r.receiverId, { pan: s.pan <= -0.99 ? 0 : s.pan >= 0.99 ? -1 : s.pan === 0 ? 1 : 0 })}
            >
              {s.pan === 0 ? 'C' : s.pan < 0 ? `L${Math.round(-s.pan * 100)}` : `R${Math.round(s.pan * 100)}`}
            </button>
            <button className={`btn mix-m ${s.mute ? 'on' : ''}`} aria-pressed={s.mute} aria-label={`Mute ${letter}`} onClick={() => put(r.receiverId, { mute: !s.mute })}>
              M
            </button>
            <button
              className={`btn mix-s ${s.solo ? 'on' : ''}`}
              aria-pressed={s.solo}
              aria-label={`Solo ${letter}`}
              disabled={!!only}
              title={only ? 'Solo applies when hearing All' : undefined}
              onClick={() => put(r.receiverId, { solo: !s.solo })}
            >
              S
            </button>
          </div>
        );
      })}
    </div>
  );
}
