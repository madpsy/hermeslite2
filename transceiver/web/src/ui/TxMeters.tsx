import { swrText } from '../engine/swr';
import { useRef } from 'react';
import type { TxStatus } from '../wire/gen/control_pb';
import { ampOut, PeakHold, powerScale, SWR_FULL, swrPos } from '../engine/meters';
import { toggleMeterStyle, useStore } from '../store';
import { CrossNeedle } from './AnalogMeters';
import { limits, rated, through } from '../engine/acom';

interface Zone {
  from: number; // scale fraction
  to: number;
  level: 'warn' | 'alarm';
}

interface BarProps {
  label: string;
  /** 0..1 */
  pos: number;
  peak: number;
  text: string;
  ticks: { at: number; label: string }[];
  zones?: Zone[];
  /** Where a limit sits (a line across the bar), e.g. the power ceiling. */
  mark?: number;
  title: string;
  live: boolean;
}

export function Bar({ label, pos, peak, text, ticks, zones = [], mark, title, live }: BarProps) {
  const level = zones.find((z) => pos > z.from && pos <= z.to + 1e-9)?.level ?? (zones.some((z) => z.level === 'alarm' && pos > z.to) ? 'alarm' : '');
  return (
    <div className={`mtr ${level} ${live ? 'live' : ''}`} title={title} role="meter" aria-label={label} aria-valuenow={Math.round(pos * 100)} aria-valuemin={0} aria-valuemax={100} aria-valuetext={text}>
      <span className="mtr-l">{label}</span>
      <span className="mtr-bar">
        <span className="mtr-track">
          {zones.map((z, i) => (
            <span key={i} className={`mtr-zone ${z.level}`} style={{ left: `${z.from * 100}%`, width: `${(z.to - z.from) * 100}%` }} />
          ))}
          <span className="mtr-fill" style={{ transform: `scaleX(${Math.max(0, Math.min(1, pos))})` }} />
          {peak > 0.002 && <span className="mtr-peak" style={{ left: `calc(${Math.min(1, peak) * 100}% - 1px)` }} />}
          {mark !== undefined && <span className="mtr-mark" style={{ left: `${mark * 100}%` }} />}
        </span>
        <span className="mtr-ticks" aria-hidden>
          {ticks.map((t) => (
            <span key={t.at} style={{ left: `${t.at * 100}%` }}>
              <i />
              <b>{t.label}</b>
            </span>
          ))}
        </span>
      </span>
      <span className="mtr-v">{text}</span>
    </div>
  );
}

/** An amplifier's scale: to `max`, ticks at a round step. */
export function acomScale(max: number): { full: number; ticks: number[] } {
  const step = max > 1000 ? 500 : max > 400 ? 200 : max > 150 ? 50 : 25;
  const ticks: number[] = [];
  for (let t = 0; t <= max + 1e-9; t += step) ticks.push(t);
  return { full: max, ticks };
}

export const fmtW = (w: number) => (w < 10 ? w.toFixed(2) : w.toFixed(1));

/**
 * The transmit meters, in the order that matters on air: output power, SWR, ALC, compression and the mic level,
 * each with a peak marker, its limits and a fixed-width reading. A grid that keeps two columns on a phone.
 */
/** The noise gate's reading: its detector's level (dBFS), the gain it applied (dB; null: the chain isn't running,
 * the page's own detector), open, and its threshold. */
export interface GateReading {
  level: number;
  db: number | null;
  open: boolean;
  threshold: number;
}

