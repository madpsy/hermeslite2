import { useRef } from 'react';
import type { TxStatus } from '../wire/gen/control_pb';
import { lines, range, tempRange, Trend, type TrendSample } from '../engine/trend';
import { swrText } from '../engine/swr';
import { antenna, limits } from '../engine/amp';
import { useStore } from '../store';

const W = 96;
const H = 22;

function Chart({ label, samples, k, y, now, unit, title, cls = '' }: { label: string; samples: TrendSample[]; k: 'pwr' | 'swr' | 'temp' | 'amp'; y: [number, number]; now: string; unit: string; title: string; cls?: string }) {
  return (
    <div className={`trend ${cls}`} title={title}>
      <span className="st-l">{label}</span>
      <svg width={W} height={H} viewBox={`0 0 ${W} ${H}`} aria-hidden>
        {lines(samples, k, W, H, y).map((p, i) => (
          <polyline key={i} points={p} />
        ))}
      </svg>
      <span className="st-v">
        {now}
        {now !== '—' && unit}
      </span>
    </div>
  );
}

const max = (v: number[]) => v.filter(Number.isFinite).reduce((a, b) => Math.max(a, b), -Infinity);
const min = (v: number[]) => v.filter(Number.isFinite).reduce((a, b) => Math.min(a, b), Infinity);

/** Power, SWR and the PA's temperature over the last 10 s of an over (the last over's, until the next begins; a key-up
 * under 2 s, VOX between words, doesn't end it). */
export function TxTrend({ st, keyed }: { st: TxStatus | null | undefined; keyed: boolean }) {
  const ratedW = useStore((x) => x.radios.find((r) => r.radioId === x.bound)?.ampRatedW ?? 0);
  const trend = useRef(new Trend());
  const seen = useRef<TxStatus | null | undefined>(undefined);
  // (a sample for each status from the server, not for each render)
  if (st && st !== seen.current) {
    seen.current = st;
    // (power and SWR at the antenna: an amplifier's while it transmits; its temperature (°C) while it answers)
    const a = antenna(st);
    trend.current.push(performance.now(), keyed, a.fwd, a.swr ?? NaN, st.tempC ?? NaN, st.amp?.link === 'up' && !st.amp.tempUnitUnknown && st.amp.tempC > 0 ? st.amp.tempC : NaN);
  }
  const s = trend.current.samples;
  // (still the same over through a short key-up: VOX between words)
  const live = trend.current.live(performance.now());
  const last = s[s.length - 1];
  const pw = s.map((x) => x.pwr);
  const sw = s.map((x) => x.swr);
  const tc = s.map((x) => x.temp);
  const ac = s.map((x) => x.amp);
  const acMin = min(ac);
  const acMax = max(ac);
  const ampName = st?.amp?.model || 'amplifier';
  const pwrTop = Math.max(st?.maxPowerW || 5, st?.amp?.link === 'up' ? limits(st.amp, ratedW).fwd : 0);
  const pwMax = max(pw);
  const swMax = max(sw);
  const bo = st?.swrBackoff || 2;
  const trip = st?.swrTrip || 3;
  const tMin = min(tc);
  const tMax = max(tc);
  const fmt = (v: number | undefined, d: number) => (v !== undefined && Number.isFinite(v) ? v.toFixed(d) : '—');
  const over = live ? 'this over' : 'the last over';
  return (
    <div className={`txtrend ${live ? 'live' : ''}`}>
      <Chart
        label="Pwr"
        samples={s}
        k="pwr"
        y={range(pw, 0, pwrTop)}
        now={fmt(last?.pwr, last && last.pwr < 10 ? 2 : 1)}
        unit=" W"
        cls="pwr"
        title={s.length ? `Forward power over the last 10 s of ${over}: highest ${fmt(pwMax, 2)} W` : 'Forward power over the last 10 s of an over (cleared as the next begins)'}
      />
      <Chart
        label="SWR"
        samples={s}
        k="swr"
        y={range(sw, 1, 2)}
        now={last && Number.isFinite(last.swr) ? swrText(last.swr) : '—'}
        unit=":1"
        cls={`swr ${swMax >= trip ? 'alarm' : swMax >= bo ? 'warn' : ''}`}
        title={Number.isFinite(swMax) ? `SWR over the last 10 s of ${over}: highest ${swrText(swMax)}:1` : 'SWR over the last 10 s of an over (read with power going out)'}
      />
      <Chart
        label="Temp"
        samples={s}
        k="temp"
        y={tempRange(tc)}
        now={fmt(last?.temp, 1)}
        unit=" °C"
        cls={`temp ${tMax >= 45 ? 'warn' : ''}`}
        title={Number.isFinite(tMax) ? `PA temperature over the last 10 s of ${over}: ${fmt(tMin, 1)} to ${fmt(tMax, 1)} °C` : "The PA's temperature over the last 10 s of an over"}
      />
      {Number.isFinite(acMax) && (
        <Chart
          label="Amp"
          samples={s}
          k="amp"
          y={tempRange(ac)}
          now={fmt(last?.amp, 0)}
          unit=" °C"
          cls={`temp ${acMax >= 70 ? 'warn' : ''}`}
          title={`The ${ampName}'s temperature over the last 10 s of ${over}: ${fmt(acMin, 0)} to ${fmt(acMax, 0)} °C`}
        />
      )}
    </div>
  );
}
