// A window of decodes' band choice (the FT QSO window, the WSPR map): every band, or one of those heard.

import { useMemo, useState } from 'react';
import * as LF from '../engine/logfields';

interface Heard {
  dialHz: number;
}

const metres = (b: string) => parseFloat(b) * (b.endsWith('cm') ? 0.01 : 1);

/** The bands some decodes were heard on ("20m"), longest first, and `also` (the one chosen: it stays to be seen). */
export function bandsIn(decodes: readonly Heard[], also = ''): string[] {
  const dials = new Set(decodes.map((d) => d.dialHz));
  const bands = new Set([...dials].map((hz) => LF.bandOf(hz)).filter(Boolean));
  if (also) bands.add(also);
  return [...bands].sort((a, b) => metres(b) - metres(a));
}

/** Those heard on a band ('': all of them, as they are). */
export function onBand<T extends Heard>(decodes: T[], band: string): T[] {
  return band ? decodes.filter((d) => LF.bandOf(d.dialHz) === band) : decodes;
}

/** The decodes on the band chosen; the band; and its dropdown (none while there's only one band to see). */
export function useBandPick<T extends Heard>(decodes: T[]): { decodes: T[]; band: string; pick: React.ReactNode } {
  const [band, setBand] = useState('');
  const bands = useMemo(() => bandsIn(decodes, band), [decodes, band]);
  const picked = useMemo(() => onBand(decodes, band), [decodes, band]);
  const pick =
    bands.length > 1 || band ? (
      <label className="ftq-field" title="Only what was heard on this band">
        Band
        <select value={band} onChange={(e) => setBand(e.target.value)}>
          <option value="">All</option>
          {bands.map((b) => (
            <option key={b} value={b}>
              {b.replace(/(c?m)$/, ' $1')}
            </option>
          ))}
        </select>
      </label>
    ) : null;
  return { decodes: picked, band, pick };
}
