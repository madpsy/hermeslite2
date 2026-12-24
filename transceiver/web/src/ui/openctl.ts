// The openings window from the page: opened from a call, a spot, a log entry or a place on a map; what it's asked
// about; and going to a band from it.

import { create } from 'zustand';
import { notify, useStore } from '../store';
import * as cty from '../engine/cty';
import * as D from '../engine/dock';
import * as G from '../engine/gcmap';
import * as grids from '../engine/grids';
import * as LF from '../engine/logfields';
import * as P from '../engine/prefs';
import * as Q from '../engine/qrz';
import * as windows from '../engine/windows';
import * as bandstack from '../engine/bandstack';
import * as MH from '../engine/maidenhead';
import { ampOut } from '../engine/meters';
import { bandText, OP_MODES, type OpMode } from '../engine/openings';
import { Mode, type RadioInfo } from '../wire/gen/control_pb';
import { edit as dockEdit, useDock } from './Dock';
import * as spotsctl from './spotsctl';
import * as tune from './tunectl';

export type Tab = 'path' | 'reach' | 'beacons';

export interface Place {
  label: string;
  where: MH.LatLon;
  /** Where the place came from ("QRZ.com (IO91)"). */
  source: string;
  flag?: string;
}

interface Asked {
  /** Where to; null: nobody's said, every part of the world shown. */
  place: Place | null;
  finding: boolean;
  error: string;
}

export const useOpenings = create<Asked>(() => ({ place: null, finding: false, error: '' }));

/** The window: brought forward, on a tab. */
export function openOpenings(tab?: Tab): void {
  if (tab) putTab(tab);
  useStore.getState().set({ propOpen: false });
  if (!useDock.getState().docked) useStore.getState().set({ openingsOpen: true });
  else if (windows.focus('p-openings')) return;
  else dockEdit((l) => D.show(l, 'openings', true));
  // (asked from the log's window, or the lookup's: it's this one it opens in)
  window.focus();
}

export function closeOpenings(): void {
  if (useDock.getState().docked) dockEdit((l) => D.show(l, 'openings', false));
  useStore.getState().set({ openingsOpen: false });
}

/** The tab shown: kept, and changed under the window by what opens it. */
export const useTab = create<{ tab: Tab | null }>(() => ({ tab: null }));
export const putTab = (tab: Tab): void => (P.put('openTab', tab), useTab.setState({ tab }));

export function showPlace(place: Place): void {
  asking++;
  useOpenings.setState({ place, finding: false, error: '' });
  openOpenings('path');
}

const lookups: G.Lookups = { qrz: (c) => Q.record(c).then((f) => f?.record ?? null), heard: (c) => grids.gridOf(c), cty: (c) => cty.lookup(c), entities: () => cty.entities() };

let asking = 0;

/** A country's name in full from part of it ("germany": "Fed. Rep. of Germany"). Words that are no country's stay out of
 * the prefixes, where "nowhere" would be the United States. */
