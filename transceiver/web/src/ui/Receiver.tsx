import { DeviceSelect } from './Devices';
import { DecodeButton } from './DecodeButton';
import { DiversityToggle } from './Diversity';
import { usbPairable } from '../engine/diversity';
import { TranscribeButton } from './TranscribeButton';
import { codecFor } from '../engine/decoders/spec';
import * as rxheard from '../engine/rxheard';
import * as othr from '../engine/othr';
import { MeterPanel, TX_TITLES } from './MeterPanel';
import * as SM from '../engine/smeter';
import { inLine } from '../engine/amp';
import * as zb from './zbctl';
import * as ZB from '../engine/zerobeat';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { placePopup } from './popup';
import { applied } from '../engine/passband';
import { Mixer } from './Mixer';
import { create } from '@bufbuild/protobuf';
import { notify, useStore } from '../store';
import * as mem from '../engine/memories';
import * as vol from '../engine/volume';
import { RxAudioPanel } from './RxAudio';
import { RxFilterPanel } from './RxFilter';
import { SkimmerPanel } from './Skimmer';
import { UbersdrBadge } from './Ubersdr';
import { KiwiBadge } from './Kiwi';
import { UsbBadge } from './Usb';
import { Hl2Badge } from './Hl2Rx';
import { AddRxButton } from './AddRx';
import { Opener, Pages, PadSignal, Pick, Turn, useSpan, useTurn, ZoomTurn } from './Pad';
import * as Pad from '../engine/pad';
import * as notch from './notchctl';
import { fromWire as notchState } from '../engine/notches';
import * as vfo from '../engine/vfo';
import * as panes from '../engine/panes';
import * as C from '../engine/rxcaps';
import { OffsetControl } from './Offset';
import * as V from '../engine/vfos';
import * as vfoctl from './vfoctl';
import * as tune from './tunectl';
import * as T from '../engine/tuning';
import * as cal from '../engine/calib';
import * as xvtrctl from './xvtrctl';
import { InPanel, Slot, useDock, usePanel } from './Dock';
import { Drum } from './Drum';
import * as XV from '../engine/xvtr';
import { CTCSS_TONES } from '../engine/repeater';
import { SourceLogo } from './SourceLogo';
import { RadePanel, RadeReadout } from './Rade';
import { useRade } from '../engine/rade/runs';
import { AudioSubscribeSchema, Codec, Mode, NbFill, NbKind, ReceiverParamsSchema, RxAgc, SamSideband, type ReceiverParams, type ReceiverState, ReceiverStatus, type TxStatus } from '../wire/gen/control_pb';

export const MODES: [Mode, string][] = [
  [Mode.LSB, 'LSB'],
  [Mode.USB, 'USB'],
  [Mode.CWL, 'CWL'],
  [Mode.CWU, 'CWU'],
  [Mode.AM, 'AM'],
  [Mode.SAM, 'SAM'],
  [Mode.FM, 'FM'],
  [Mode.RADE, 'RADE'],
  [Mode.IQ, 'IQ'],
];

export const AGCS: [RxAgc, string][] = [
  [RxAgc.OFF, 'Off'],
  [RxAgc.FAST, 'Fast'],
  [RxAgc.MEDIUM, 'Med'],
  [RxAgc.SLOW, 'Slow'],
];

/** Filter widths per mode (Hz): SSB up to 6 kHz, AM as wide as broadcast stations use and more; none wider than
 * `maxHz` (a demodulator elsewhere's widest: rxcaps.ts). */
export function widths(mode: Mode, maxHz = Infinity): number[] {
  return modeWidths(mode).filter((w) => w <= maxHz);
}

function modeWidths(mode: Mode): number[] {
  switch (mode) {
    case Mode.USB:
    case Mode.LSB:
      return [1800, 2400, 2700, 3000, 3600, 4000, 5000, 6000];
    case Mode.CWU:
    case Mode.CWL:
      return [50, 100, 250, 500, 1000];
    case Mode.AM:
    case Mode.SAM:
      return [6000, 8000, 10000, 12000, 16000, 20000, 24000];
    case Mode.FM:
      return [8000, 12000, 16000, 25000, 32000];
    case Mode.IQ:
      return [10000, 20000, 40000];
    case Mode.RADE:
      // (the signal is 750-2250 Hz: the band around it heard and seen too; the server allows 4 kHz)
      return [1600, 2400, 2900, 3400, 3900];
    default:
      return [];
  }
}

/** The passband for a width: SSB from 50/100 Hz up (or down), the rest centred. */
export function passbandFor(mode: Mode, w: number): [number, number] {
  const low = w >= 4000 ? 50 : 100;
  switch (mode) {
    case Mode.USB:
      return [low, Math.min(6000, low + w)];
    case Mode.RADE:
      // centred on the signal's middle (1500 Hz) when narrow, else from 100 Hz up
      return w < 2900 ? [1500 - w / 2, 1500 + w / 2] : [100, Math.min(4000, 100 + w)];
    case Mode.LSB:
      return [-Math.min(6000, low + w), -low];
    default:
      return [-w / 2, w / 2];
  }
}

/** Each mode's usual filter. */
export const DEFAULT_WIDTH: Partial<Record<Mode, number>> = {
  [Mode.USB]: 2700,
  [Mode.LSB]: 2700,
  [Mode.CWU]: 500,
  [Mode.CWL]: 500,
  [Mode.AM]: 10000,
  [Mode.SAM]: 10000,
  [Mode.FM]: 12000,
  [Mode.IQ]: 40000,
  [Mode.RADE]: 2900,
};

/** A change of mode: the filter kept if the new mode has its width, else the mode's usual one (at most `maxHz`). */
export function modeParams(m: Mode, width: number, maxHz = Infinity): { mode: Mode; lowHz: number; highHz: number } {
  const ws = widths(m, maxHz);
  const d = DEFAULT_WIDTH[m] ?? 2700;
  const [lowHz, highHz] = passbandFor(m, ws.includes(width) ? width : d <= maxHz ? d : (ws[ws.length - 1] ?? d));
  return { mode: m, lowHz, highHz };
}

/** The next filter width up or down the mode's list (from the nearest, for a width that isn't on it). */
export function filterStep(mode: Mode, width: number, dir: number, maxHz = Infinity): [number, number] | null {
  const ws = widths(mode, maxHz);
  if (!ws.length) return null;
  let i = ws.indexOf(width);
  if (i < 0) {
    i = ws.findIndex((w) => w > width);
    if (i < 0) i = ws.length;
    i = dir > 0 ? i - 1 : i;
  }
  const j = Math.max(0, Math.min(ws.length - 1, i + Math.sign(dir)));
  return passbandFor(mode, ws[j]!);
}

export { defaultMode, defaultWidth } from '../engine/rxdefaults';

export function codecSub(codec: string) {
  return codec === 'opus'
    ? create(AudioSubscribeSchema, { codec: Codec.OPUS, sampleRate: 48000 })
    : create(AudioSubscribeSchema, { codec: Codec.PCM_S16LE, sampleRate: Number(codec.slice(3)) * 1000 });
}

/** The dial: wheel over a digit tunes by that digit (a notch a step; a trackpad's glide adds up to the same); the
 * arrow keys by the tuning step (shift: ten); click to type a frequency (kHz, or MHz under 100). Quick turns build
 * on each other, not on the server's echo. */
