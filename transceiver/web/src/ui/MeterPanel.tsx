// The Meter panel: a front-panel needle meter. On receive it reads the selected receiver's signal on the S-scale
// (S9 = −73 dBm on HF, −93 above 30 MHz); keyed, it swings to the transmit scale under it, reading what's chosen
// there (power, SWR, ALC, compression or the mic). A second needle holds the peak for 2 s. Under the face, every
// transmit reading (a click puts the needle on it) and the options. With a linear amplifier in line, power reads on
// two needles over one log scale: the amplifier's output, and the radio's drive on a shorter one (the gap between
// them is the amplifier's gain).

import { useMemo, useRef, useState } from 'react';
import * as A from '../engine/analog';
import * as cal from '../engine/calib';
import { PeakHold } from '../engine/meters';
import * as S from '../engine/smeter';
import * as V from '../engine/vfos';
import * as vfo from '../engine/vfo';
import { useStore } from '../store';
import { inLine } from '../engine/amp';
import type { TxStatus } from '../wire/gen/control_pb';

const pts = (p: A.Pt[]) => p.map((q) => `${q.x.toFixed(1)},${q.y.toFixed(1)}`).join(' ');
const arc = (r: number, f0: number, f1: number, n = 40) => Array.from({ length: n + 1 }, (_, i) => A.along(S.pivot, S.angle(f0 + ((f1 - f0) * i) / n), r));

const TX_NAMES: Record<S.TxShow, string> = { pwr: 'PWR', swr: 'SWR', alc: 'ALC', comp: 'COMP', mic: 'MIC' };
const TX_TITLES: Record<S.TxShow, string> = {
  pwr: 'Output power (PEP), on a square-root scale as a needle meter reads it; the radio’s limit is where the scale turns amber. With a linear amplifier in line: its output on the long needle and the radio’s drive on the short one, over a log scale in watts (the gap between them is its gain); amber from its rated output, red past the most it should give',
  swr: 'SWR while power goes out: amber where power backs off, red where transmit stops',
  alc: 'ALC: the gain reduction holding the peaks at full drive. A few dB is normal',
  comp: 'Compressor: its gain reduction. 5–10 dB is typical for SSB',
  mic: 'Microphone level after the mic gain (dBFS): peaks near −10 are right, near 0 it clips',
};

