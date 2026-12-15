// A board's countries: the most and the fewest (five of each; all of them while there are ten or fewer), each with its
// flag, how many, and a figure of its own; a click shows the country's furthest station on the map.

import * as cty from '../engine/cty';
import { mostAndFewest, type CountryRank } from '../engine/mapstats';

export function CountryRanks<T>({ title, ranked, unit, extra, extraTip, onPick, pickTip }: { title: string; ranked: CountryRank<T>[]; unit: string; extra: (c: CountryRank<T>) => string; extraTip: string; onPick: (c: CountryRank<T>) => void; pickTip: (c: CountryRank<T>) => string }) {
  if (!ranked.length) return null;
  const { most, fewest } = mostAndFewest(ranked);
  const row = (c: CountryRank<T>) => (
    <button key={c.name} type="button" className="hr-trow" title={`${c.name} (${cty.CONTINENTS[c.continent] ?? c.continent}): ${c.n} ${unit}; ${extraTip} ${extra(c)}\n${pickTip(c)}`} onClick={() => onPick(c)}>
      <span className="flag">{cty.flag(c.iso2)}</span>
      <span className="hr-tname">{c.name}</span>
      <span className="hr-tn">{c.n}</span>
      <span className="hr-tdb">{extra(c)}</span>
    </button>
  );
  return (
    <div className="hr-sec">
      <span className="hr-sec-h">
        {title}
        <em>{fewest.length ? `${ranked.length}: the most, the fewest` : `${ranked.length}, the most first`}</em>
      </span>
      <div className="hr-table">
        {most.map(row)}
        {fewest.length > 0 && <span className="hr-gap" aria-hidden="true" />}
        {fewest.map(row)}
      </div>
    </div>
  );
}