export function FrequencyDisplay({ id, hz }: { id: number; hz: number }) {
  const [edit, setEdit] = useState<string | null>(null);
  const [, redraw] = useState(0);
  const ref = useRef<HTMLSpanElement>(null);
  const wheels = useRef(new Map<number, T.Wheel>());
  const shown = tune.dialOf(id);
  // (a transverter in use: its RF)
  useStore((s) => s.xvtr);
  useStore((s) => s.radios);
  const rf = xvtrctl.shown(shown);
  // Redraw while a change is on its way (the pending value shows), and once more when it lapses.
  useEffect(() => {
    if (shown === hz) return;
    const t = setTimeout(() => redraw((n) => n + 1), 900);
    return () => clearTimeout(t);
  });
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const wheel = (e: WheelEvent) => {
      const d = (e.target as HTMLElement).closest('[data-place]') as HTMLElement | null;
      if (!d) return;
      e.preventDefault();
      const place = Number(d.dataset.place);
      let w = wheels.current.get(place);
      if (!w) wheels.current.set(place, (w = new T.Wheel()));
      const n = w.feed(e.deltaY, e.deltaMode, performance.now());
      if (!n) return;
      tune.tuneTo(id, tune.dialOf(id) + n * place);
      redraw((x) => x + 1);
    };
    el.addEventListener('wheel', wheel, { passive: false });
    return () => el.removeEventListener('wheel', wheel);
  }, [id, edit]);
  const digits = rf >= 1e9 ? 10 : 9;
  const s = Math.round(rf).toString().padStart(digits, '0'); // the HL2's 0..38.4 MHz; a transverter's RF up to GHz
  const groups = [s.slice(0, digits - 6), s.slice(digits - 6, digits - 3), s.slice(digits - 3)];
  const lead = s.search(/[1-9]/);
  if (edit !== null) {
    const done = () => {
      const v = parseFloat(edit.replace(/,/g, ''));
      // Values under 100 are MHz, else kHz; MHz too where a transverter's RF is (144.3: 2 m).
      const mhz = v < 100 || XV.toIf(xvtrctl.list(), '', v * 1e6).xvtr !== '';
      if (Number.isFinite(v) && v > 0) tune.jump(id, xvtrctl.toIf(mhz ? v * 1e6 : v * 1e3));
      setEdit(null);
    };
    // (a phone's number pad has no Enter: put away, the frequency is taken, if it was changed)
    const phone = !useDock.getState().docked;
    return (
      <input
        className="freq-edit"
        autoFocus
        inputMode={phone ? 'decimal' : undefined}
        onFocus={(e) => phone && e.target.select()}
        value={edit}
        aria-label="Frequency, kHz"
        onChange={(e) => setEdit(e.target.value)}
        onBlur={() => (phone && edit !== (rf / 1e3).toFixed(3) ? done() : setEdit(null))}
        onKeyDown={(e) => {
          if (e.key === 'Escape') setEdit(null);
          if (e.key === 'Enter') done();
        }}
      />
    );
  }
  return (
    <span
      ref={ref}
      className="freq"
      role="spinbutton"
      aria-label="Frequency"
      aria-valuenow={rf}
      aria-valuetext={`${(rf / 1e6).toFixed(6)} megahertz`}
      tabIndex={0}
      title="Wheel over a digit to tune by it; arrow keys: the tuning step (shift: ten); click to type a frequency"
      onClick={() => setEdit((rf / 1e3).toFixed(3))}
      onKeyDown={(e) => {
        const n = e.shiftKey ? 10 : 1;
        if (e.key === 'ArrowUp' || e.key === 'ArrowRight') tune.tuneSteps(id, n);
        else if (e.key === 'ArrowDown' || e.key === 'ArrowLeft') tune.tuneSteps(id, -n);
        else if (e.key === 'Enter') setEdit((rf / 1e3).toFixed(3));
        else return;
        e.preventDefault();
        redraw((x) => x + 1);
      }}
    >
      {groups.map((g, gi) => (
        <span key={gi} className="freq-group">
          {g.split('').map((d, di) => {
            const idx = groups.slice(0, gi).reduce((a, x) => a + x.length, 0) + di;
            return (
              <span key={di} data-place={10 ** (digits - 1 - idx)} className={idx < lead ? 'lz' : ''}>
                {d}
              </span>
            );
          })}
        </span>
      ))}
    </span>
  );
}

/** The tuning step for the receiver's mode (kept per mode): the wheel, the arrow keys, and where a click on the
 * spectrum lands. */
function StepPicker({ mode }: { mode: number | undefined }) {
  const steps = useStore((s) => s.steps);
  const set = useStore((s) => s.set);
  return (
    <label className="st" title="Tuning step for this mode (each mode keeps its own): the wheel and ↑/↓ tune by it, and a click on the spectrum lands on it (keys . and , change it)">
      <span className="st-l">Step</span>
      <select
        value={T.stepFor(steps, mode)}
        aria-label="Tuning step"
        onChange={(e) => {
          const next = T.withStep(steps, mode, Number(e.target.value));
          T.saveSteps(next);
          set({ steps: next });
        }}
      >
        {T.STEPS.map((x) => (
          <option key={x} value={x}>
            {T.fmtStep(x)}
          </option>
        ))}
      </select>
    </label>
  );
}

/** The same on a phone's pad, as small as its text. */
function PadStep({ mode }: { mode: number | undefined }) {
  const steps = useStore((s) => s.steps);
  const set = useStore((s) => s.set);
  const step = T.stepFor(steps, mode);
  return (
    <Pick
      label="Tuning step"
      text={T.fmtStep(step)}
      value={step}
      options={T.STEPS.map((x) => ({ v: x, text: T.fmtStep(x) }))}
      onChange={(v) => {
        const next = T.withStep(steps, mode, Number(v));
        T.saveSteps(next);
        set({ steps: next });
      }}
    />
  );
}

/** The receiver the pad is for, by its letter: a tap goes to the next. */
function PadAB({ ids, sel }: { ids: number[]; sel: number }) {
  const txRx = useStore((s) => s.txRx);
  const set = useStore((s) => s.set);
  const o = V.order(ids);
  const next = o[(o.indexOf(sel) + 1) % o.length]!;
  const tx = V.txReceiver(ids, sel, txRx) === sel;
  return (
    <button type="button" className="btn pad-ab" aria-label={`Receiver ${V.letter(ids, sel)}${tx ? ', transmits' : ''}. Go to ${V.letter(ids, next)}`} onClick={() => set({ selectedRx: next })}>
      {V.letter(ids, sel)}
      {tx && <i>TX</i>}
    </button>
  );
}

const fmtWidth = (w: number) => (w >= 1000 ? `${+(w / 1000).toFixed(2)} k` : `${Math.round(w)}`);
const VOLS = Pad.range(0, 100, 5);
const SQLS = Pad.range(-10, 40, 1);

/** The spectrum's wheel: zoom (and tune over a passband), or tune the selected receiver anywhere (Ctrl zooms). */
function WheelSwitch() {
  const wheel = useStore((s) => s.wheel);
  const set = useStore((s) => s.set);
  return (
    <span
      className="st"
      title="What the mouse wheel does over the spectrum and waterfall. Zoom: zooms, except over a receiver's passband, where it tunes that receiver. Tune: tunes the selected receiver by its step wherever the pointer is; hold Ctrl to zoom"
    >
      <span className="st-l">Wheel</span>
      <span className="seg" role="radiogroup" aria-label="Mouse wheel">
        {(['zoom', 'tune'] as const).map((w) => (
          <button key={w} role="radio" aria-checked={wheel === w} className={wheel === w ? 'on' : ''} onClick={() => set({ wheel: w })}>
            {w === 'zoom' ? 'Zoom' : 'Tune'}
          </button>
        ))}
      </span>
    </span>
  );
}

const BAR_NEXT = { s: 'dbfs', dbfs: 'snr', snr: 's' } as const;
const BAR_TITLES = {
  s: 'S-units (S9 = −73 dBm below 30 MHz, −93 above; 6 dB a unit) and dBm at the antenna, in the passband',
  dbfs: 'The passband’s level at the ADC, dB under its full scale (dBFS): the dBm reading with the RF gain, less the full scale. Near 0 the ADC clips',
  snr: 'The signal over the noise in the passband (SNR), 0 to 60 dB',
};

/** The VFO's bar while transmitting: power (with a linear amplifier in line, its output and over it the radio's drive,
 * the same height in a colour of its own, on the needle meter's log scale: the drive is always the shorter), SWR, ALC, compression or the mic, as the needle meter reads them, its zones
 * coloured; beside it what the needle meter shows beside its reading. A click steps to the next (its own choice, not
 * the meter panel's). */
function TxBar({ st, show, amp, onStep }: { st: TxStatus; show: SM.TxShow; amp: SM.AmpIn | null; onStep: () => void }) {
  const t = SM.txScale(show, st, true, amp);
  const b = SM.barOf(t);
  const second = SM.txSecond(show, st, true, amp);
  const next = SM.TX_NAMES[SM.nextTx(show)];
  return (
    <div
      className={`smeter opens smeter-tx ${SM.levelOf(t)}`}
      tabIndex={0}
      onClick={onStep}
      onKeyDown={(e) => e.key === 'Enter' && !e.repeat && (e.preventDefault(), onStep())}
      role="meter"
      aria-label={SM.TX_NAMES[show]}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(t.frac * 100)}
      aria-valuetext={t.text}
      title={`${TX_TITLES[show]}. Click: ${next}`}
    >
      <span className="smeter-s">{SM.TX_NAMES[show]}</span>
      <span className="smeter-bar">
        {b.pieces.map((p) => (
          <span key={p.from} className={p.level ? `smeter-${p.level}` : 'smeter-lo'} style={{ left: `${p.from * 100}%`, width: `${(p.to - p.from) * 100}%` }} />
        ))}
        {t.frac2 !== undefined && <span className="smeter-drive" style={{ width: `${Math.max(0, Math.min(1, t.frac2)) * 100}%` }} />}
        {b.marks.map((m) => (
          <i key={m} style={{ left: `${m * 100}%` }} />
        ))}
      </span>
      <span className="st-v smeter-dbm">{t.text}</span>
      <span className="st-l">{second.label}</span>
      <span className={`st-v snrv ${t.frac2 !== undefined ? 'smeter-in' : ''}`}>{second.value}</span>
    </div>
  );
}

