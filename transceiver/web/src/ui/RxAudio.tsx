import { useMemo } from 'react';
import { Mode, NbFill, NbKind, RxAgc, type ReceiverParams } from '../wire/gen/control_pb';
import * as N from '../engine/notches';
import * as notch from './notchctl';
import * as vfo from '../engine/vfo';
import { Num } from './controls';
import { EqEditor } from './EqEditor';
import type { SpecSource } from './spectra';
import { fromWire, toWire } from './eqwire';
import { useStore } from '../store';
import { demodulatedElsewhere } from '../engine/panes';
import * as C from '../engine/rxcaps';

/** The AGC presets per speed, as the server's (dsp::demod::AudioAgc::set_speed): hang ms, recovery dB/s. */
export const AGC_PRESETS: Record<number, [number, number]> = {
  [RxAgc.FAST]: [200, 40],
  [RxAgc.MEDIUM]: [1000, 20],
  [RxAgc.SLOW]: [2000, 6],
};
const TARGET_DB = -15;
const MAX_GAIN_DB = 100;

/** A receiver's audio: its EQ, and the AGC's settings over the speed's preset (or the manual gain). */
/** The notches, listed: each switchable, its width, removable; add one on the carrier or at the passband's centre. */
function NotchList({ id, p, remote, caps }: { id: number; p: ReceiverParams | undefined; remote: boolean; caps: C.Caps }) {
  // (why it does nothing on a receiver demodulated elsewhere: it acts ahead of the demodulator, which is there)
  const notHere = C.notHere(caps);
  const s = N.fromWire(p?.notches);
  // (Offsets as heard: from the dial plus RIT.)
  const dial = vfo.rxHz(p);
  const carrier = useStore((x) => x.carrier[id]);
  const put = (x: Partial<N.NotchState>) => notch.sendNotches(id, { ...s, ...x });
  const lo = p?.lowHz ?? 0;
  const hi = p?.highHz ?? 0;
  return (
    <fieldset className="notchlist" disabled={remote} title={remote ? notHere : undefined}>
      <legend>
        <button className={`btn ${s.on ? 'on' : ''}`} aria-pressed={s.on} disabled={remote} onClick={() => put({ on: !s.on })} title={remote ? notHere : 'The manual notches, all together'}>
          Notches
        </button>{' '}
        <button className={`btn ${s.anf ? 'on' : ''}`} aria-pressed={s.anf} disabled={remote} onClick={() => put({ anf: !s.anf })} title={remote ? notHere : 'Automatic notch: steady heterodynes, found by itself (voice and AM)'}>
          ANF
        </button>
      </legend>
      {remote ? (
        <p className="dim">
          Not on {caps.on}: {caps.by} demodulates, and notches act ahead of that.
        </p>
      ) : (
        s.list.length === 0 && <p className="dim">None. In the passband on the spectrum, shift-click, or right-click (on a touch screen, hold a finger) and Notch here; or add one here.</p>
      )}
      {s.list.map((n, i) => (
        <div className="notchrow" key={i}>
          <label className="chk" title="This notch on or off">
            <input type="checkbox" checked={n.on} onChange={() => put({ list: N.toggle(s.list, i) })} />
            <span className="st-v">{N.describe(n, dial).split(' · ')[0]}</span>
          </label>
          <Num label="Width" value={n.width} min={N.WIDTH_MIN} max={500} step={5} unit="Hz" onChange={(v) => put({ list: N.setWidth(s.list, i, v) })} />
          <button className="btn" aria-label={`Remove the notch at ${N.describe(n, dial)}`} onClick={() => put({ list: N.remove(s.list, i) })}>
            ✕
          </button>
        </div>
      ))}
      <div className="notchbtns">
        <button className="btn" disabled={!carrier} onClick={() => notch.addAtCarrier(id)} title="On the strongest steady carrier in the passband">
          ＋ On the carrier
        </button>
        <button className="btn" disabled={s.list.length >= N.NOTCH_MAX} onClick={() => notch.addAt(id, dial + (lo + hi) / 2)} title="At the passband's centre, to drag where it is wanted">
          ＋ At the centre
        </button>
        <button className="btn" disabled={!s.list.length} onClick={() => put({ list: [] })}>
          Clear
        </button>
      </div>
    </fieldset>
  );
}

