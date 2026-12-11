// The Continent and Country dropdowns (the sender's, from cty.dat): the countries offered narrowed to the continents
// chosen, and countries chosen outside them dropped. The FT decoder windows' and the map windows'.

import { useEffect, useMemo, useState } from 'react';
import * as cty from '../engine/cty';
import * as ftfilter from '../engine/ftfilter';
import { MultiPick, type PickItem } from './MultiPick';

type Place = Pick<ftfilter.DecFilter, 'countries' | 'continents'>;

const CONTINENT_ITEMS: PickItem[] = Object.entries(cty.CONTINENTS).map(([k, v]) => ({ key: k, label: `${v} (${k})` }));

/** Whether the country table is in (it's fetched on first use). */
export function useCtyIn(): boolean {
  const [ctyIn, setCtyIn] = useState(false);
  useEffect(() => {
    const stop = cty.onReady(() => setCtyIn(true));
    return () => void stop();
  }, []);
  return ctyIn;
}

export function PlaceFilters<F extends Place>({ f, onChange, what = 'senders' }: { f: F; onChange: (f: F) => void; what?: string }) {
  const ctyIn = useCtyIn();
  const countryItems = useMemo<PickItem[]>(
    () => (ctyIn ? ftfilter.countriesIn(cty.entities(), f.continents, cty.continentsOf).map((e) => ({ key: e.name, label: e.name, flag: cty.flag(e.iso2), match: e.prefix })) : []),
    [ctyIn, f.continents],
  );
  return (
    <>
      <MultiPick
        label="Continent"
        title={`Only ${what} in these continents (the countries to choose from narrowed to them)`}
        items={CONTINENT_ITEMS}
        chosen={f.continents}
        onChange={(c) => onChange(ftfilter.withContinents(f as unknown as ftfilter.DecFilter, c, cty.continentsOf) as unknown as F)}
      />
      <MultiPick label="Country" title={`Only ${what} in these countries (DXCC entities, from cty.dat)`} items={countryItems} chosen={f.countries} onChange={(c) => onChange({ ...f, countries: c })} empty="Loading the country table…" />
    </>
  );
}