/** The S-meter as a bar, reading S-units and dBm, dBFS at the ADC, or the SNR (a click steps through them); the
 * SNR beside it (the S-units, while it reads the SNR). Calibrated from the AD9866's reference (Radios: trim it to
 * a signal generator). While transmitting, the transmit readings instead (`TxBar`). */
/** `remote`: an UberSDR instance's receiver, whose level is its own dBFS (read as dBm, as its meter does: S9 −73). */
export function SMeter({ db, snr, hz, remote = false }: { db: number | undefined; snr: number | undefined; hz: number; remote?: boolean }) {
  const what = useStore((x) => x.barMeter);
  const set = useStore((x) => x.set);
  const lna = useStore((x) => x.rxGain?.gainDb ?? NaN);
  const radio = useStore((x) => x.radios.find((r) => r.radioId === x.bound));
  const trim = radio?.levelTrimDb ?? 0;
  const txShow = useStore((x) => x.barTxMeter);
  const txSt = SM.useTxNow((x) => x.st);
  if (txSt?.keyed) return <TxBar st={txSt} show={txShow} amp={inLine(txSt, radio)} onStep={() => set({ barTxMeter: SM.nextTx(txShow) })} />;
  const v = db ?? NaN;
  const u = cal.sUnits(v, hz);
  const s = snr ?? NaN;
  const fs = remote ? v : cal.dbfs(v, lna, trim);
  const has = what === 's' ? Number.isFinite(v) : what === 'dbfs' ? Number.isFinite(fs) : Number.isFinite(s);
  const pct = (what === 's' ? cal.meterFraction(v, hz) : what === 'dbfs' ? cal.dbfsFraction(fs) : cal.snrFraction(s)) * 100;
  // (where the bar turns red: past S9; within 10 dB of the ADC's full scale; none for the SNR)
  const knee = what === 's' ? (54 / 114) * 100 : what === 'dbfs' ? (110 / 120) * 100 : 100;
  const snrText = Number.isFinite(s) ? (s <= -20 ? '<−20' : `${s.toFixed(1)}`) : '---';
  const step = () => set({ barMeter: BAR_NEXT[what] });
  return (
    <div
      className={`smeter opens smeter-${what}`}
      tabIndex={0}
      onClick={step}
      onKeyDown={(e) => e.key === 'Enter' && !e.repeat && (e.preventDefault(), step())}
      role="meter"
      aria-label={what === 's' ? 'Signal' : what === 'dbfs' ? 'Level at the ADC' : 'SNR'}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={has ? Math.round(pct) : undefined}
      aria-valuetext={!has ? 'no signal' : what === 's' ? `${u.label}, ${v.toFixed(0)} dBm` : what === 'dbfs' ? `${fs.toFixed(0)} dBFS` : `SNR ${snrText} dB`}
      title={`${BAR_TITLES[what]}. Click: ${what === 's' ? 'dBFS' : what === 'dbfs' ? 'SNR' : 'S-units'}`}
    >
      <span className="smeter-s">{what === 's' ? (Number.isFinite(v) ? u.label : '--') : what === 'dbfs' ? 'dBFS' : 'SNR'}</span>
      <span className="smeter-bar">
        <span className="smeter-lo" style={{ width: `${Math.min(pct, knee)}%` }} />
        {pct > knee && <span className="smeter-hi" style={{ left: `${knee}%`, width: `${pct - knee}%` }} />}
        {knee < 100 && <i style={{ left: `${knee}%` }} />}
      </span>
      <span className="st-v smeter-dbm">{!has ? '---' : what === 's' ? `${v.toFixed(1)} dBm` : what === 'dbfs' ? `${fs.toFixed(1)} dBFS` : `${snrText} dB`}</span>
      {what === 'snr' ? (
        <>
          <span className="st-l">S</span>
          <span className="st-v snrv">{Number.isFinite(v) ? u.label : '--'}</span>
        </>
      ) : (
        <>
          <span className="st-l">SNR</span>
          <span className="st-v snrv">{snrText} dB</span>
        </>
      )}
    </div>
  );
}

const NB_NAMES: Record<number, string> = { [NbKind.NB_OFF]: 'NB', [NbKind.NB_GATE]: 'NB', [NbKind.NB_FILL]: 'NB2' };

/** The impulse noise blanker: one button steps Off → NB (gate) → NB2 (fill) → Off; the slider is its level. */

/** What only some modes have: CW's pitch and peak filter; binaural (SSB, CW); SAM's sideband; FM's tone squelch. */
/** CW tuning: where the signal is against the receiver (a needle on ± half the passband, green on frequency), and
 * Zero to tune onto it (or Z). The reading holds through the gaps between elements. */
function ZeroBeat({ r }: { r: ReceiverState }) {
  const id = r.receiverId;
  useStore((x) => x.carrier[id]);
  const [, tick] = useState(0);
  const v = zb.holdFor(id).get(performance.now());
  const live = !!v;
  useEffect(() => {
    if (!live) return;
    const t = window.setInterval(() => tick((n) => n + 1), 200);
    return () => clearInterval(t);
  }, [live]);
  const span = Math.max(100, ((r.params?.highHz ?? 250) - (r.params?.lowHz ?? -250)) / 2);
  const on = !!v && Math.abs(v.off) <= ZB.ON_HZ;
  const txt = v ? `${v.off > 0 ? '+' : ''}${Math.round(v.off)} Hz` : '—';
  return (
    <span className={`zb ${v ? '' : 'none'} ${on ? 'on' : ''}`} title={v ? `The signal is ${txt} from your frequency${on ? ': on frequency' : ''}` : 'Zero beat: no steady signal in the passband'}>
      <span className="zb-scale" role="meter" aria-label="Zero beat" aria-valuemin={-span} aria-valuemax={span} aria-valuenow={v ? Math.round(v.off) : 0} aria-valuetext={txt}>
        <span className="zb-mid" />
        {v && <span className="zb-needle" style={{ left: `${50 + ZB.needle(v.off, span) * 50}%`, opacity: 1 - 0.6 * v.age }} />}
      </span>
      <span className="st-v zb-v">{txt}</span>
      <button className="btn" disabled={!v || on} title="Tune onto the signal (Z)" onClick={() => zb.zero(id)}>
        Zero
      </button>
    </span>
  );
}

/** The decoded CW line: the newest text at the right, the speed, and a clear. */
function CwDecoded({ r }: { r: ReceiverState }) {
  const id = r.receiverId;
  const d = useStore((x) => x.cwText[id]);
  const set = useStore((x) => x.set);
  return (
    <div className="cwdec" role="log" aria-label="Decoded CW" aria-live="off">
      {/* (right-to-left outside so the newest text shows when it overflows; left-to-right inside, so "AGN?" stays) */}
      <span className="cwdec-text">
        <bdi dir="ltr">{d?.text || 'Listening…'}</bdi>
      </span>
      <span className="st-v cwdec-wpm" title="The speed it reads">
        {d && Number.isFinite(d.wpm) ? `${Math.round(d.wpm)} wpm` : ''}
      </span>
      <button className="btn" title="Clear the decoded text" onClick={() => set({ cwText: { ...useStore.getState().cwText, [id]: { text: '', wpm: d?.wpm ?? NaN } } })}>
        Clear
      </button>
    </div>
  );
}

const ADF_LEVELS: Record<'minSnr' | 'response' | 'splatter', [string, string[]]> = {
  minSnr: ['SNR', ['Sensitive', 'Normal', 'Strong']],
  response: ['Speed', ['Fast', 'Normal', 'Slow']],
  splatter: ['Splat', ['Tight', 'Normal', 'Wide']],
};
const ADF_TITLES: Record<string, string> = {
  minSnr: 'How far a signal must stand over the noise before it is fitted',
  response: 'How long a new width must hold before the passband follows it',
  splatter: 'How much of a wide, splattering signal’s skirt is kept: Tight cuts it closest',
};

/** The adaptive filter (SSB): the passband fitted by the server to the signal's occupied width, within the limits
 * set here. AUTO lights while a fit is in force; a hand-set passband turns it off. */
