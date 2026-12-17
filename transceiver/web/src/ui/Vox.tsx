// VOX's settings and its meter: the mic's VOX level against the threshold (and anti-VOX's raised one), with the
// hang running down after the voice stops. Clicking (or dragging on) the meter sets the threshold. The meter
// itself (ThresholdMeter) is the noise gate's too.

import { winOf } from './winof';
import { useEffect, useRef } from 'react';
import { Num, Toggle } from './controls';
import { VOX_LIMITS, type Vox, type VoxSettings } from '../engine/vox';

const LO = VOX_LIMITS.thresholdDb[0];
const HI = VOX_LIMITS.thresholdDb[1];
const css = (v: string) => getComputedStyle(document.documentElement).getPropertyValue(v).trim();

export interface ThresholdMeterProps {
  /** The scale, dBFS. */
  lo: number;
  hi: number;
  /** The level now (read every frame), dBFS. */
  level: () => number;
  threshold: number;
  /** A second line, dashed (anti-VOX's raised threshold, the gate's closing point), or null. */
  dashed: () => number | null;
  /** Lit (keyed, open). */
  active: () => boolean;
  /** The strip along the bottom, 0..1 (the hang left, the gate's gain). */
  strip: () => number;
  set: (db: number) => void;
  /** The bar's colour while lit (a CSS variable; else the transmit red). */
  lit?: string;
  label: string;
  title: string;
}

/** A level against a threshold, drawn every frame; clicking (or dragging on) it sets the threshold. */
export function ThresholdMeter({ lo, hi, level, threshold, dashed, active, strip, set, lit = '--tx', label, title }: ThresholdMeterProps) {
  const ref = useRef<HTMLCanvasElement>(null);
  const live = useRef({ threshold, level, dashed, active, strip });
  live.current = { threshold, level, dashed, active, strip };
  useEffect(() => {
    const win = winOf(ref.current);
    let raf = 0;
    let shown = -120;
    const draw = () => {
      raf = win.requestAnimationFrame(draw);
      const c = ref.current;
      if (!c) return;
      const dpr = win.devicePixelRatio;
      const w = c.clientWidth;
      const h = c.clientHeight;
      if (c.width !== Math.round(w * dpr)) c.width = Math.round(w * dpr);
      if (c.height !== Math.round(h * dpr)) c.height = Math.round(h * dpr);
      const g = c.getContext('2d')!;
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      g.clearRect(0, 0, w, h);
      const x = (db: number) => ((Math.max(lo, Math.min(hi, db)) - lo) / (hi - lo)) * w;
      const l = live.current;
      // A meter's ballistics: instant rise, 20 dB/s fall.
      shown = Math.max(l.level(), shown - 20 / 60);
      g.fillStyle = css('--bg-0');
      g.fillRect(0, 0, w, h);
      g.fillStyle = css(l.active() ? lit : '--accent');
      g.globalAlpha = 0.85;
      g.fillRect(0, 3, x(shown), h - 8);
      g.globalAlpha = 1;
      const left = l.strip();
      if (left > 0) {
        g.fillStyle = css('--tx');
        g.fillRect(0, h - 3, left * w, 3);
      }
      const d = l.dashed();
      if (d !== null) {
        g.strokeStyle = css('--warn');
        g.setLineDash([3, 2]);
        g.beginPath();
        g.moveTo(Math.round(x(d)) + 0.5, 0);
        g.lineTo(Math.round(x(d)) + 0.5, h);
        g.stroke();
        g.setLineDash([]);
      }
      g.strokeStyle = css('--text-1');
      g.lineWidth = 2;
      g.beginPath();
      g.moveTo(Math.round(x(l.threshold)), 0);
      g.lineTo(Math.round(x(l.threshold)), h);
      g.stroke();
      g.lineWidth = 1;
    };
    raf = win.requestAnimationFrame(draw);
    return () => win.cancelAnimationFrame(raf);
  }, [lo, hi, lit]);
  const pick = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    const db = lo + ((e.clientX - r.left) / r.width) * (hi - lo);
    set(Math.round(Math.max(lo, Math.min(hi, db))));
  };
  return (
    <canvas
      ref={ref}
      className="voxmeter"
      role="slider"
      aria-label={label}
      aria-valuemin={lo}
      aria-valuemax={hi}
      aria-valuenow={threshold}
      title={title}
      onPointerDown={(e) => {
        e.currentTarget.setPointerCapture(e.pointerId);
        pick(e);
      }}
      onPointerMove={(e) => e.buttons && pick(e)}
    />
  );
}

function VoxMeter({ vox, level, s, set }: { vox: Vox; level: () => number; s: VoxSettings; set: (p: Partial<VoxSettings>) => void }) {
  return (
    <ThresholdMeter
      lo={LO}
      hi={HI}
      level={level}
      threshold={s.thresholdDb}
      dashed={() => (vox.threshold > s.thresholdDb + 0.5 ? vox.threshold : null)}
      active={() => vox.keyed}
      strip={() => vox.hangLeft(performance.now(), s)}
      set={(db) => set({ thresholdDb: db })}
      label="VOX threshold"
      title="The mic's level (red: keyed) against the threshold (white; dashed: raised by anti-VOX); the strip beneath is the hang running down. Click or drag to set the threshold."
    />
  );
}

export function VoxPanel({ s, set, vox, level, note, through }: { s: VoxSettings; set: (p: Partial<VoxSettings>) => void; vox: Vox; level: () => number; note: string; through: string }) {
  return (
    <div className="txrow voxrow" aria-label="VOX settings">
      <span className="pslabel">VOX</span>
      <VoxMeter vox={vox} level={level} s={s} set={set} />
      <Num label="Threshold" value={s.thresholdDb} min={LO} max={HI} step={1} unit="dBFS" title="Keys when the mic's level passes this" onChange={(v) => set({ thresholdDb: v })} />
      <Num label="Hang" value={s.hangMs} min={VOX_LIMITS.hangMs[0]} max={VOX_LIMITS.hangMs[1]} step={50} unit="ms" title="Stays keyed this long after the voice drops below the threshold (through the gaps between words)" onChange={(v) => set({ hangMs: v })} />
      <Num
        label="Lead"
        value={s.leadMs}
        min={VOX_LIMITS.leadMs[0]}
        max={VOX_LIMITS.leadMs[1]}
        step={20}
        unit="ms"
        title="Audio from just before the trigger goes out with it, so the first syllable isn't clipped (the over runs this much later)"
        onChange={(v) => set({ leadMs: v })}
      />
      <Toggle on={s.antiVox} label="Anti-VOX" title="The receiver's audio from the speaker raises the threshold, so the mic hearing it doesn't key the transmitter" onChange={(v) => set({ antiVox: v })} />
      {s.antiVox && (
        <Num
          label="Anti-VOX"
          value={s.antiVoxDb}
          min={VOX_LIMITS.antiVoxDb[0]}
          max={VOX_LIMITS.antiVoxDb[1]}
          step={1}
          unit="dB"
          title="How much of the speaker's level the mic is taken to hear: raise it if the receiver's audio still keys VOX"
          onChange={(v) => set({ antiVoxDb: v })}
        />
      )}
      {through && (
        <span className="st-l" title={`VOX hears the mic through ${through}, as it would go out: the room's noise ${through} takes out doesn't key it (and a level the closed gate holds down doesn't). The meter and the threshold are that level.`}>
          Hears it through {through}
        </span>
      )}
      {note && <span className="txreason">{note}</span>}
    </div>
  );
}