export function TxMeters({ st, keyed, gate }: { st: TxStatus | undefined; keyed: boolean; gate?: GateReading | null }) {
  const peaks = useRef<Record<string, PeakHold>>({});
  const now = performance.now();
  const peak = (k: string, pos: number) => (peaks.current[k] ??= new PeakHold()).update(keyed ? pos : 0, now);

  const maxW = st?.maxPowerW || 5;
  const ps = powerScale(maxW);
  const fwd = st?.fwdW ?? 0;
  const rev = st?.revW ?? 0;
  const pwrPos = fwd / ps.full;

  // SWR only means something with power going out.
  // (an ACOM transmitting: its SWR, the antenna's; the radio's bridge sees only the amplifier's input)
  const thru = through(st);
  const swr = thru ? (thru.fwdW >= 1 && thru.swr >= 1 ? thru.swr : undefined) : st?.swr !== undefined && fwd > 0.05 ? st.swr : undefined;
  const bo = st?.swrBackoff || 2;
  const trip = st?.swrTrip || 3;
  const sPos = swr !== undefined ? swrPos(swr) : 0;

  const alc = Math.max(0, -(st?.alcDb ?? 0));
  const comp = Math.max(0, -(st?.compressorDb ?? 0));
  // The mic reading means something only while the chain runs (keyed or rehearsing).
  const mic = st && (keyed || st.rehearse) ? st.micDbfs : -120;
  const micPos = Math.max(0, Math.min(1, (mic + 40) / 40));

  const analog = useStore((x) => x.meterStyle) === 'analog';
  // A linear amplifier after the radio (its settings, in Radios): an ACOM's output as it measures it, while its link is
  // up; else the radio's power times the gain set.
  const radio = useStore((x) => x.radios.find((r) => r.radioId === x.bound));
  const acom = st?.acom?.link === 'up' ? st.acom : undefined;
  // (an ACOM: its rated output marked, the scale to the most it should give, amber between)
  const lim = acom ? limits(acom.model) : null;
  const acomMax = acom ? lim?.fwd || rated(acom.model) : 0;
  const amp = !acom && radio?.ampOn && radio.ampGainDb > 0 ? radio.ampGainDb : 0;
  const linMax = acom ? acomMax || 1000 : ampOut(maxW, amp);
  const lin = acom ? acom.fwdW : ampOut(fwd, amp);
  const ls = lim ? acomScale(lim.fwdMax) : powerScale(linMax);
  const linPos = lin / ls.full;
  const linBar = (amp > 0 || !!acom) && (
    <Bar
      label="LIN"
      pos={linPos}
      peak={peak('lin', linPos)}
      text={`${Math.round(lin)} W`}
      ticks={ls.ticks.map((t) => ({ at: t / ls.full, label: String(t) }))}
      zones={[{ from: linMax / ls.full, to: 1, level: 'warn' }]}
      mark={linMax / ls.full}
      title={
        acom
          ? `The ${acom.model}'s output as it measures it: ${Math.round(lin)} W forward, ${Math.round(acom.revW)} W reflected${acom.swr > 0 ? `, SWR ${acom.swr.toFixed(2)}` : ''} (${acom.modeName}${acom.band ? `, ${acom.band}` : ''})`
          : `The linear amplifier's output: the radio's ${fmtW(fwd)} W with its ${amp} dB of gain (×${(10 ** (amp / 10)).toFixed(1)}), about ${Math.round(lin)} W. An estimate: an amplifier near its limit gives less (its gain is set in Radios)`
      }
      live={keyed}
    />
  );
  const gatePos = gate ? Math.max(0, Math.min(1, (gate.level + 80) / 80)) : 0;
  return (
    <div className={`txmeters ${keyed ? 'keyed' : ''}`}>
      {analog && (
        <div
          className={`mtr-cn ${keyed ? 'live' : ''} ${swr !== undefined && swr >= trip ? 'alarm' : swr !== undefined && swr >= bo ? 'warn' : ''}`}
          role="meter"
          aria-label="Power and SWR"
          aria-valuenow={Math.round(fwd * 100) / 100}
          aria-valuemin={0}
          aria-valuemax={ps.full}
          aria-valuetext={`${fmtW(fwd)} W, SWR ${swr !== undefined ? swrText(swr) : 'none'}`}
          tabIndex={0}
          onClick={toggleMeterStyle}
          onKeyDown={(e) => (e.key === 'Enter' || e.key === ' ') && (e.preventDefault(), toggleMeterStyle())}
          title={`Cross-needle: forward power (PEP) on the left needle, reflected on the right; where they cross reads the SWR. ${fmtW(fwd)} W forward, ${fmtW(rev)} W reflected. Click: bar meters`}
        >
          <CrossNeedle fwd={fwd} rev={rev} full={ps.full} ticks={ps.ticks} keyed={keyed} />
          <span className="mtr-cn-read">
            <span className="mtr-l">PWR</span> <span className="mtr-v">{`${fmtW(fwd)} W`}</span> <span className="mtr-l">SWR</span>{' '}
            <span className="mtr-v">{swr !== undefined ? `${swrText(swr)}:1` : '—'}</span>
          </span>
        </div>
      )}
      {analog && linBar}
      {!analog && (
        <>
      <Bar
        label="PWR"
        pos={pwrPos}
        peak={peak('pwr', pwrPos)}
        text={`${fmtW(fwd)} W`}
        ticks={ps.ticks.map((t) => ({ at: t / ps.full, label: String(t) }))}
        zones={[{ from: maxW / ps.full, to: 1, level: 'warn' }]}
        mark={maxW / ps.full}
        title={`Peak envelope power (PEP, held 0.3 s) ${fmtW(fwd)} W; the limit is ${maxW} W, above it power backs off. On two tones the average is about half the PEP`}
        live={keyed}
      />
      {linBar}
      <Bar
        label="SWR"
        pos={sPos}
        peak={peak('swr', sPos)}
        text={swr !== undefined ? `${swrText(swr)}:1` : '—'}
        ticks={[1, 1.5, 2, 3, SWR_FULL].map((v) => ({ at: swrPos(v), label: String(v) }))}
        zones={[
          { from: swrPos(bo), to: swrPos(trip), level: 'warn' },
          { from: swrPos(trip), to: 1, level: 'alarm' },
        ]}
        title={`SWR ${swr !== undefined ? swrText(swr) : '—'}, reflected ${fmtW(rev)} W. Power backs off above ${bo}:1 and TX stops at ${trip}:1`}
        live={keyed}
      />
        </>
      )}
      <Bar
        label="ALC"
        pos={alc / 10}
        peak={peak('alc', alc / 10)}
        text={`${alc.toFixed(1)} dB`}
        ticks={[0, 3, 6, 10].map((v) => ({ at: v / 10, label: String(v) }))}
        zones={[{ from: 0.6, to: 1, level: 'warn' }]}
        title={`ALC: ${alc.toFixed(1)} dB of gain reduction holding the peaks at full drive. A few dB is normal; much more and the audio is too hot`}
        live={keyed}
      />
      <Bar
        label="COMP"
        pos={comp / 20}
        peak={peak('comp', comp / 20)}
        text={`${comp.toFixed(1)} dB`}
        ticks={[0, 5, 10, 15, 20].map((v) => ({ at: v / 20, label: String(v) }))}
        zones={[{ from: 0.75, to: 1, level: 'warn' }]}
        title={`Compressor: ${comp.toFixed(1)} dB of gain reduction. 5–10 dB is typical for SSB`}
        live={keyed}
      />
      {st?.settings?.audio?.cfc?.on && (
        <Bar
          label="CFC"
          pos={Math.max(0, st.cfcDb) / 16}
          peak={peak('cfc', Math.max(0, st.cfcDb) / 16)}
          text={`${(st.cfcDb ?? 0).toFixed(1)} dB`}
          ticks={[0, 4, 8, 12, 16].map((v) => ({ at: v / 16, label: String(v) }))}
          title={`Multiband compressor (CFC): the voice's loud parts raised ${(st.cfcDb ?? 0).toFixed(1)} dB on average (quiet ones more, up to the curve)`}
          live={keyed}
        />
      )}
      {gate && (
        <Bar
          label="GATE"
          pos={gatePos}
          peak={(peaks.current.gate ??= new PeakHold()).update(gatePos, now)}
          text={gate.open ? 'open' : gate.db === null ? 'closed' : `${gate.db.toFixed(0)} dB`}
          ticks={[-80, -60, -40, -20, 0].map((v) => ({ at: (v + 80) / 80, label: String(v) }))}
          mark={(gate.threshold + 80) / 80}
          title={`Noise gate ${gate.open ? 'open' : gate.db === null ? 'closed' : `closed: the audio turned down ${(-gate.db).toFixed(0)} dB`}. The voice band's level, ${gate.level > -100 ? gate.level.toFixed(1) : '—'} dBFS after the mic gain, against the threshold (the line, ${gate.threshold} dBFS)`}
          live={gate.open}
        />
      )}
      <Bar
        label="MIC"
        pos={micPos}
        peak={peak('mic', micPos)}
        text={mic > -100 ? `${mic.toFixed(1)} dB` : '—'}
        ticks={[-40, -30, -20, -10, 0].map((v) => ({ at: (v + 40) / 40, label: String(v) }))}
        zones={[
          { from: 34 / 40, to: 39 / 40, level: 'warn' },
          { from: 39 / 40, to: 1, level: 'alarm' },
        ]}
        title={`Microphone ${mic > -100 ? mic.toFixed(1) : '—'} dBFS after the mic gain: peaks near -10 are right, near 0 it clips`}
        live={keyed || mic > -100}
      />
    </div>
  );
}