function named(t: string): string {
  if (!/^[a-z][a-z .'&-]{3,}$/i.test(t) || MH.isLocator(t)) return t;
  const up = t.toUpperCase();
  const all = cty.entities();
  const e = all.find((x) => x.name.toUpperCase() === up) ?? all.find((x) => x.name.toUpperCase().startsWith(up)) ?? all.find((x) => x.name.toUpperCase().includes(up));
  return e?.name ?? '';
}

/** What was typed (a call, a locator, a country), found and shown. */
export async function find(text: string): Promise<void> {
  const n = ++asking;
  const t = text.trim();
  if (!t) return useOpenings.setState({ place: null, finding: false, error: '' });
  useOpenings.setState({ finding: true, error: '' });
  const r = await G.resolve(named(t), lookups).catch(() => null);
  // (asked for another meanwhile)
  if (n !== asking) return;
  if (r?.where) useOpenings.setState({ place: { label: r.label, where: r.where, source: r.source.replace(/^CTY: (.*)'s centre$/, 'the middle of $1'), flag: r.flag }, finding: false });
  else useOpenings.setState({ finding: false, error: `Nothing found for “${t}”: type a callsign, a locator or a country` });
}

/** The openings to a call (a spot's, the log's, a lookup's); to its locator when that's known (the log's). */
export function openFor(call: string, locator = ''): void {
  const where = MH.toLatLon(locator);
  if (where) return showPlace({ label: call, where, source: locator.toUpperCase(), flag: cty.lookup(call)?.iso2 });
  openOpenings('path');
  void find(call);
}

/** The mode the selected receiver is in, as one of the three; FT8 with none. */
export function radioMode(): OpMode {
  const st = useStore.getState();
  const p = st.selectedRx !== null ? st.receivers[st.selectedRx]?.params : undefined;
  if (!p) return 'ft8';
  if (p.mode === Mode.CWU || p.mode === Mode.CWL) return 'cw';
  // (single sideband on one of FT8's frequencies is FT8)
  const hz = Number(p.freqMhz ?? 0n) / 1000;
  return Object.values(FT8_HZ).some((f) => Math.abs(hz - f) <= 1500) ? 'ft8' : 'ssb';
}

/** The power this radio makes with what's behind it (W): its amplifier's, if one's on; null: no transmitter here. */
export function radioWatts(r: Pick<RadioInfo, 'ampOn' | 'ampGainDb' | 'ampRatedW' | 'receiveOnly' | 'limits'> | undefined): number | null {
  if (!r || r.receiveOnly) return null;
  const own = r.limits?.maxPowerW || 5;
  if (!r.ampOn) return Math.max(0.1, Math.round(own * 10) / 10);
  return Math.max(1, Math.round(r.ampRatedW > 0 ? r.ampRatedW : Math.min(1500, ampOut(own, r.ampGainDb))));
}

const FT8_HZ: Record<string, number> = {
  '160m': 1_840_000,
  '80m': 3_573_000,
  '60m': 5_357_000,
  '40m': 7_074_000,
  '30m': 10_136_000,
  '20m': 14_074_000,
  '17m': 18_100_000,
  '15m': 21_074_000,
  '12m': 24_915_000,
  '10m': 28_074_000,
};

/** Where a band is worked in a mode: FT8's frequency, or the band plan's CW or phone segment (null: it has none, as
 * phone on 30 m). */
export function hzFor(band: string, mode: OpMode): number | null {
  if (mode === 'ft8') return FT8_HZ[band] ?? null;
  const b = useStore.getState().bandPlan.bands.find((x) => `${x.name}m` === band);
  if (!b) return null;
  const regs = bandstack.defaults(b);
  const ft8 = FT8_HZ[band];
  if (mode === 'cw') return regs.find((r) => r.mode === Mode.CWU || r.mode === Mode.CWL)?.hz ?? null;
  return regs.find((r) => (r.mode === Mode.USB || r.mode === Mode.LSB) && r.hz !== ft8)?.hz ?? null;
}

/** Whether the selected receiver can be tuned now; if not, why is said. */
function ready(): number | null {
  const st = useStore.getState();
  if (st.selectedRx === null) {
    notify('No receiver to tune: connect a radio first');
    return null;
  }
  if (st.tx?.keyed) {
    notify('Not while transmitting');
    return null;
  }
  return tune.free(st.selectedRx) ? st.selectedRx : null;
}

/** The selected receiver to a band, in the mode asked about. */
export function goBand(band: string, mode: OpMode): void {
  const name = OP_MODES.find((m) => m[0] === mode)![1];
  const hz = hzFor(band, mode);
  if (hz === null) return notify(`${bandText(band)} has no ${name} in the band plan`);
  const id = ready();
  if (id === null) return;
  const was = tune.dialOf(id);
  if (LF.bandOf(was) === band && radioMode() === mode) return notify(`Already on ${bandText(band)}, ${name}`);
  spotsctl.tuneSelected(hz, name);
  notify(`${bandText(band)}, ${name}: ${(hz / 1e6).toFixed(3)} MHz (it was on ${(was / 1e6).toFixed(3)})`);
}

/** Listen to a beacon's frequency, in CW. */
export function listen(hz: number, call: string): void {
  if (ready() === null) return;
  spotsctl.tuneSelected(hz, 'CW');
  notify(`${(hz / 1e6).toFixed(3)} MHz, CW: ${call}`);
}