function AdaptiveFilter({ r, update }: { r: ReceiverState; update: (p: Partial<ReceiverParams>) => void }) {
  const a = r.params?.adaptive;
  const st = useStore((x) => x.adaptive[r.receiverId]);
  const [adfOpen, setAdfOpen] = useState(false);
  const ref = useRef<HTMLSpanElement>(null);
  const menuRef = useRef<HTMLSpanElement>(null);
  // (inside the window, near an edge or in a side panel too)
  useLayoutEffect(() => {
    if (adfOpen && ref.current && menuRef.current) placePopup(ref.current, menuRef.current);
  }, [adfOpen]);
  useEffect(() => {
    if (!adfOpen) return;
    const close = (e: PointerEvent) => !ref.current?.contains(e.target as Node) && setAdfOpen(false);
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && setAdfOpen(false);
    document.addEventListener('pointerdown', close);
    document.addEventListener('keydown', esc);
    return () => {
      document.removeEventListener('pointerdown', close);
      document.removeEventListener('keydown', esc);
    };
  }, [adfOpen]);
  const cur = { on: false, minLowHz: 0, maxHighHz: 3000, minSnr: 1, response: 1, splatter: 1, hetReject: false, ...a };
  const set = (x: Partial<typeof cur>) => update({ adaptive: { ...cur, ...x } as never });
  const on = cur.on;
  const fit = st ? `${Math.abs(st.highHz) > Math.abs(st.lowHz) ? `${Math.abs(st.lowHz)}–${Math.abs(st.highHz)}` : `${Math.abs(st.highHz)}–${Math.abs(st.lowHz)}`} Hz` : '';
  return (
    <span className="adf" ref={ref}>
      <button
        className={`btn ${on ? 'on' : ''} ${on && st?.active ? 'adf-live' : ''}`}
        aria-pressed={on}
        title={on ? (st?.active ? `Adaptive filter: fitted to the signal, ${fit}` : 'Adaptive filter: on, waiting for a signal to fit (your passband meanwhile)') : 'Adaptive filter: fit the passband to the width of the SSB signal you are hearing, within limits, smoothly'}
        onClick={() => set({ on: !on })}
      >
        AUTO
      </button>
      <button className="btn adf-more" aria-haspopup="menu" aria-expanded={adfOpen} aria-label="Adaptive filter settings" title="Adaptive filter settings" onClick={() => setAdfOpen(!adfOpen)}>
        ▾
      </button>
      {adfOpen && (
        <span className="adf-menu" role="menu" ref={menuRef}>
          <label title="The lowest low cut a fit may use">
            <span className="st-l">Lo cut</span>
            <select value={cur.minLowHz} onChange={(e) => set({ minLowHz: Number(e.target.value) })}>
              {[0, 50, 100, 200].map((v) => (
                <option key={v} value={v}>
                  {v} Hz
                </option>
              ))}
            </select>
          </label>
          <label title="The highest high cut a fit may use">
            <span className="st-l">Hi cut</span>
            <select value={cur.maxHighHz} onChange={(e) => set({ maxHighHz: Number(e.target.value) })}>
              {[3000, 3500, 4000, 6000].map((v) => (
                <option key={v} value={v}>
                  {v / 1000} kHz
                </option>
              ))}
            </select>
          </label>
          {(Object.keys(ADF_LEVELS) as (keyof typeof ADF_LEVELS)[]).map((k) => (
            <label key={k} title={ADF_TITLES[k]}>
              <span className="st-l">{ADF_LEVELS[k][0]}</span>
              <select value={cur[k]} onChange={(e) => set({ [k]: Number(e.target.value) })}>
                {ADF_LEVELS[k][1].map((n, i) => (
                  <option key={n} value={i}>
                    {n}
                  </option>
                ))}
              </select>
            </label>
          ))}
          <label title="Narrow the passband away from a strong heterodyne at its edge">
            <input type="checkbox" checked={cur.hetReject} onChange={(e) => set({ hetReject: e.target.checked })} />
            <span className="st-l">Het</span>
          </label>
          <span className="dim adf-note">{on ? (st?.active ? `Fitted: ${fit}` : 'Waiting for a signal') : 'Off'} · held while transmitting</span>
        </span>
      )}
    </span>
  );
}

function ModeExtras({ r, mode, update }: { r: ReceiverState; mode: Mode; update: (p: Partial<ReceiverParams>) => void }) {
  const p = r.params;
  // (an UberSDR instance's receiver, or a box's demodulating it itself: its audio comes demodulated, so no binaural
  // copy, no fitted passband)
  const remote = panes.demodulatedElsewhere(r);
  const cw = mode === Mode.CWU || mode === Mode.CWL;
  const ssb = mode === Mode.USB || mode === Mode.LSB;
  const apf = p?.apf;
  const setApf = (x: { on?: boolean; widthHz?: number; gainDb?: number }) =>
    update({ apf: { on: x.on ?? apf?.on ?? false, widthHz: x.widthHz ?? apf?.widthHz ?? 100, gainDb: x.gainDb ?? apf?.gainDb ?? 12 } as never });
  const bin = remote ? null : (
    <button
      className={`btn ${p?.binaural ? 'on' : ''}`}
      aria-pressed={!!p?.binaural}
      title="Binaural: the audio in one ear and its 90° copy in the other, so a signal seems to sit apart from the noise (headphones)"
      onClick={() => update({ binaural: !p?.binaural })}
    >
      BIN
    </button>
  );
  if (cw) {
    const pitch = p?.cwPitchHz ?? 600;
    return (
      <span className="nr mode-x" aria-label="CW options">
        <label className="st" title="CW pitch: the tone a signal on frequency is heard at (and the sidetone)">
          <span className="st-l">Pitch</span>
          <input
            type="number"
            className="numin"
            min={200}
            max={1200}
            step={10}
            value={pitch}
            aria-label="CW pitch, Hz"
            onChange={(e) => {
              const v = Math.round(Number(e.target.value));
              if (v >= 200 && v <= 1200) update({ cwPitchHz: v });
            }}
          />
        </label>
        <ZeroBeat r={r} />
        <button
          className={`btn ${p?.cwDecode ? 'on' : ''}`}
          aria-pressed={!!p?.cwDecode}
          title="CW decoder: the signal at the pitch as text (zero-beat it first)"
          onClick={() => update({ cwDecode: !p?.cwDecode })}
        >
          DEC
        </button>
        <button
          className={`btn ${apf?.on ? 'on' : ''}`}
          aria-pressed={!!apf?.on}
          title={`Audio peak filter: a peak ${apf?.widthHz ?? 100} Hz wide at the pitch, the rest ${apf?.gainDb ?? 12} dB down`}
          onClick={() => setApf({ on: !apf?.on })}
        >
          APF
        </button>
        <select value={apf?.widthHz ?? 100} disabled={!apf?.on} aria-label="Peak filter width" title="Peak filter width" onChange={(e) => setApf({ widthHz: Number(e.target.value) })}>
          {[25, 50, 75, 100, 150, 200, 300].map((w) => (
            <option key={w} value={w}>
              {w} Hz
            </option>
          ))}
        </select>
        <input
          type="range"
          min={3}
          max={30}
          step={1}
          value={apf?.gainDb ?? 12}
          disabled={!apf?.on}
          aria-label="Peak filter depth, dB"
          title={`The rest ${apf?.gainDb ?? 12} dB down`}
          onChange={(e) => setApf({ gainDb: Number(e.target.value) })}
        />
        {bin}
      </span>
    );
  }
  if (ssb)
    return remote ? null : (
      <span className="nr mode-x">
        <AdaptiveFilter r={r} update={update} />
        {bin}
      </span>
    );
  if (mode === Mode.SAM) {
    const side = p?.samSideband ?? SamSideband.SAM_BOTH;
    const opts: [SamSideband, string, string][] = [
      [SamSideband.SAM_BOTH, 'DSB', 'Both sidebands'],
      [SamSideband.SAM_LOWER, 'LSB', 'The lower sideband only: away from interference above the carrier'],
      [SamSideband.SAM_UPPER, 'USB', 'The upper sideband only: away from interference below the carrier'],
    ];
    return (
      <span className="seg mode-x" role="radiogroup" aria-label="SAM sideband">
        {opts.map(([v, n, t]) => (
          <button key={v} role="radio" aria-checked={v === side} className={v === side ? 'on' : ''} title={t} onClick={() => update({ samSideband: v })}>
            {n}
          </button>
        ))}
      </span>
    );
  }
  if (mode === Mode.RADE) return <RadeReadout rx={r.receiverId} />;
  if (mode === Mode.IQ) {
    return (
      <span className="st-l mode-x" title="The channel's I/Q as stereo (I left, Q right), always uncompressed: 48 kHz unless PCM 24 k or 12 k is chosen and the filter fits">
        I left · Q right
      </span>
    );
  }
  if (mode === Mode.FM) {
    const tone = p?.ctcssHz ?? 0;
    return (
      <label className="st mode-x" title="CTCSS: the audio opens only while the station sends this sub-audible tone (and the tone is filtered out)">
        <span className="st-l">Tone SQL</span>
        <select value={tone} aria-label="CTCSS tone squelch" onChange={(e) => update({ ctcssHz: Number(e.target.value) })}>
          <option value={0}>Off</option>
          {CTCSS_TONES.map((t) => (
            <option key={t} value={t}>
              {t.toFixed(1)}
            </option>
          ))}
        </select>
      </label>
    );
  }
  return null;
}

