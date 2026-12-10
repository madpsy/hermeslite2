import { useEffect, useState } from 'react';
import { useStore } from '../store';
import * as bp from '../engine/bandplan';

interface Draft {
  name: string;
  lo: string; // kHz
  hi: string;
  segments: string;
}

const khz = (hz: number) => String(+(hz / 1e3).toFixed(3));
const toDraft = (p: bp.BandPlan): Draft[] => p.bands.map((b) => ({ name: b.name, lo: khz(b.lo), hi: khz(b.hi), segments: bp.segmentsText(b) }));

/** The draft as a plan, or what's wrong with it. */
function fromDraft(region: number, d: Draft[]): bp.BandPlan | string {
  const bands = [];
  for (const r of d) {
    const segs = bp.parseSegments(r.segments);
    if (typeof segs === 'string') return `${r.name || 'a band'}: ${segs}`;
    bands.push({ name: r.name, lo: Number(r.lo) * 1e3, hi: Number(r.hi) * 1e3, segments: segs });
  }
  return bp.parsePlan({ region, bands });
}

/** Edit the band plan: the bands for the buttons and their segments for the scale. Kept in this browser. */
export function BandPlanEditor() {
  const open = useStore((s) => s.bandPlanOpen);
  const plan = useStore((s) => s.bandPlan);
  const radio = useStore((s) => s.radios.find((r) => r.radioId === s.bound));
  const set = useStore((s) => s.set);
  const [draft, setDraft] = useState<Draft[]>(() => toDraft(plan));
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (open) {
      setDraft(toDraft(plan));
      setError(null);
    }
  }, [open, plan]);
  if (!open) return null;
  const region = radio?.region || plan.region || 1;
  const close = () => set({ bandPlanOpen: false });
  const edit = (i: number, k: keyof Draft, v: string) => setDraft(draft.map((r, j) => (j === i ? { ...r, [k]: v } : r)));
  const apply = () => {
    const p = fromDraft(plan.region, draft);
    if (typeof p === 'string') return setError(p);
    bp.save(p);
    set({ bandPlan: p, bandPlanOpen: false });
  };
  const exportPlan = () => {
    const p = fromDraft(plan.region, draft);
    if (typeof p === 'string') return setError(p);
    const a = document.createElement('a');
    a.href = URL.createObjectURL(new Blob([JSON.stringify(p, null, 1)], { type: 'application/json' }));
    a.download = 'bandplan.json';
    a.click();
    URL.revokeObjectURL(a.href);
  };
  const importPlan = (f: File) =>
    f.text().then((t) => {
      let v: unknown;
      try {
        v = JSON.parse(t);
      } catch {
        return setError(`${f.name} isn't JSON`);
      }
      const p = bp.parsePlan(v);
      if (typeof p === 'string') return setError(`${f.name}: ${p}`);
      setDraft(toDraft(p));
      setError(null);
    });
  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && close()}>
      <section className="picker bandplan" aria-label="Band plan">
        <header>
          <h2>Band plan</h2>
          <span className="dim">
            {bp.custom() ? 'Your own (this browser)' : `IARU Region ${plan.region} default`}
            {radio && radio.capabilities & 1 ? ` · the radio may transmit in Region ${radio.region || 1}${radio.country ? ` (${radio.country})` : ''} bands` : ''}
          </span>
        </header>
        <p className="bp-legend">
          {bp.SEG_KINDS.map((k) => (
            <span key={k}>
              <i style={{ background: `var(--seg-${k})` }} /> {bp.SEG_NAMES[k]}
            </span>
          ))}
          <span className="dim">Segments: kind low-high in kHz, e.g. cw 14000-14070, digi 14070-14099. Dimmed on the scale where the radio may not transmit.</span>
        </p>
        {error && <p className="picker-error">{error}</p>}
        <div className="bp-table">
          <span className="st-l">Band</span>
          <span className="st-l">Low kHz</span>
          <span className="st-l">High kHz</span>
          <span className="st-l">Segments</span>
          <span />
          {draft.map((r, i) => (
            <BandRow key={i} r={r} onEdit={(k, v) => edit(i, k, v)} onRemove={() => setDraft(draft.filter((_, j) => j !== i))} />
          ))}
        </div>
        <footer>
          <button className="btn" onClick={() => setDraft([...draft, { name: '', lo: '', hi: '', segments: '' }])}>
            Add band
          </button>
          <button className="btn" title={`The IARU Region ${region} plan`} onClick={() => setDraft(toDraft(bp.defaultPlan(region)))}>
            Region {region} default
          </button>
          <label className="btn">
            Import…
            <input type="file" accept="application/json,.json" hidden onChange={(e) => e.target.files?.[0] && void importPlan(e.target.files[0])} />
          </label>
          <button className="btn" onClick={exportPlan}>
            Export
          </button>
          <span className="grow" />
          {bp.custom() && (
            <button
              className="btn"
              title="Forget this browser's plan and follow the radio's region"
              onClick={() => {
                bp.reset();
                set({ bandPlan: bp.defaultPlan(region), bandPlanOpen: false });
              }}
            >
              Use the default
            </button>
          )}
          <button className="btn" onClick={close}>
            Cancel
          </button>
          <button className="btn primary" onClick={apply}>
            Save
          </button>
        </footer>
      </section>
    </div>
  );
}

function BandRow({ r, onEdit, onRemove }: { r: Draft; onEdit: (k: keyof Draft, v: string) => void; onRemove: () => void }) {
  return (
    <>
      <input value={r.name} maxLength={12} aria-label="Band name" onChange={(e) => onEdit('name', e.target.value)} />
      <input value={r.lo} inputMode="decimal" aria-label="Low edge, kHz" onChange={(e) => onEdit('lo', e.target.value)} />
      <input value={r.hi} inputMode="decimal" aria-label="High edge, kHz" onChange={(e) => onEdit('hi', e.target.value)} />
      <input value={r.segments} aria-label="Segments" onChange={(e) => onEdit('segments', e.target.value)} />
      <button className="btn" aria-label={`Remove ${r.name}`} onClick={onRemove}>
        ✕
      </button>
    </>
  );
}
