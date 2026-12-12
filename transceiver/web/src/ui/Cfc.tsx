import type { Cfc } from '../wire/gen/control_pb';
import { CfcView } from './CfcView';
import { Num, Toggle } from './controls';
import type { SpecSource } from './spectra';

type Pt = { hz: number; compressDb: number; postEqDb: number };
type C = { on: boolean; precompDb: number; postEq: boolean; postEqPreDb: number; points: Pt[] };

const DEFAULT_POINTS: Pt[] = [200, 1000, 2000, 3000, 4000].map((hz) => ({ hz, compressDb: 0, postEqDb: 0 }));

/** The multiband compressor (CFC) and its post-EQ: on, pre-compression, and per band point its frequency,
 * compression and post-EQ gain. */
export function CfcEditor({
  cfc,
  onChange,
  gains,
  sources,
  idle,
}: {
  cfc: Cfc | undefined;
  onChange: (c: C) => void;
  /** What it does at each frequency now (TxStatus.cfc_gains), or null while the chain isn't running. */
  gains: Uint8Array | null;
  sources: SpecSource[];
  idle: string;
}) {
  const cur: C = {
    on: cfc?.on ?? false,
    precompDb: cfc?.precompDb ?? 0,
    postEq: cfc?.postEq ?? false,
    postEqPreDb: cfc?.postEqPreDb ?? 0,
    points: cfc?.points?.length ? cfc.points.map((p) => ({ hz: p.hz, compressDb: p.compressDb, postEqDb: p.postEqDb })) : DEFAULT_POINTS,
  };
  const set = (x: Partial<C>) => onChange({ ...cur, ...x });
  const setPt = (i: number, x: Partial<Pt>) => set({ points: cur.points.map((p, j) => (j === i ? { ...p, ...x } : p)) });
  return (
    <fieldset className="cfc">
      <legend>
        <Toggle
          on={cur.on}
          label="CFC"
          title="Multiband compressor: each part of the voice raised by the pre-compression plus its band's compression, held at a ceiling, then the post-EQ (adds 43 ms of delay)"
          onChange={(v) => set({ on: v })}
        />
      </legend>
      <CfcView points={cur.points} preDb={cur.precompDb} eqDb={cur.postEq ? cur.postEqPreDb : null} on={cur.on} now={gains} sources={sources} idle={idle} />
      <Num label="Pre-comp" value={cur.precompDb} min={0} max={16} step={0.5} unit="dB" title="Raises every band before its ceiling: the overall amount" onChange={(v) => set({ precompDb: v })} />
      <Toggle on={cur.postEq} label="Post-EQ" title="Shape the compressed voice (the gains below), after the compressor" onChange={(v) => set({ postEq: v })} />
      <Num label="EQ gain" value={cur.postEqPreDb} min={-24} max={24} step={0.5} unit="dB" disabled={!cur.postEq} onChange={(v) => set({ postEqPreDb: v })} />
      <div className="cfc-pts" role="table" aria-label="CFC band points">
        <div className="cfc-row cfc-head" role="row">
          <span role="columnheader">Hz</span>
          <span role="columnheader">Comp dB</span>
          <span role="columnheader">EQ dB</span>
          <span />
        </div>
        {cur.points.map((p, i) => (
          <div className="cfc-row" role="row" key={i}>
            <input
              // (committed on Enter or leaving the box: the server keeps the points sorted, so sending each keystroke
              // would move the row being typed in)
              key={`${i}:${p.hz}`}
              className="numin"
              type="number"
              min={20}
              max={12000}
              step={10}
              defaultValue={p.hz}
              aria-label={`Point ${i + 1} frequency, Hz`}
              onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
              onBlur={(e) => {
                const v = Math.round(Number(e.target.value));
                if (v >= 20 && v <= 12000 && v !== p.hz) setPt(i, { hz: v });
                else e.target.value = String(p.hz);
              }}
            />
            <label className="cfc-sl" title={`${p.compressDb} dB`}>
              <input type="range" min={0} max={16} step={0.5} value={p.compressDb} aria-label={`Point ${i + 1} compression, dB`} onChange={(e) => setPt(i, { compressDb: Number(e.target.value) })} />
              <span className="st-v">{p.compressDb.toFixed(1)}</span>
            </label>
            <label className="cfc-sl" title={`${p.postEqDb} dB`}>
              <input
                type="range"
                min={-24}
                max={24}
                step={0.5}
                value={p.postEqDb}
                disabled={!cur.postEq}
                aria-label={`Point ${i + 1} post-EQ, dB`}
                onChange={(e) => setPt(i, { postEqDb: Number(e.target.value) })}
              />
              <span className="st-v">{p.postEqDb.toFixed(1)}</span>
            </label>
            <button className="btn" disabled={cur.points.length <= 1} aria-label={`Remove point ${i + 1}`} onClick={() => set({ points: cur.points.filter((_, j) => j !== i) })}>
              ✕
            </button>
          </div>
        ))}
        <div className="cfc-row">
          <button
            className="btn"
            disabled={cur.points.length >= 10}
            title="Add a point a quarter above the last"
            onClick={() => {
              const last = cur.points[cur.points.length - 1];
              set({ points: [...cur.points, { hz: Math.min(12000, Math.round((last?.hz ?? 1000) * 1.25)), compressDb: last?.compressDb ?? 0, postEqDb: last?.postEqDb ?? 0 }] });
            }}
          >
            + Point
          </button>
          <button className="btn" title="Back to five flat points" onClick={() => set({ points: DEFAULT_POINTS })}>
            Flat
          </button>
        </div>
      </div>
    </fieldset>
  );
}