/** The OTH radar canceller: on or off, two passes (Best) or one (Fast: half the delay), and what it takes out. */
export function OthrControl({ r, update }: { r: ReceiverState; update: (p: Partial<ReceiverParams>) => void }) {
  const o = r.params?.othr;
  const st = useStore((x) => x.othr[r.receiverId]);
  const on = !!o?.on;
  const fast = !!o?.fast;
  const diversity = !!r.params?.diversity?.on;
  const text = othr.readout(on, st);
  return (
    <span className="nr">
      <button
        className={`btn ${on ? 'on' : ''} ${on && diversity ? 'warn' : ''}`}
        aria-pressed={on}
        title={othr.title(on, fast, st, diversity)}
        onClick={() => update(othr.toggled(on, fast) as never)}
      >
        OTHR
      </button>
      <select
        value={fast ? 'fast' : 'best'}
        disabled={!on}
        aria-label="OTH radar canceller quality"
        title="Best: two passes, the most taken out (about 0.6 s of delay). Fast: one pass, a little less taken out, half the delay"
        onChange={(e) => update(othr.withQuality(on, e.target.value) as never)}
      >
        <option value="best">Best</option>
        <option value="fast">Fast</option>
      </select>
      {text && (
        <span className="st-l othr-read" aria-label="Radars taken out">
          {text}
        </span>
      )}
    </span>
  );
}

/** `nb2`: NB2 there too (not on a box demodulating itself: its one blanker is NB, with its strength). */
function Blanker({ r, update, nb2 = true }: { r: ReceiverState; update: (p: Partial<ReceiverParams>) => void; nb2?: boolean }) {
  const nb = r.params?.nb;
  const kind = nb?.kind ?? NbKind.NB_OFF;
  const level = nb?.level ?? 50;
  const set = (x: { kind?: NbKind; level?: number }) => update({ nb: { kind: x.kind ?? kind, level: x.level ?? level, fill: nb?.fill ?? NbFill.ZERO } as never });
  const next = kind === NbKind.NB_OFF ? NbKind.NB_GATE : kind === NbKind.NB_GATE && nb2 ? NbKind.NB_FILL : NbKind.NB_OFF;
  const title = !nb2
    ? kind === NbKind.NB_OFF
      ? 'Impulse noise blanker: the KiwiSDR’s own (click for NB)'
      : 'Noise blanker NB: the KiwiSDR’s own, at this strength (click for off)'
    : kind === NbKind.NB_GATE
      ? 'Noise blanker NB: impulses gated out (click for NB2)'
      : kind === NbKind.NB_FILL
        ? 'Noise blanker NB2: impulses filled from either side, gentler on wanted signals (click for off)'
        : 'Impulse noise blanker: ignition, power-line and switching clicks (click for NB, again for NB2)';
  return (
    <span className="nr">
      <button
        className={`btn ${kind !== NbKind.NB_OFF ? 'on' : ''}`}
        aria-pressed={kind !== NbKind.NB_OFF}
        title={title}
        onClick={() => set({ kind: next })}
      >
        {NB_NAMES[kind]}
      </button>
      <input
        type="range"
        min={0}
        max={100}
        step={1}
        value={level}
        disabled={kind === NbKind.NB_OFF}
        aria-label="Noise blanker level"
        title={`Level ${level}: triggers at ${(100 * Math.pow(0.04, level / 100)).toFixed(0)}× the mean (more is more aggressive)`}
        onChange={(e) => set({ level: Number(e.target.value) })}
      />
    </span>
  );
}

/** The receivers as VFOs: their letters (selected; TX on; heard left/right), and the pair's operations: make B,
 * swap A and B, copy the selected one to the other, the pair in stereo. */
function VfoPair({ ids, sel }: { ids: number[]; sel: number | null }) {
  const mix = useStore((s) => s.mix);
  const txRx = useStore((s) => s.txRx);
  const set = useStore((s) => s.set);
  const locked = useStore((s) => s.locked);
  const track = useStore((s) => s.track);
  const receivers = useStore((s) => s.receivers);
  const layout = useStore((s) => s.layout);
  const plan = useStore((s) => s.bandPlan);
  if (sel === null || !ids.length) return null;
  // (receivers no pane shows: the overview's flag only)
  const away = new Set(
    panes.unshown(
      ids.map((id) => ({ id, freq: Number(receivers[id]?.params?.freqMhz ?? 0n) / 1000 })),
      layout.panes,
    ),
  );
  const o = V.order(ids);
  const other = V.other(ids, sel);
  const tx = V.txReceiver(ids, sel, txRx);
  const [a, b] = [o[0]!, o[1]];
  const L = (id: number) => V.letter(ids, id);
  const stereo = b !== undefined && V.isStereo(mix, a, b);
  return (
    <span className="vfos" role="group" aria-label="VFOs">
      {o.length > 1 && (
        <span className="seg" role="radiogroup" aria-label="Receivers">
          {o.map((id) => {
            const side = V.side(mix, id);
            return (
              <button
                key={id}
                role="radio"
                aria-checked={id === sel}
                className={`vfo ${id === sel ? 'on' : ''} ${away.has(id) ? 'away' : ''}`}
                title={`${L(id)}${id === tx ? (id === txRx ? ': TX is locked to it' : ': the transmitter is on it') : ''}${side !== 'C' ? `; heard ${side === 'L' ? 'left' : 'right'}` : ''}${mix[id]?.mute ? '; muted' : ''}${away.has(id) ? '; in no pane (click: a pane goes to it)' : ''}`}
                onClick={() => set({ selectedRx: id })}
              >
                <span className="vfo-l">
                  {L(id)}
                  <SourceLogo rx={id} />
                </span>
                <span className="vfo-band">{V.bandTag(plan, Number(receivers[id]?.params?.freqMhz ?? 0n) / 1000)}</span>
                {id === tx && o.length > 1 && <i className={`vfo-tx ${id === txRx ? 'locked' : ''}`}>TX</i>}
                {side !== 'C' && <i className="vfo-side">{side}</i>}
                {mix[id]?.mute && <i className="vfo-mute">M</i>}
                {locked[id] && <i className="vfo-lock">⊘</i>}
                {receivers[id]?.status === ReceiverStatus.RX_NO_FREE_DDC && <i className="vfo-starved">!</i>}
              </button>
            );
          })}
        </span>
      )}
      <button
        className={`btn ${locked[sel] ? 'on' : ''}`}
        aria-pressed={!!locked[sel]}
        title={locked[sel] ? `${L(sel)}'s dial is locked (RIT, mode and filter still change): click to unlock` : `Lock ${L(sel)}'s dial against tuning by accident`}
        onClick={() => {
          const next = { ...locked };
          if (next[sel]) delete next[sel];
          else next[sel] = true;
          set({ locked: next });
        }}
      >
        {locked[sel] ? 'Locked' : 'Lock'}
      </button>
      {other === null ? (
        <button className="btn" title="VFO B: a second receiver, tuned as A to start with" onClick={vfoctl.makeB}>
          ＋B
        </button>
      ) : (
        <>
          <button className="btn" title={`Swap ${L(a)} and ${L(other === a ? sel : other)}: frequency, mode, filter (each keeps its own noise reduction, notches, EQ)`} onClick={vfoctl.swap}>
            {L(sel)}⇄{L(other)}
          </button>
          <button className="btn" title={`${L(other)} to ${L(sel)}'s frequency, mode and filter`} onClick={vfoctl.copy}>
            {L(sel)}→{L(other)}
          </button>
          {b !== undefined && (
            <button
              className={`btn ${track ? 'on' : ''}`}
              aria-pressed={!!track}
              title={
                track
                  ? `${L(b)} follows ${L(a)} at ${track.offset >= 0 ? '+' : '−'}${(Math.abs(track.offset) / 1e3).toFixed(3)} kHz (tune ${L(b)} to change the offset): click to stop`
                  : `${L(b)} follows ${L(a)} at the offset between them now (a pile-up's split, or another band's channel)`
              }
              onClick={() => vfoctl.track()}
            >
              {track ? `${L(b)}${track.offset >= 0 ? '+' : '−'}${+(Math.abs(track.offset) / 1e3).toFixed(3)}k` : 'Track'}
            </button>
          )}
          {b !== undefined && (
            <button
              className={`btn ${stereo ? 'on' : ''}`}
              aria-pressed={stereo}
              title={stereo ? `${L(a)} left, ${L(b)} right: click for both in the middle` : `${L(a)} in the left ear, ${L(b)} in the right`}
              onClick={() => vfoctl.stereo()}
            >
              L·R
            </button>
          )}
        </>
      )}
    </span>
  );
}