/** The face: the S-scale outside, the transmit scale inside (the one in use lit), and their names. */
function Face({ tx, keyed }: { tx: S.TxScale; keyed: boolean }) {
  const key = JSON.stringify([tx.name, tx.ticks, tx.zones, tx.marks]);
  return useMemo(
    () => {
      const R = S.MF.R;
      const R2 = S.MF.R2;
      return (
        <>
          <g className={`mp-scale-s ${keyed ? 'off' : ''}`}>
            <polyline className="mp-arc" points={pts(arc(R, 0, S.S9_AT))} />
            <polyline className="mp-arc over" points={pts(arc(R, S.S9_AT, 1))} />
            {S.S_TICKS.map((t) => {
              const o = A.along(S.pivot, S.angle(t.at), R);
              const i = A.along(S.pivot, S.angle(t.at), R + (t.major ? 8 : 4));
              const l = A.along(S.pivot, S.angle(t.at), R + 15);
              return (
                <g key={t.at} className={t.over ? 'over' : ''}>
                  <line className="mp-tick" x1={o.x} y1={o.y} x2={i.x} y2={i.y} />
                  {t.label && (
                    <text className="mp-num" x={l.x} y={l.y} textAnchor="middle" dominantBaseline="middle">
                      {t.label}
                    </text>
                  )}
                </g>
              );
            })}
            {(() => {
              const p = A.along(S.pivot, S.angle(0) + 3.2, R + 6);
              return (
                <text className="mp-name" x={p.x} y={p.y} textAnchor="middle" dominantBaseline="middle">
                  S
                </text>
              );
            })()}
          </g>
          <g className={`mp-scale-tx ${keyed ? '' : 'off'}`}>
            {tx.zones.map((z, i) => (
              <polyline key={i} className={`mp-zone ${z.level}`} points={pts(arc(R2 + 3, z.from, z.to, 16))} />
            ))}
            <polyline className="mp-arc" points={pts(arc(R2, 0, 1))} />
            {(tx.marks ?? []).map((m) => {
              // (a small triangle on the arc, pointing in)
              const a = S.angle(m.at);
              const p = A.along(S.pivot, a, R2 + 1);
              const l = A.along(S.pivot, a + 1.6, R2 + 8);
              const r = A.along(S.pivot, a - 1.6, R2 + 8);
              return (
                <polygon key={m.at} className="mp-mark" points={pts([p, l, r])}>
                  <title>{m.title}</title>
                </polygon>
              );
            })}
            {tx.ticks.map((t) => {
              const o = A.along(S.pivot, S.angle(t.at), R2);
              const i = A.along(S.pivot, S.angle(t.at), R2 - (t.label ? 6 : 3.5));
              const l = A.along(S.pivot, S.angle(t.at), R2 - 14);
              return (
                <g key={t.at}>
                  <line className="mp-tick" x1={o.x} y1={o.y} x2={i.x} y2={i.y} />
                  {t.label && (
                    <text className="mp-num" x={l.x} y={l.y} textAnchor="middle" dominantBaseline="middle">
                      {t.label}
                    </text>
                  )}
                </g>
              );
            })}
            {(() => {
              const p = A.along(S.pivot, S.angle(0) + 6, R2 - 2);
              return (
                <text className="mp-name" x={p.x} y={p.y} textAnchor="middle" dominantBaseline="middle">
                  {tx.name}
                </text>
              );
            })()}
          </g>
        </>
      );
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [key, keyed],
  );
}

export function MeterPanel() {
  const opts = useStore((s) => s.smeter);
  const set = useStore((s) => s.set);
  const sel = useStore((s) => s.selectedRx);
  const receivers = useStore((s) => s.receivers);
  const db = useStore((s) => (sel !== null ? s.signal[sel] : undefined));
  const st = S.useTxNow((s) => s.st);
  const radio = useStore((s) => s.radios.find((x) => x.radioId === s.bound));
  const amp = inLine(st, radio);
  const r = sel !== null ? receivers[sel] : undefined;
  const ids = Object.keys(receivers).map(Number);
  return (
    <MeterView
      opts={opts}
      onOpts={(p) => set({ smeter: { ...opts, ...p } })}
      rx={r ? { key: String(r.receiverId), letter: V.letter(ids, r.receiverId), hz: vfo.rxHz(r.params) } : null}
      db={db}
      st={st}
      amp={amp}
    />
  );
}

/** The meter itself, from what it shows (the panel reads it from the store). */
export function MeterView({
  opts,
  onOpts,
  rx,
  db,
  st,
  amp = null,
}: {
  opts: S.MeterOpts;
  onOpts: (p: Partial<S.MeterOpts>) => void;
  rx: { key: string; letter: string; hz: number } | null;
  db: number | undefined;
  st: TxStatus | null;
  /** A linear amplifier in line: power on two needles. */
  amp?: S.AmpIn | null;
}) {
  const [more, setMore] = useState(false);
  const peaks = useRef(new Map<string, PeakHold>());
  const put = onOpts;

  const keyed = !!st?.keyed;
  const hz = rx?.hz ?? 0;
  const v = db ?? NaN;
  const has = Number.isFinite(v);
  const tx = S.txScale(opts.tx, st, keyed, amp);
  const frac = keyed ? tx.frac : has ? cal.meterFraction(v, hz) : 0;
  // (a peak for each thing the needle reads: a change of receiver, or to transmit, starts afresh)
  const which = keyed ? `tx:${opts.tx}${tx.frac2 !== undefined ? ':amp' : ''}` : `rx:${rx?.key}`;
  let hold = peaks.current.get(which);
  if (!hold) {
    hold = new PeakHold(S.PEAK_HOLD_MS, S.PEAK_FALL);
    peaks.current.set(which, hold);
  }
  const peak = hold.update(frac, performance.now());
  const level = keyed ? S.levelOf(tx) : '';
  const s = cal.sUnits(v, hz);
  const rot = (f: number) => ({ transform: `rotate(${90 - S.angle(f)}deg)`, transformOrigin: `${S.pivot.x}px ${S.pivot.y}px` });
  const needle = (cls: string, f: number, len = S.MF.R + 12) => (
    <g className={cls} style={rot(f)}>
      <line x1={S.pivot.x} y1={S.pivot.y - S.MF.D - 4} x2={S.pivot.x} y2={S.pivot.y - len} />
    </g>
  );
  const twin = keyed && tx.frac2 !== undefined;
  const H = S.MF.H;
  return (
    <section className="txpanel meterp" aria-label="Meter">
      <div
        className={`mp mp-${opts.face} ${keyed ? 'keyed' : ''} ${level}`}
        role="meter"
        aria-label={keyed ? TX_NAMES[opts.tx] : 'Signal'}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(frac * 100)}
        aria-valuetext={keyed ? tx.text : has ? `${s.label}, ${v.toFixed(0)} dBm` : 'no signal'}
        title={keyed ? TX_TITLES[opts.tx] : 'Signal in the selected receiver’s passband: S-units (S9 = −73 dBm on HF, −93 dBm above 30 MHz; 6 dB a unit) and dBm at the antenna'}
      >
        <svg viewBox={`0 0 ${S.MF.W} ${H}`} style={{ ['--mp-ms' as string]: `${S.SPEED_MS[opts.speed]}ms` }} aria-hidden>
          <rect className="mp-bg" x={0} y={0} width={S.MF.W} height={H} />
          <Face tx={tx} keyed={keyed} />
          {opts.peak && peak > frac + 0.004 && needle('mp-needle peak', peak)}
          {twin && needle('mp-needle drive', tx.frac2!, S.MF.R2 - 2)}
          {needle(`mp-needle${twin ? ' out' : ''}`, frac)}
          <rect className="mp-band" x={0} y={H - 32} width={S.MF.W} height={32} />
          <text className="mp-read big" x={12} y={H - 11}>
            {keyed ? tx.text : has ? s.label : 'S--'}
          </text>
          {twin ? (
            <text className="mp-read" x={S.MF.W / 2 - 4} y={H - 11} textAnchor="middle">
              <tspan className="mp-read-drive">{tx.sub}</tspan>
            </text>
          ) : (
            <text className="mp-read" x={S.MF.W / 2 - 4} y={H - 11} textAnchor="middle">
              {keyed ? (opts.tx === 'pwr' ? `SWR ${S.txScale('swr', st, keyed).text}` : `PO ${S.txScale('pwr', st, keyed, amp).text}`) : has ? `${v.toFixed(1)} dBm` : '--- dBm'}
            </text>
          )}
          <g className={`mp-txlamp ${keyed ? 'on' : ''}`}>
            <rect x={S.MF.W - 46} y={H - 25} width={36} height={17} rx={3} />
            <text x={S.MF.W - 28} y={H - 12.5} textAnchor="middle">
              {keyed ? 'TX' : rx ? `RX ${rx.letter}` : 'RX'}
            </text>
          </g>
        </svg>
      </div>
      <div className="mp-tx" role="radiogroup" aria-label="The needle on transmit">
        {S.TX_SHOWS.map((k) => {
          const t = S.txScale(k, st, keyed, amp);
          const lv = keyed ? S.levelOf(t) : '';
          return (
            <button
              key={k}
              role="radio"
              aria-checked={opts.tx === k}
              className={`mp-chip ${opts.tx === k ? 'on' : ''} ${lv}`}
              title={`${TX_TITLES[k]}${keyed ? ` (${t.text})` : ''}. Click: the needle reads it while transmitting`}
              onClick={() => put({ tx: k })}
            >
              <span className="mtr-l">{TX_NAMES[k]}</span>
              <span className="mtr-v">{keyed || k === 'mic' ? t.short : '—'}</span>
            </button>
          );
        })}
        <button className={`btn mp-more ${more ? 'on' : ''}`} aria-expanded={more} title="The meter's options" onClick={() => setMore(!more)}>
          ⋯
        </button>
      </div>
      {more && (
        <div className="mp-opts">
          <label className="dec-check" title="A second needle holds the highest reading for 2 seconds, then falls back">
            <input type="checkbox" checked={opts.peak} onChange={(e) => put({ peak: e.target.checked })} />
            Peak hold (2 s)
          </label>
          <span className="st" title="How quickly the needle follows: Fast for CW and data, Slow for a steadier needle on SSB">
            <span className="st-l">Needle</span>
            <span className="seg" role="radiogroup" aria-label="Needle speed">
              {(['fast', 'normal', 'slow'] as const).map((k) => (
                <button key={k} role="radio" aria-checked={opts.speed === k} className={opts.speed === k ? 'on' : ''} onClick={() => put({ speed: k })}>
                  {k === 'fast' ? 'Fast' : k === 'normal' ? 'Normal' : 'Slow'}
                </button>
              ))}
            </span>
          </span>
          <span className="st" title="The meter's face: dark, lit from behind like a classic rig's, or white">
            <span className="st-l">Face</span>
            <span className="seg" role="radiogroup" aria-label="Face">
              {(['dark', 'lamp', 'paper'] as const).map((k) => (
                <button key={k} role="radio" aria-checked={opts.face === k} className={opts.face === k ? 'on' : ''} onClick={() => put({ face: k })}>
                  {k === 'dark' ? 'Dark' : k === 'lamp' ? 'Lamp' : 'Paper'}
                </button>
              ))}
            </span>
          </span>
          <label className="dec-check" title="The VFO's bar meter shown as well as this one (it's always there while this panel is hidden)">
            <input type="checkbox" checked={opts.vfoBar} onChange={(e) => put({ vfoBar: e.target.checked })} />
            Bar meter in the VFO
          </label>
        </div>
      )}
    </section>
  );
}