export function RxAudioPanel({ p, update, rate, id }: { p: ReceiverParams | undefined; update: (x: Partial<ReceiverParams>) => void; rate: number; id: number }) {
  const rxAudio = useStore((x) => x.rxAudio);
  // (on an UberSDR instance or a box demodulating it itself: its demodulator and AGC are there, so what acts ahead of
  // them here can't; what they have besides, by `caps`)
  const remote = useStore((x) => demodulatedElsewhere(x.receivers[id]));
  const caps = C.capsOf(useStore((x) => x.receivers[id]));
  const eqp = p?.eq;
  const bands = fromWire(eqp?.bands);
  const setEq = (c: { on?: boolean; graphic?: boolean; bands?: ReturnType<typeof fromWire> }) =>
    update({ eq: { on: c.on ?? eqp?.on ?? false, graphic: c.graphic ?? eqp?.graphic ?? false, bands: toWire(c.bands ?? bands) } as never });
  // The audio passband (Hz of audio): what the filter lets through, as the listener hears it.
  const lo = p?.lowHz ?? 100;
  const hi = p?.highHz ?? 2800;
  const pitch = p?.cwPitchHz ?? 600;
  const mode = p?.mode ?? Mode.USB;
  const pass: [number, number] =
    mode === Mode.LSB
      ? [-hi, -lo]
      : mode === Mode.CWU || mode === Mode.CWL
        ? [pitch + lo, pitch + hi]
        : mode === Mode.AM || mode === Mode.SAM || mode === Mode.FM
          ? [20, Math.max(Math.abs(lo), Math.abs(hi))]
          : [lo, hi];
  const maxHz = Math.min(0.49 * rate, Math.max(4000, Math.ceil((pass[1] * 1.3) / 500) * 500));
  const sources = useMemo<SpecSource[]>(
    () => (rxAudio ? [{ label: 'Receive audio', color: '--text-2', read: (out) => (rxAudio.running ? (rxAudio.spectrum.db(out), true) : false) }] : []),
    [rxAudio],
  );
  const agc = p?.agc;
  const speed = agc?.speed ?? RxAgc.MEDIUM;
  const [hang0, rec0] = AGC_PRESETS[speed] ?? [1000, 20];
  const setAgc = (x: Record<string, number | undefined>) =>
    update({
      agc: {
        speed,
        gainDb: agc?.gainDb,
        hangMs: agc?.hangMs,
        recoveryDbS: agc?.recoveryDbS,
        targetDb: agc?.targetDb,
        maxGainDb: agc?.maxGainDb,
        ...x,
      } as never,
    });
  const nb = p?.nb;
  const setNb = (x: { kind?: NbKind; level?: number; fill?: NbFill }) =>
    update({ nb: { kind: x.kind ?? nb?.kind ?? NbKind.NB_OFF, level: x.level ?? nb?.level ?? 50, fill: x.fill ?? nb?.fill ?? NbFill.ZERO } as never });
  const sq = p?.squelch;
  const setSq = (x: { on?: boolean; snrDb?: number; hangMs?: number }) =>
    update({ squelch: { on: x.on ?? sq?.on ?? false, snrDb: x.snrDb ?? sq?.snrDb ?? 10, hangMs: x.hangMs ?? sq?.hangMs ?? 500 } as never });
  // (an AGC setting not taken there)
  const agcNot = `Not on ${caps.on}: ${caps.by} runs the AGC, and takes only its ${[caps.agcHang && 'hang', caps.agcRecovery && 'recovery', caps.agcThreshold && 'threshold'].filter(Boolean).join(' and ')}`;
  const tuned = agc?.hangMs !== undefined || agc?.recoveryDbS !== undefined || agc?.targetDb !== undefined || agc?.maxGainDb !== undefined;
  return (
    <div className="rxaudio txaudio">
      <EqEditor on={eqp?.on ?? false} graphic={eqp?.graphic ?? false} bands={bands} fs={rate} maxHz={maxHz} passband={pass} sources={sources} onChange={setEq} />
      {speed === RxAgc.OFF ? (
        <fieldset>
          <legend>Manual gain</legend>
          <Num
            label="Gain"
            value={agc?.gainDb ?? 40}
            min={-20}
            max={100}
            step={1}
            unit="dB"
            onChange={(v) => setAgc({ gainDb: v })}
            title={
              caps === C.KIWI_BOX
                ? 'The KiwiSDR’s manual gain (its AGC off)'
                : remote
                  ? 'The fixed audio gain, over the UberSDR instance’s AGC at its slowest (it can’t be switched off there: its 16-bit audio needs it)'
                  : 'The fixed audio gain while the AGC is off'
            }
          />
        </fieldset>
      ) : (
        <fieldset>
          <legend>
            AGC{' '}
            <button className="btn" disabled={!tuned} title="Back to the speed's settings" onClick={() => setAgc({ hangMs: undefined, recoveryDbS: undefined, targetDb: undefined, maxGainDb: undefined })}>
              Preset
            </button>
          </legend>
          <Num
            label="Hang"
            value={agc?.hangMs ?? hang0}
            min={0}
            max={5000}
            step={50}
            unit="ms"
            disabled={!caps.agcHang}
            title={caps.agcHang ? 'How long the gain holds after a peak before it rises' : agcNot}
            onChange={(v) => setAgc({ hangMs: v })}
          />
          <Num
            label="Recovery"
            value={agc?.recoveryDbS ?? rec0}
            min={1}
            max={100}
            step={1}
            unit="dB/s"
            disabled={!caps.agcRecovery}
            title={caps.agcRecovery ? 'How fast the gain rises after the hang' : agcNot}
            onChange={(v) => setAgc({ recoveryDbS: v })}
          />
          <Num
            label="Target"
            value={agc?.targetDb ?? TARGET_DB}
            min={-40}
            max={-1}
            step={1}
            unit="dBFS"
            disabled={!caps.agcTarget}
            title={caps.agcTarget ? 'The level peaks are held at' : agcNot}
            onChange={(v) => setAgc({ targetDb: v })}
          />
          <Num
            label="Threshold"
            value={agc?.maxGainDb ?? MAX_GAIN_DB}
            min={0}
            max={120}
            step={1}
            unit="dB"
            disabled={!caps.agcThreshold}
            title={caps.agcThreshold ? (caps === C.KIWI_BOX ? 'The KiwiSDR AGC’s threshold: lower it to keep the noise between signals quiet' : 'The most gain the AGC applies: lower it to keep the noise between signals quiet') : agcNot}
            onChange={(v) => setAgc({ maxGainDb: v })}
          />
        </fieldset>
      )}
      <NotchList id={id} p={p} remote={remote} caps={caps} />
      <fieldset disabled={!caps.blanker} title={caps.blanker ? undefined : C.notHere(caps)}>
        <legend>Noise blanker</legend>
        <span className="seg" role="radiogroup" aria-label="Noise blanker">
          {(
            [
              [NbKind.NB_OFF, 'Off', 'No blanker'],
              [NbKind.NB_GATE, 'NB', 'Gates each impulse to zero (0.1 ms slews): strong on dense impulse noise'],
              [NbKind.NB_FILL, 'NB2', 'Looks ahead for the whole run of impulses (to 25 ms) and fills it: gentler on a wanted signal; adds 25 ms of delay'],
            ] as [NbKind, string, string][]
          ).map(([k, l, t]) => (
            <button
              key={k}
              role="radio"
              aria-checked={(nb?.kind ?? 0) === k}
              className={(nb?.kind ?? 0) === k ? 'on' : ''}
              disabled={k === NbKind.NB_FILL && !caps.nb2}
              title={k === NbKind.NB_FILL && !caps.nb2 ? `Not on ${caps.on}: ${caps.by} has one blanker (NB), with a level` : t}
              onClick={() => setNb({ kind: k })}
            >
              {l}
            </button>
          ))}
        </span>
        <Num
          label="Level"
          value={nb?.level ?? 50}
          min={0}
          max={100}
          step={1}
          unit=""
          title="More is more aggressive: it triggers at 100× the mean magnitude at 0, 20× at 50, 4× at 100"
          onChange={(v) => setNb({ level: v })}
        />
        <label className="st" title="What NB2 puts where the impulses were">
          <span className="st-l">Fill</span>
          <select value={nb?.fill ?? NbFill.ZERO} disabled={nb?.kind !== NbKind.NB_FILL || !caps.nb2} onChange={(e) => setNb({ fill: Number(e.target.value) as NbFill })}>
            <option value={NbFill.ZERO}>Zero</option>
            <option value={NbFill.HOLD_BEFORE}>Hold before</option>
            <option value={NbFill.MEAN}>Mean of both sides</option>
            <option value={NbFill.HOLD_AFTER}>Hold after</option>
            <option value={NbFill.INTERPOLATE}>Interpolate</option>
          </select>
        </label>
      </fieldset>
      <fieldset>
        <legend>
          <button className={`btn ${sq?.on ? 'on' : ''}`} aria-pressed={!!sq?.on} onClick={() => setSq({ on: !sq?.on })}>
            Squelch
          </button>
        </legend>
        <Num
          label="Threshold"
          value={sq?.snrDb ?? 10}
          min={-10}
          max={40}
          step={1}
          unit="dB"
          title="Audio passes while the passband's signal-to-noise ratio is at least this (it closes 3 dB under, once the hang is over)"
          onChange={(v) => setSq({ snrDb: v })}
        />
        <Num
          label="Hang"
          value={sq?.hangMs ?? 500}
          min={50}
          max={3000}
          step={50}
          unit="ms"
          title="How long it stays open after the signal drops: through the gaps between words, and a transmission's tail"
          onChange={(v) => setSq({ hangMs: v })}
        />
      </fieldset>
    </div>
  );
}