/** Notches: the automatic notch, the manual ones as a whole (with their count), and one-tap "notch the carrier". */
function Notches({ r }: { r: ReceiverState }) {
  const id = r.receiverId;
  const s = notchState(r.params?.notches);
  const carrier = useStore((x) => x.carrier[id]);
  const off = s.list.filter((n) => !n.on).length;
  return (
    <span className="notches" role="group" aria-label="Notches">
      <button
        className={`btn ${s.anf ? 'on' : ''}`}
        aria-pressed={s.anf}
        title="Automatic notch: finds and takes out steady heterodynes by itself (voice and AM; not in CW)"
        onClick={() => notch.sendNotches(id, { ...s, anf: !s.anf })}
      >
        ANF
      </button>
      <button
        className={`btn ${s.on && s.list.length ? 'on' : ''}`}
        aria-pressed={s.on}
        disabled={!s.list.length}
        title={
          s.list.length
            ? `Manual notches: ${s.list.length}${off ? ` (${off} switched off)` : ''}, ${s.on ? 'on' : 'off'}. Drag one on the spectrum to move it, the wheel over it for its width, double-click to remove`
            : 'Manual notches: none yet (＋ notches the carrier, or right-click / shift-click on the spectrum)'
        }
        onClick={() => notch.sendNotches(id, { ...s, on: !s.on })}
      >
        NF{s.list.length ? ` ${s.list.length}` : ''}
      </button>
      <button
        className={`btn notch-add ${carrier ? 'ready' : ''}`}
        aria-label="Notch the strongest carrier"
        title={
          carrier
            ? `Notch the carrier at ${Math.round(carrier.hz - vfo.rxHz(r.params))} Hz (${carrier.db.toFixed(0)} dB over the noise)`
            : 'Notch the strongest carrier (none steady in the passband now)'
        }
        onClick={() => notch.addAtCarrier(id)}
      >
        ＋
      </button>
    </span>
  );
}

/** The squelch: on/off with its light (lit: passing audio), the threshold, and a tick where the SNR is now. */
function Squelch({ r, snr, update }: { r: ReceiverState; snr: { db: number; open: boolean } | undefined; update: (p: Partial<ReceiverParams>) => void }) {
  const sq = r.params?.squelch;
  const on = !!sq?.on;
  const radeSync = useRade((x) => !!x.status[r.receiverId]?.sync);
  if (r.params?.mode === Mode.RADE) {
    // (RADE's squelch: the decoder's sync is the gate; off, the band is heard while it looks for a signal)
    const set = (v: boolean) => update({ squelch: { on: v, snrDb: sq?.snrDb ?? 10, hangMs: sq?.hangMs ?? 500 } as never });
    return (
      <span className={`sql ${on ? (radeSync ? 'open' : 'closed') : ''}`}>
        <button
          className={`btn ${on ? 'on' : ''}`}
          aria-pressed={on}
          title={on ? `RADE squelch: silence until the decoder finds a signal (${radeSync ? 'in sync now' : 'no sync now'})` : 'RADE squelch off: the band is heard while the decoder looks for a signal; on: silence until it finds one'}
          onClick={() => set(!on)}
        >
          <span className="sql-led" aria-hidden />
          SQL
        </button>
      </span>
    );
  }
  const th = sq?.snrDb ?? 10;
  const set = (x: { on?: boolean; snrDb?: number }) => update({ squelch: { on: x.on ?? on, snrDb: x.snrDb ?? th, hangMs: sq?.hangMs ?? 500 } as never });
  const lo = -10;
  const hi = 40;
  const now = snr && Number.isFinite(snr.db) ? Math.max(lo, Math.min(hi, snr.db)) : null;
  const open = on && !!snr?.open;
  return (
    <span className={`sql ${on ? (open ? 'open' : 'closed') : ''}`}>
      <button
        className={`btn ${on ? 'on' : ''}`}
        aria-pressed={on}
        title={on ? `Squelch ${open ? 'open' : 'closed'}: audio passes at ${th} dB SNR or more (and for the hang after)` : 'SNR squelch: silence until a signal stands out of the noise'}
        onClick={() => set({ on: !on })}
      >
        <span className="sql-led" aria-hidden />
        SQL
      </button>
      <span className="sql-slider">
        <input
          type="range"
          min={lo}
          max={hi}
          step={1}
          value={th}
          aria-label="Squelch threshold, dB SNR"
          title={`Threshold ${th} dB SNR${now !== null ? ` (now ${snr!.db.toFixed(1)} dB)` : ''}`}
          onChange={(e) => set({ on: true, snrDb: Number(e.target.value) })}
        />
        {now !== null && <span className="sql-now" style={{ left: `${((now - lo) / (hi - lo)) * 100}%` }} aria-hidden />}
      </span>
      <span className="st-v sql-th">{on ? `${th} dB` : 'off'}</span>
    </span>
  );
}

/** Memories: recall tunes the selected receiver (frequency, mode, passband); save takes it as it is. */
function Memories({ r, update }: { r: ReceiverState; update: (p: Partial<ReceiverParams>) => void }) {
  const [list, setList] = useState<mem.Memory[]>(() => mem.load(localStorage));
  const [naming, setNaming] = useState<string | null>(null);
  const freq = r.params?.freqMhz ?? 0n;
  if (naming !== null) {
    const done = (ok: boolean) => {
      const hz = Number(freq) / 1000;
      const x = xvtrctl.offsetAt(hz) !== 0 ? useStore.getState().xvtr : '';
      // (named by the frequency shown: a transverter's RF)
      const m = {
        name: naming.trim() || mem.defaultName(BigInt(Math.round(xvtrctl.shown(hz) * 1000))),
        freq: String(freq),
        mode: r.params?.mode ?? Mode.USB,
        lowHz: r.params?.lowHz ?? 0,
        highHz: r.params?.highHz ?? 0,
        xvtr: x,
      };
      if (ok && mem.full(localStorage, m)) {
        notify(`Memories are full (${mem.MAX_MEMORIES}): delete one first`);
        return;
      }
      if (ok) setList(mem.save(localStorage, m));
      setNaming(null);
    };
    return (
      <span className="mem">
        <input
          className="memname"
          autoFocus
          value={naming}
          placeholder={mem.defaultName(freq)}
          aria-label="Memory name"
          onChange={(e) => setNaming(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') done(true);
            if (e.key === 'Escape') done(false);
          }}
        />
        <button className="btn" onClick={() => done(true)}>
          Save
        </button>
      </span>
    );
  }
  return (
    <span className="mem">
      <select
        value=""
        aria-label="Memories"
        title="Memories: recall one into this receiver"
        onChange={(e) => {
          // (values carry their action in front: a name may start with anything)
          const v = e.target.value;
          if (v === 'save') return setNaming('');
          if (v.startsWith('del:')) return setList(mem.remove(localStorage, v.slice(4)));
          const m = v.startsWith('rec:') ? list.find((x) => x.name === v.slice(4)) : undefined;
          if (!m) return;
          xvtrctl.use(m.xvtr && xvtrctl.list().some((x) => x.name === m.xvtr) ? m.xvtr : '');
          tune.jump(r.receiverId, Number(BigInt(m.freq)) / 1000, { mode: m.mode, lowHz: m.lowHz, highHz: m.highHz });
        }}
      >
        <option value="">Mem…</option>
        {list.map((m) => (
          <option key={m.name} value={`rec:${m.name}`}>
            {m.name} · {mem.defaultName(BigInt(m.freq))}
            {m.xvtr ? ` (${m.xvtr} IF)` : ''} {MODES.find(([x]) => x === m.mode)?.[1] ?? ''}
          </option>
        ))}
        <option value="save">Save this frequency…</option>
        {list.length > 0 && (
          <optgroup label="Delete">
            {list.map((m) => (
              <option key={`del:${m.name}`} value={`del:${m.name}`}>
                Delete {m.name}
              </option>
            ))}
          </optgroup>
        )}
      </select>
    </span>
  );
}

