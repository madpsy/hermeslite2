// The receive filters' response, 1.5–40 MHz on a log scale, 0 to −60 dB: what's switched in (solid), what a
// button would switch in while the pointer is on it (dashed), the bands, and the receivers (amber where cut).

import { gainDb } from '../engine/n2adr';

const W = 300;
const H = 104;
const TOP = 6;
const BOT = 86;
const F0 = 1.5e6;
const F1 = 40e6;
const DB = 60;

const x = (hz: number) => (Math.log(hz / F0) / Math.log(F1 / F0)) * W;
const y = (db: number) => TOP + (Math.min(DB, Math.max(0, -db)) / DB) * (BOT - TOP);

const BANDS: [string, number][] = [
  ['160', 1.9e6],
  ['80', 3.6e6],
  ['40', 7.1e6],
  ['30', 10.12e6],
  ['20', 14.2e6],
  ['17', 18.1e6],
  ['15', 21.2e6],
  ['12', 24.9e6],
  ['10', 28.5e6],
];

function path(code: number): string {
  const pts: string[] = [];
  for (let i = 0; i <= 200; i++) {
    const hz = F0 * Math.pow(F1 / F0, i / 200);
    pts.push(`${x(hz).toFixed(1)},${y(gainDb(code, hz)).toFixed(1)}`);
  }
  return `M${pts.join('L')}`;
}

export function FilterGraph({ code, preview, rx }: { code: number; preview: number | null; rx: { label: string; hz: number }[] }) {
  return (
    <svg className="fgraph" viewBox={`0 0 ${W} ${H}`} role="img" aria-label="The receive filters’ response">
      {[0, -20, -40, -60].map((db) => (
        <g key={db}>
          <line className="fgraph-grid" x1={0} x2={W} y1={y(db)} y2={y(db)} />
          {db < 0 && (
            <text className="fgraph-db" x={2} y={y(db) - 2}>
              {db}
            </text>
          )}
        </g>
      ))}
      {BANDS.map(([name, hz]) => (
        <g key={name}>
          <line className="fgraph-band" x1={x(hz)} x2={x(hz)} y1={BOT} y2={BOT + 4} />
          <text className="fgraph-bl" x={x(hz)} y={H - 2} textAnchor="middle">
            {name}
          </text>
        </g>
      ))}
      {rx.map((r) => {
        const cut = gainDb(code, r.hz) < -3;
        return (
          <g key={r.label} className={cut ? 'fgraph-rx cut' : 'fgraph-rx'}>
            <line x1={x(r.hz)} x2={x(r.hz)} y1={TOP} y2={BOT} />
            <text x={x(r.hz) + 2} y={TOP + 8}>
              {r.label}
            </text>
          </g>
        );
      })}
      {preview !== null && preview !== code && <path className="fgraph-preview" d={path(preview)} />}
      <path className="fgraph-curve" d={path(code)} />
    </svg>
  );
}
