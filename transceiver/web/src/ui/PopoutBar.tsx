// A receiver window's own controls, in one compact bar: its letter (the active receiver's lit; a click makes it the
// active one), TX when the transmitter is on it, its S-meter and dial, mode, filter, AGC, NR, its level and mute in
// the mix, and Dock. Everything else is in the main window, for the active receiver, as always.

import { create } from '@bufbuild/protobuf';
import { useStore } from '../store';
import { DecodeButton } from './DecodeButton';
import * as mixer from '../engine/mixer';
import * as V from '../engine/vfos';
import * as vfo from '../engine/vfo';
import * as C from '../engine/rxcaps';
import { AGCS, FrequencyDisplay, MODES, SMeter, modeParams, passbandFor, widths } from './Receiver';
import { Mode, ReceiverParamsSchema, RxAgc, type ReceiverParams } from '../wire/gen/control_pb';

export function PopoutBar({ rx, onDock }: { rx: number | null; onDock: () => void }) {
  const receivers = useStore((s) => s.receivers);
  const sel = useStore((s) => s.selectedRx);
  const txRx = useStore((s) => s.txRx);
  const signal = useStore((s) => s.signal);
  const snrs = useStore((s) => s.snr);
  const mix = useStore((s) => s.mix);
  const send = useStore((s) => s.send);
  const set = useStore((s) => s.set);
  const r = rx !== null ? receivers[rx] : undefined;
  const dockBtn = (
    <button className="btn popbar-dock" title="Back into the main window (closing this window does the same)" onClick={onDock}>
      Dock
    </button>
  );
  if (!r) {
    return (
      <div className="popbar">
        <span className="st-l">No receiver in this pane: click the spectrum in it to tune one</span>
        {dockBtn}
      </div>
    );
  }
  const ids = Object.keys(receivers).map(Number);
  const L = V.letter(ids, r.receiverId);
  const active = r.receiverId === sel;
  const tx = V.txReceiver(ids, sel, txRx) === r.receiverId;
  const update = (p: Partial<ReceiverParams>) => send({ case: 'receiverUpdate', value: { receiverId: r.receiverId, params: create(ReceiverParamsSchema, p) } } as never);
  const strip = mixer.strip(mix, r.receiverId);
  const putMix = (p: Partial<mixer.Strip>) => set({ mix: { ...mixer.prune(mix, ids), [r.receiverId]: { ...strip, ...p } } });
  const nr = r.params?.nr;
  return (
    <div className="popbar" role="group" aria-label={`Receiver ${L}`}>
      <button
        className={`popbar-id ${active ? 'on' : ''}`}
        aria-current={active ? 'true' : undefined}
        title={active ? `${L}: the active receiver (the main window's controls are its)` : `Make ${L} the active receiver`}
        onClick={() => set({ selectedRx: r.receiverId })}
      >
        {L}
      </button>
      {tx && (
        <span className="popbar-tx" title="The transmitter is on this receiver">
          TX
        </span>
      )}
      <SMeter db={signal[r.receiverId]} snr={snrs[r.receiverId]?.db} hz={vfo.rxHz(r.params)} />
      <RxTuning rx={r.receiverId} />
      <select
        aria-label="AGC"
        title="AGC"
        value={r.params?.agc?.speed ?? RxAgc.MEDIUM}
        onChange={(e) => update({ agc: { speed: Number(e.target.value) as RxAgc, gainDb: r.params?.agc?.gainDb } as never })}
      >
        {AGCS.map(([a, n]) => (
          <option key={a} value={a} disabled={!C.hasAgc(C.capsOf(r), a)}>
            AGC {n}
          </option>
        ))}
      </select>
      <button
        className={`btn ${nr?.enabled ? 'on' : ''}`}
        aria-pressed={!!nr?.enabled}
        title="Noise reduction"
        onClick={() => update({ nr: { enabled: !nr?.enabled, strength: nr?.strength ?? 1, model: nr?.model ?? 0 } as never })}
      >
        NR
      </button>
      <input
        type="range"
        className="popbar-level"
        min={0}
        max={1.5}
        step={0.01}
        value={strip.level}
        aria-label={`${L} level`}
        title={`${L}'s level in the mix: ${Math.round(strip.level * 100)}% (double-click: 100%)`}
        onChange={(e) => putMix({ level: Number(e.target.value) })}
        onDoubleClick={() => putMix({ level: 1 })}
      />
      <button className={`btn ${strip.mute ? 'on' : ''}`} aria-pressed={strip.mute} aria-label={`Mute ${L}`} title={`Mute ${L} (its audio still reaches decoders)`} onClick={() => putMix({ mute: !strip.mute })}>
        M
      </button>
      <DecodeButton rx={r.receiverId} />
      {dockBtn}
    </div>
  );
}

/** A receiver's dial (type, drag or wheel it, as in the main window), mode and filter: for windows of their own. */
export function RxTuning({ rx }: { rx: number }) {
  const r = useStore((s) => s.receivers[rx]);
  const send = useStore((s) => s.send);
  if (!r) return null;
  const update = (p: Partial<ReceiverParams>) => send({ case: 'receiverUpdate', value: { receiverId: rx, params: create(ReceiverParamsSchema, p) } } as never);
  const mode = (r.params?.mode ?? Mode.USB) as Mode;
  const width = (r.params?.highHz ?? 0) - (r.params?.lowHz ?? 0);
  // (a demodulator elsewhere: its modes and widths)
  const caps = C.capsOf(r);
  const ws = widths(mode, caps.maxWidthHz);
  return (
    <>
      <FrequencyDisplay id={rx} hz={Number(r.params?.freqMhz ?? 0n) / 1000} />
      <select aria-label="Mode" value={mode} onChange={(e) => update(modeParams(Number(e.target.value) as Mode, width, caps.maxWidthHz))}>
        {MODES.map(([m, n]) => (
          <option key={m} value={m} disabled={!C.hasMode(caps, m)}>
            {n}
          </option>
        ))}
      </select>
      <select
        aria-label="Filter"
        value={ws.includes(width) ? width : ''}
        onChange={(e) => {
          const [lowHz, highHz] = passbandFor(mode, Number(e.target.value));
          update({ lowHz, highHz });
        }}
      >
        {!ws.includes(width) && <option value="">{(width / 1000).toFixed(2)} k</option>}
        {ws.map((w) => (
          <option key={w} value={w}>
            {w >= 1000 ? `${w / 1000} k` : w}
          </option>
        ))}
      </select>
    </>
  );
}