export function ReceiverStrip() {
  const receivers = useStore((s) => s.receivers);
  const sel = useStore((s) => s.selectedRx);
  const signal = useStore((s) => s.signal);
  const streams = useStore((s) => s.streams);
  const send = useStore((s) => s.send);
  const set = useStore((s) => s.set);
  const volume = useStore((s) => s.volume);
  const mix = useStore((s) => s.mix);
  const codec = useStore((s) => s.codec);
  const audioOn = useStore((s) => s.audioOn);
  const bound = useStore((s) => s.bound);
  const buffered = useStore((s) => s.buffered);
  const [audioPanel, setAudioPanel, audioUp] = usePanel('rxtone');
  const docked = useDock((s) => s.docked);
  const [, , meterOn] = usePanel('meter');
  const vfoBar = useStore((s) => s.smeter.vfoBar);
  const nrLoads = useStore((s) => s.nrLoad);
  const nrLoad = sel !== null ? nrLoads[sel] : undefined;
  const nrStood = nrLoad === -1;
  const snrs = useStore((s) => s.snr);
  const snr = sel !== null ? snrs[sel] : undefined;
  const adaptives = useStore((s) => s.adaptive);
  const turn = useTurn();
  const canTx = SM.useTxNow((x) => !!x.st?.canTransmit);
  const span = useSpan();
  const ids = Object.keys(receivers).map(Number);
  const r = sel !== null ? receivers[sel] : undefined;
  // (no radio: shown for receivers on UberSDR instances, KiwiSDR (Offload) boxes and USB SDRs, which need none)
  if (bound === null && !ids.some((id) => panes.offRadio(receivers[id]))) return null;
  // (an UberSDR instance demodulates, or a box demodulating it itself: what acts ahead of that is left out. Not a
  // box's sending raw I/Q: that comes through this server's receiver chain, so every control is there)
  const remote = panes.demodulatedElsewhere(r);
  // (and what its demodulator has: its modes, filter widths, AGC speeds, blanker)
  const caps = C.capsOf(r);
  const update = (p: Partial<ReceiverParams>) => r && send({ case: 'receiverUpdate', value: { receiverId: r.receiverId, params: create(ReceiverParamsSchema, p) } } as never);
  const mode = (r?.params?.mode ?? Mode.USB) as Mode;
  const lo = r?.params?.lowHz ?? 0;
  const hi = r?.params?.highHz ?? 0;
  const width = hi - lo;
  // (the passband heard: the adaptive filter's while it runs, which the filter shows; a width chosen sets the
  // operator's own, which turns it off)
  const ad = r ? adaptives[r.receiverId] : undefined;
  const [alo, ahi] = r ? applied(r, ad) : [lo, hi];
  const awidth = ahi - alo;
  const fitted = !!ad?.active && (mode === Mode.USB || mode === Mode.LSB);
  const st = r ? streams[r.receiverId] : undefined;
  // The receiver's dial and filter; its DSP and audio; the receive audio panel (EQ, AGC settings, gain).
  // The receiver's parts, each a panel of its own when docked (the dial; the mode and filter; tuning; the DSP; the
  // audio), else one strip in this order as always.
  const dialPart = r ? (
    <>
      {(!docked || !meterOn || vfoBar) && <SMeter db={signal[r.receiverId]} snr={snr?.db} hz={vfo.rxHz(r.params)} remote={remote} />}
      <FrequencyDisplay id={r.receiverId} hz={Number(r.params?.freqMhz ?? 0n) / 1000} />
      {r.ubersdr && <UbersdrBadge r={r} update={update} />}
      {r.kiwi && <KiwiBadge r={r} update={update} />}
      {r.usbRx && <UsbBadge r={r} update={update} />}
      {r.radioRx && <Hl2Badge r={r} update={update} />}
      <OffsetControl
        label="RIT"
        on={!!r.params?.rit?.on}
        hz={r.params?.rit?.hz ?? 0}
        title="Receive incremental tuning: listen off the dial without moving the transmitter"
        onChange={(on, hz) => update({ rit: { on, hz } as never })}
      />
    </>
  ) : (
    <span className="st-l">Click the spectrum to tune a receiver</span>
  );
  const filterPart = (
    <label className={`st ${fitted ? 'adf-fitted' : ''}`} title={fitted ? 'The adaptive filter’s passband, fitted to the signal now (choosing a width sets your own and turns AUTO off)' : undefined}>
      <span className="st-l">Filter</span>
      <select
        value={widths(mode, caps.maxWidthHz).includes(awidth) ? awidth : ''}
        onChange={(e) => {
          const [l, h] = passbandFor(mode, Number(e.target.value));
          update({ lowHz: l, highHz: h });
        }}
      >
        {!widths(mode, caps.maxWidthHz).includes(awidth) && <option value="">{(awidth / 1000).toFixed(2)} k</option>}
        {widths(mode, caps.maxWidthHz).map((w) => (
          <option key={w} value={w}>
            {w >= 1000 ? `${w / 1000} k` : w}
          </option>
        ))}
      </select>
      <span className="st-v dim">
        {alo}…{ahi} Hz
      </span>
    </label>
  );
  const modePart = r ? (
    <>
      <span className="seg" role="radiogroup" aria-label="Mode">
        {MODES.map(([m, n]) => (
          <button
            key={m}
            role="radio"
            aria-checked={m === mode}
            className={m === mode ? 'on' : ''}
            disabled={!C.hasMode(caps, m)}
            title={C.hasMode(caps, m) ? undefined : C.noMode(caps, n)}
            onClick={() => update(modeParams(m, width, caps.maxWidthHz))}
          >
            {n}
          </button>
        ))}
      </span>
      {filterPart}
      <StepPicker mode={mode} />
      <ModeExtras r={r} mode={mode} update={update} />
    </>
  ) : null;
  const tunePart = r ? (
    <>
      <WheelSwitch />
      <Memories r={r} update={update} />
    </>
  ) : null;
  const nrButton = r && (
    <button
      className={`btn ${r.params?.nr?.enabled ? 'on' : ''} ${nrStood ? 'warn' : ''}`}
      aria-pressed={!!r.params?.nr?.enabled}
      title={rxheard.nrTitle(!!r.params?.nr?.enabled, nrLoad)}
      onClick={() => update({ nr: { enabled: !r.params?.nr?.enabled, strength: r.params?.nr?.strength ?? 1, model: r.params?.nr?.model ?? 0 } as never })}
    >
      {nrStood ? 'NR ⚠' : 'NR'}
    </button>
  );
  const dspPart = r ? (
    <>
      <span className="seg" role="radiogroup" aria-label="AGC">
        {AGCS.map(([a, n]) => {
          const on = (r.params?.agc?.speed ?? RxAgc.MEDIUM) === a;
          const has = C.hasAgc(caps, a);
          return (
            <button
              key={a}
              role="radio"
              aria-checked={on}
              className={on ? 'on' : ''}
              disabled={!has}
              title={has ? undefined : C.noAgc(caps, n)}
              onClick={() => update({ agc: { speed: a, gainDb: r.params?.agc?.gainDb } as never })}
            >
              {n}
            </button>
          );
        })}
      </span>
      {caps.blanker && <Blanker r={r} update={update} nb2={caps.nb2} />}
      <OthrControl r={r} update={update} />
      {!remote && <Notches r={r} />}
      <Squelch r={r} snr={snr} update={update} />
      <span className="nr">
        {nrButton}
        <input
          type="range"
          min={0}
          max={1}
          step={0.05}
          value={r.params?.nr?.strength ?? 1}
          disabled={!r.params?.nr?.enabled}
          aria-label="Noise reduction strength"
          title={`Strength ${Math.round((r.params?.nr?.strength ?? 1) * 100)}%`}
          onChange={(e) => update({ nr: { enabled: true, strength: Number(e.target.value), model: r.params?.nr?.model ?? 0 } as never })}
        />
      </span>
      {/* (diversity pairs two radios: not a receiver on a box or a USB SDR; one on another HL2 pairs that radio with its own partner) */}
      {!remote && !r.kiwi && (!r.usbRx || usbPairable(r.usbRx.key)) && <DiversityToggle r={r} />}
      <DecodeButton rx={r.receiverId} />
      <TranscribeButton rx={r.receiverId} />
    </>
  ) : null;
  // (silent: the volume at 0, or this receiver's own mute, as a decoder of a digital mode sets it; the button undoes
  // either)
  const rxMuted = !!r && !!mix[r.receiverId]?.mute;
  const silent = volume === 0 || rxMuted;
  const muteTap = () => {
    if (!r || !rxMuted) return set({ volume: vol.toggled(volume) });
    set({ mix: { ...mix, [r.receiverId]: { ...mix[r.receiverId]!, mute: false } }, ...(volume === 0 ? { volume: vol.toggled(volume) } : {}) });
  };
  const volPart = (
    <>
      <label className="st vol">
        <span className="st-l">Vol</span>
        <input type="range" min={0} max={1} step={0.01} value={volume} onChange={(e) => set({ volume: Number(e.target.value) })} aria-label="Volume" />
      </label>
      <button
        type="button"
        className={`btn rx-mute ${silent ? 'on' : ''}`}
        aria-pressed={silent}
        title={rxMuted ? 'This receiver is muted (a digital mode’s decoder mutes it while it runs): click to hear it' : volume === 0 ? 'Muted (the volume at 0): click to bring the volume back' : 'Mute the receive audio (click again: the volume back)'}
        onClick={muteTap}
      >
        {silent ? 'Muted' : 'Mute'}
      </button>
    </>
  );
  const audioPart = r ? (
    <>
      <button className={`btn ${audioUp ? 'on' : ''}`} aria-expanded={audioUp} title="EQ, AGC settings, manual gain" onClick={() => setAudioPanel(!audioUp)}>
        Tone…
      </button>
      <DeviceSelect kind="output" label="Out" rx={r.receiverId} />
      <label className="st">
        <span className="st-l">Audio</span>
        <select
          value={codec}
          onChange={(e) => {
            const c = e.target.value as typeof codec;
            set({ codec: c });
            // (a receiver whose decoder wants lossless audio keeps it)
            const decs = useStore.getState().decoders;
            for (const id of ids) send({ case: 'audioSubscribe', value: { ...codecSub(codecFor(c, decs[id])), receiverId: id } } as never);
          }}
        >
          <option value="opus">Opus</option>
          <option value="pcm48">PCM 48 k</option>
          <option value="pcm24">PCM 24 k</option>
          <option value="pcm12">PCM 12 k</option>
        </select>
        {st && (
          <span className="st-v dim">
            {st.codec === Codec.OPUS ? `${st.opusBps / 1000} kb/s` : `${st.sampleRate / 1000} kHz`}
            {audioOn && ` · ${Math.round(buffered * 1000)} ms`}
          </span>
        )}
      </label>
      {volPart}
    </>
  ) : null;
  const tone = r && audioPanel && <RxAudioPanel p={r.params} update={update} rate={st?.sampleRate || 48000} id={r.receiverId} />;
  const cwDec = r && r.params?.cwDecode && (mode === Mode.CWU || mode === Mode.CWL) && <CwDecoded r={r} />;
  const remove = r && (
    <button className="btn" onClick={() => send({ case: 'receiverDelete', value: { receiverId: r.receiverId } } as never)} title={`Remove receiver ${V.letter(ids, r.receiverId)} (the active one)`}>
      Remove {V.letter(ids, r.receiverId)}
    </button>
  );
  // (the pad's barrel that's out, over its buttons)
  const sq = r?.params?.squelch;
  const setSql = (x: { on?: boolean; snrDb?: number }) => update({ squelch: { on: x.on ?? !!sq?.on, snrDb: x.snrDb ?? sq?.snrDb ?? 10, hangMs: sq?.hangMs ?? 500 } as never });
  const turnPart =
    !r || turn === null ? null : turn === 'zoom' ? (
      <ZoomTurn key="zoom" rx={r.receiverId} />
    ) : turn === 'filter' ? (
      <Turn
        key="filter"
        name="Filter"
        list={widths(mode, caps.maxWidthHz)}
        value={awidth}
        text={fmtWidth}
        apply={(w) => {
          const [l, h] = passbandFor(mode, w);
          update({ lowHz: l, highHz: h });
        }}
      />
    ) : turn === 'vol' ? (
      <Turn key="vol" name="Vol" list={VOLS} value={Math.round(volume * 100)} text={String} every={2} notch={30} apply={(v) => set({ volume: v / 100 })}>
        <button type="button" className={`btn ${silent ? 'on' : ''}`} aria-pressed={silent} onClick={muteTap}>
          Mute
        </button>
      </Turn>
    ) : turn === 'sql' && mode !== Mode.RADE ? (
      <Turn key="sql" name="SQL" list={SQLS} value={sq?.snrDb ?? 10} text={(v) => `${v} dB`} every={5} notch={14} off={sq?.on ? undefined : 'Off'} apply={(v) => setSql({ on: true, snrDb: v })}>
        <button type="button" className={`btn ${sq?.on ? 'on' : ''}`} aria-pressed={!!sq?.on} onClick={() => setSql({ on: !sq?.on })}>
          {sq?.on ? 'On' : 'Off'}
        </button>
      </Turn>
    ) : turn === 'drive' && canTx ? (
      <Slot id="pad-drive" className="pad-tx" />
    ) : null;
  // (each goes where the dock, or a phone's sheet, is showing it)
  return (
    <>
      <InPanel id="meter">
        <MeterPanel />
      </InPanel>
      <InPanel id="vfo">
        <section className="rxstrip rxp rxp-vfo" aria-label="VFO">
          <VfoPair ids={ids} sel={sel} />
          {dialPart}
        </section>
      </InPanel>
      <InPanel id="mode">
        {modePart && (
          <section className="rxstrip rxp" aria-label="Mode">
            {modePart}
            {cwDec}
          </section>
        )}
      </InPanel>
      <InPanel id="tuning">
        {r && (
          <section className="rxstrip rxp" aria-label="Tuning">
            {tunePart}
          </section>
        )}
      </InPanel>
      <InPanel id="rxfilter">
        <RxFilterPanel />
      </InPanel>
      <InPanel id="skimmer">
        <SkimmerPanel />
      </InPanel>
      <InPanel id="rxdsp">
        {dspPart && (
          <section className="rxstrip rxp" aria-label="Receiver DSP">
            {dspPart}
          </section>
        )}
      </InPanel>
      <InPanel id="rxaudio">
        <section className="rxstrip rxp" aria-label="Receive audio">
          {audioPart}
          <Mixer />
          {/* (the receivers: another, anywhere, or the active one gone) */}
          <div className="rxp-foot">
            {remove}
            <AddRxButton />
          </div>
        </section>
      </InPanel>
      <InPanel id="rade">
        <RadePanel />
      </InPanel>
      <InPanel id="rxtone">
        {tone && (
          <section className="rxstrip rxp" aria-label="Receive EQ and AGC">
            {tone}
          </section>
        )}
      </InPanel>
      {/* (a phone's pad: what's used while listening, and for getting on the air. Its last places are the transmitter's:
          Transmit.tsx) */}
      <InPanel id="pad">
        {r && (
          <section className="rxstrip pad" aria-label="Pad">
            <div className="pad-head">
              {ids.length > 1 && <PadAB ids={ids} sel={r.receiverId} />}
              <FrequencyDisplay id={r.receiverId} hz={Number(r.params?.freqMhz ?? 0n) / 1000} />
              <PadSignal id={r.receiverId} hz={vfo.rxHz(r.params)} remote={remote} />
              <Pick
                label="Mode"
                text={MODES.find(([m]) => m === mode)?.[1] ?? ''}
                value={mode}
                options={MODES.map(([m, n]) => ({ v: m, text: n, off: !C.hasMode(caps, m) }))}
                onChange={(v) => update(modeParams(Number(v) as Mode, width, caps.maxWidthHz))}
              />
              <PadStep mode={mode} />
            </div>
            <Drum id={r.receiverId} />
            {mode === Mode.RADE && <RadeReadout rx={r.receiverId} />}
            {cwDec}
            {turnPart ?? (
              <Pages names={['Listen', 'Transmit', 'VFO']}>
                {[
                  <>
                    <Opener id="zoom" name="Zoom" value={Pad.spanText(span)} />
                    <Opener id="filter" name="Filter" value={fmtWidth(awidth)} on={fitted} />
                    <Opener id="vol" name="Vol" value={silent ? 'Mute' : `${Math.round(volume * 100)}`} />
                    {mode === Mode.RADE ? <Squelch r={r} snr={snr} update={update} /> : <Opener id="sql" name="SQL" value={sq?.on ? `${sq.snrDb} dB` : 'Off'} on={!!sq?.on} />}
                    {nrButton}
                    {caps.blanker && <Blanker r={r} update={update} nb2={caps.nb2} />}
                  </>,
                  <Slot id="pad-tx" className="pad-tx" />,
                  <>
                    <VfoPair ids={ids} sel={sel} />
                    {!remote && <Notches r={r} />}
                  </>,
                ]}
              </Pages>
            )}
          </section>
        )}
        {!r && (
          <section className="rxstrip pad pad-none" aria-label="Pad">
            <span className="st-v">No receiver here</span>
            <AddRxButton />
          </section>
        )}
      </InPanel>
    </>
  );
}
