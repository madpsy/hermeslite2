// The openings window: which bands should be open now, when the others open, and to where. Three views: to one place
// (a call, a locator, a country; every part of the world when none is given), in words, then by the hour, then in
// figures; how far a band reaches from here, on the map, with what's measured now over it; and the NCDXF/IARU
// beacons, a click to listen. The prediction is the server's (engine/openings.ts); the band buttons tune.

import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import L from 'leaflet';
import { useStore } from '../store';
import * as B from '../engine/beacons';
import { serverNow } from '../engine/clock';
import * as cty from '../engine/cty';
import { locatorOf } from '../engine/gcmap';
import * as LF from '../engine/logfields';
import * as MH from '../engine/maidenhead';
import * as O from '../engine/openings';
import * as P from '../engine/prefs';
import * as M from '../engine/propmap';
import { fetchSolar, type Solar } from '../engine/solar';
import { useStation } from '../engine/station';
import { MAX_LAT } from '../engine/terminator';
import { InPanel, useDock } from './Dock';
import { openings, useLeaflet } from './leafmap';
import * as ctl from './openctl';
import * as tune from './tunectl';

openings.fn = (at) => ctl.showPlace({ label: locatorOf(at, 4), where: at, source: 'the map' });

/** The window: in the dock, or a dialog without one. */
export function OpeningsHost() {
  const docked = useDock((s) => s.docked);
  const open = useStore((s) => s.openingsOpen);
  const set = useStore((s) => s.set);
  useEffect(() => {
    if (docked && open) {
      set({ openingsOpen: false });
      ctl.openOpenings();
    }
  }, [docked, open, set]);
  useEffect(() => {
    if (docked || !open) return;
    const esc = (e: globalThis.KeyboardEvent) => e.key === 'Escape' && set({ openingsOpen: false });
    window.addEventListener('keydown', esc);
    return () => window.removeEventListener('keydown', esc);
  }, [docked, open, set]);
  if (docked)
    return (
      <InPanel id="openings">
        <OpeningsPanel />
      </InPanel>
    );
  return open ? (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && set({ openingsOpen: false })}>
      <section className="picker opn-dialog" role="dialog" aria-label="Openings">
        <header>
          <h2>Openings</h2>
          <button className="btn" aria-label="Close" onClick={() => set({ openingsOpen: false })}>
            ✕
          </button>
        </header>
        <OpeningsPanel />
      </section>
    </div>
  ) : null;
}

/** The clock (the server's), again every `ms`. */
function useTick(ms: number): number {
  const [now, setNow] = useState(serverNow);
  useEffect(() => {
    const iv = window.setInterval(() => setNow(serverNow()), ms);
    return () => window.clearInterval(iv);
  }, [ms]);
  return now;
}

const TABS: [ctl.Tab, string][] = [
  ['path', 'When and where'],
  ['reach', 'Map'],
  ['beacons', 'Beacons'],
];

export function OpeningsPanel() {
  const asked = ctl.useTab((s) => s.tab);
  const tab = asked ?? P.get('openTab');
  const station = useStation();
  const me = useMemo(() => MH.toLatLon(station.locator), [station.locator]);
  return (
    <div className="opn">
      <div className="opn-tabs seg" role="group" aria-label="View">
        {TABS.map(([id, name]) => (
          <button key={id} type="button" className={tab === id ? 'on' : ''} aria-pressed={tab === id} onClick={() => ctl.putTab(id)}>
            {name}
          </button>
        ))}
      </div>
      {tab === 'beacons' ? <Beacons me={me} /> : !me ? <NoLocator /> : <Predicted me={me} tab={tab} />}
    </div>
  );
}

function NoLocator() {
  return (
    <div className="opn-empty">
      <p>Set your locator to see which bands are open from where you are.</p>
      <button className="btn primary" type="button" onClick={() => useStore.getState().set({ stationOpen: true })}>
        Set my locator…
      </button>
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// The station and mode asked about

interface Asked {
  mode: O.OpMode;
  station: O.Station;
}

function Predicted({ me, tab }: { me: MH.LatLon; tab: ctl.Tab }) {
  // (the receiver's mode, followed until another is chosen here)
  const radioMode = useStore(() => ctl.radioMode());
  const [modeSet, setModeSet] = useState(() => P.get('openMode'));
  const mode = modeSet || radioMode;
  const radio = useStore((s) => s.radios.find((r) => r.radioId === s.bound));
  const radioW = ctl.radioWatts(radio) ?? 100;
  const [wattsSet, setWatts] = useState(() => P.get('openWatts'));
  const [typed, setTyped] = useState<string | null>(null);
  const [antenna, setAntenna] = useState(() => P.get('openAntenna'));
  const watts = wattsSet || radioW;
  const asked: Asked = useMemo(() => ({ mode, station: { watts, antenna } }), [mode, watts, antenna]);
  const keepWatts = () => {
    if (typed === null) return;
    const w = Number(typed.replace(',', '.'));
    const v = Number.isFinite(w) && w > 0 ? Math.min(5000, Math.max(0.001, w)) : 0;
    setTyped(null);
    setWatts(v);
    P.put('openWatts', v);
  };
  return (
    <>
      <div className="opn-with">
        <span className="seg" role="group" aria-label="Mode">
          {O.OP_MODES.map(([id, name]) => (
            <button
              key={id}
              type="button"
              className={mode === id ? 'on' : ''}
              aria-pressed={mode === id}
              title={id === radioMode ? `${name}: what the receiver is on (it follows the receiver)` : name}
              onClick={() => {
                const v = id === radioMode ? '' : id;
                setModeSet(v);
                P.put('openMode', v);
              }}
            >
              {name}
            </button>
          ))}
        </span>
        <label title={radio ? 'Your power at the antenna. Empty: this radio’s, with its amplifier' : 'Your power at the antenna. Empty: 100 W, until a radio is connected'}>
          <span>Power</span>
          <input
            inputMode="decimal"
            aria-label="Power, W"
            value={typed ?? String(watts)}
            onChange={(e) => setTyped(e.target.value)}
            onBlur={keepWatts}
            onKeyDown={(e) => e.key === 'Enter' && keepWatts()}
          />
          W
        </label>
        <label title="Your antenna, nearly enough: how much it sends low, to the horizon, and high">
          <span>Antenna</span>
          <select
            aria-label="Antenna"
            value={antenna}
            onChange={(e) => {
              setAntenna(e.target.value as O.AntennaId);
              P.put('openAntenna', e.target.value as O.AntennaId);
            }}
          >
            {O.ANTENNAS.map(([id, name]) => (
              <option key={id} value={id}>
                {name}
              </option>
            ))}
          </select>
        </label>
      </div>
      {tab === 'reach' ? <Reach me={me} asked={asked} /> : <PathView me={me} asked={asked} />}
    </>
  );
}

/** What the server says to `ask`, asked again when `key` changes; the last answer stays up meanwhile. */
function useAnswer<T>(key: string, ask: () => Promise<T>): { got: T | null; err: string; again: () => void } {
  const [got, setGot] = useState<T | null>(null);
  const [err, setErr] = useState('');
  const [n, setN] = useState(0);
  useEffect(() => {
    let live = true;
    ask().then(
      (a) => live && (setGot(a), setErr('')),
      (e: Error) => live && (setErr(e.message), setGot(null)),
    );
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, n]);
  return { got, err, again: () => setN((x) => x + 1) };
}

function Failed({ err, again }: { err: string; again: () => void }) {
  return (
    <div className="opn-empty" role="alert">
      <p>The server didn’t work it out: {err}.</p>
      <button className="btn" type="button" onClick={again}>
        Try again
      </button>
    </div>
  );
}

/** Today's sun, for the warning; null until it's known. */
function useSun(): Solar | null {
  const [s, setS] = useState<Solar | null>(null);
  useEffect(() => {
    let live = true;
    const ask = () => void fetchSolar().then((x) => live && setS(x), () => {});
    ask();
    const iv = window.setInterval(ask, 30 * 60_000);
    return () => {
      live = false;
      window.clearInterval(iv);
    };
  }, []);
  return s;
}

const km = (v: number) => `${(Math.round(v / 10) * 10).toLocaleString('en-GB')} km`;

// ---------------------------------------------------------------------------------------------------------------
// To a place

function PathView({ me, asked }: { me: MH.LatLon; asked: Asked }) {
  const place = ctl.useOpenings((s) => s.place);
  const finding = ctl.useOpenings((s) => s.finding);
  const error = ctl.useOpenings((s) => s.error);
  const [text, setText] = useState('');
  const sun = O.todayText(useSun());
  // (asked for from elsewhere: what's shown isn't what was typed)
  useEffect(() => setText(''), [place]);
  return (
    <div className="opn-body">
      <form
        className="opn-to"
        onSubmit={(e) => {
          e.preventDefault();
          void ctl.find(text);
        }}
      >
        <label>
          <span>To</span>
          <input value={text} placeholder={place ? place.label : 'A callsign, locator or country'} aria-label="To: a callsign, locator or country" spellCheck={false} autoCapitalize="characters" onChange={(e) => setText(e.target.value)} />
        </label>
        <button className="btn primary" type="submit" disabled={!text.trim() || finding}>
          {finding ? 'Looking…' : 'Show'}
        </button>
        {place && (
          <button className="btn" type="button" onClick={() => void ctl.find('')}>
            Whole world
          </button>
        )}
      </form>
      {error && (
        <p className="opn-warn" role="alert">
          {error}
        </p>
      )}
      {place ? <ToPlace me={me} place={place} asked={asked} sun={sun} /> : <World me={me} asked={asked} sun={sun} />}
    </div>
  );
}

const cap = (s: string) => s[0]!.toUpperCase() + s.slice(1);
const dayOf = (now: number) => Math.floor(now / 86_400_000);
const stationKey = (s: O.Station) => `${s.watts}/${s.antenna}`;

function World({ me, asked, sun }: { me: MH.LatLon; asked: Asked; sun: string }) {
  const now = useTick(30_000);
  const { got, err, again } = useAnswer(`${me.lat},${me.lon}/${stationKey(asked.station)}/${dayOf(now)}`, () => Promise.all(O.AREAS.map((a) => O.fetchPath(me, a.at, asked.station))));
  if (err) return <Failed err={err} again={again} />;
  if (!got) return <p className="dim opn-wait">Working it out…</p>;
  return (
    <>
      <table className="opn-world">
        <thead>
          <tr>
            <th>From here to</th>
            <th>Best now</th>
            <th>Next</th>
          </tr>
        </thead>
        <tbody>
          {O.AREAS.map((a, i) => {
            const bands = O.bandsNow(got[i]!, got[i]!.ways[0], asked.mode, now);
            const best = O.bestNow(bands);
            const next = O.nextToOpen(bands);
            return (
              <tr key={a.name}>
                <th scope="row">
                  <button className="opn-link" type="button" title={`${cap(a.name)}: hour by hour`} onClick={() => ctl.showPlace({ label: cap(a.name), where: a.at, source: 'the middle of it' })}>
                    {cap(a.name)}
                  </button>
                </th>
                <td>
                  {best ? (
                    <>
                      <GoBand name={best.name} mode={asked.mode} /> <Word w={best.word} />
                    </>
                  ) : (
                    <Word w="closed" />
                  )}
                </td>
                <td>{next ? `${O.bandText(next.band.name)} at ${O.utc(next.o.from)} UTC${next.o.best === 'good' ? '' : ' (fair)'}` : '—'}</td>
              </tr>
            );
          })}
        </tbody>
      </table>
      {sun && <p className="opn-warn">⚠ {sun}.</p>}
      <p className="opn-hint">Click a band to go to it, or a place to see its day.</p>
      <p className="opn-basis">{O.basisText(got[0]!)}</p>
    </>
  );
}

function Word({ w }: { w: O.Word }) {
  return (
    <span className="opn-word" title={O.WORD_TIP[w]}>
      <i className={`opn-sw is-${w}`} aria-hidden="true" />
      {w}
    </span>
  );
}

function GoBand({ name, mode, primary, children }: { name: string; mode: O.OpMode; primary?: boolean; children?: string }) {
  const m = O.OP_MODES.find((x) => x[0] === mode)![1];
  const hz = ctl.hzFor(name, mode);
  return (
    <button
      className={`btn opn-go ${primary ? 'primary' : ''}`}
      type="button"
      disabled={hz === null}
      title={hz === null ? `No ${m} on ${O.bandText(name)} in the band plan` : `Tune the receiver to ${(hz / 1e6).toFixed(3)} MHz, ${m}`}
      aria-label={children ? undefined : `Go to ${O.bandText(name)}`}
      onClick={() => ctl.goBand(name, mode)}
    >
      {children ?? O.bandText(name)}
    </button>
  );
}

function ToPlace({ me, place, asked, sun }: { me: MH.LatLon; place: ctl.Place; asked: Asked; sun: string }) {
  const now = useTick(30_000);
  const [long, setLong] = useState(false);
  useEffect(() => setLong(false), [place]);
  const { got, err, again } = useAnswer(`${me.lat},${me.lon}/${place.where.lat},${place.where.lon}/${stationKey(asked.station)}/${dayOf(now)}`, () => O.fetchPath(me, place.where, asked.station));
  if (err) return <Failed err={err} again={again} />;
  if (!got) return <p className="dim opn-wait">Working it out…</p>;
  const way = got.ways[long ? 1 : 0];
  const bands = O.bandsNow(got, way, asked.mode, now);
  const a = O.answer(bands, now);
  // (the other way round, when it's plainly the better one now)
  const other = O.bestNow(O.bandsNow(got, got.ways[long ? 0 : 1], asked.mode, now));
  const better = other && O.WORDS.indexOf(other.word) > O.WORDS.indexOf(a.band?.word ?? 'closed') && other.open >= O.FROM.fair ? other : null;
  return (
    <>
      <section className="opn-answer" aria-label="Answer">
        <p className="opn-where">
          {place.flag && <span className="flag">{cty.flag(place.flag)}</span>} <b>{place.label}</b> <span className="dim">{`${km(way.km)} at ${Math.round(way.deg)}°, from ${place.source}`}</span>
        </p>
        <p className="opn-now" aria-live="polite">
          {a.now}
        </p>
        {a.next && <p className="opn-next">{a.next}</p>}
        <div className="opn-acts">
          {a.band && (
            <GoBand name={a.band.name} mode={asked.mode} primary>
              {`Go to ${O.bandText(a.band.name)}`}
            </GoBand>
          )}
          <span className="seg" role="group" aria-label="Way round">
            {[false, true].map((l) => (
              <button key={String(l)} type="button" className={long === l ? 'on' : ''} aria-pressed={long === l} title={`${km(got.ways[l ? 1 : 0].km)} at ${Math.round(got.ways[l ? 1 : 0].deg)}°`} onClick={() => setLong(l)}>
                {l ? 'Long path' : 'Short path'}
              </button>
            ))}
          </span>
          {better && (
            <button className="opn-link" type="button" onClick={() => setLong(!long)}>
              {`The ${long ? 'short' : 'long'} path is better now: ${O.bandText(better.name)}, ${better.word}`}
            </button>
          )}
        </div>
      </section>
      {sun && <p className="opn-warn">⚠ {sun}.</p>}
      <DayChart a={got} way={way} mode={asked.mode} now={now} />
      <p className="opn-grey">{O.greyText(me, place.where, now)}</p>
      <p className="opn-basis">{O.basisText(got)}</p>
    </>
  );
}

const pad = (h: number) => `${String(h).padStart(2, '0')}:00`;
const freq = (v: number) => (v > 0 ? v.toFixed(1) : '—');

/** The next 24 hours, a row a band and a column an hour, this hour first. Pointed at (or by the arrow keys), an hour
 * says its figures under it. */
export function DayChart({ a, way, mode, now }: { a: O.PathAnswer; way: O.Way; mode: O.OpMode; now: number }) {
  const first = new Date(now).getUTCHours();
  const hours = useMemo(() => Array.from({ length: 24 }, (_, i) => (first + i) % 24), [first]);
  // (the highest band at the top, as the spectrum's own order turned on its side)
  const rows = useMemo(() => a.bands.map((b, i) => ({ ...b, i })).reverse(), [a]);
  const [at, setAt] = useState<{ r: number; c: number } | null>(null);
  const name = O.OP_MODES.find((m) => m[0] === mode)![1];
  const key = (e: KeyboardEvent) => {
    const d = { ArrowLeft: [0, -1], ArrowRight: [0, 1], ArrowUp: [-1, 0], ArrowDown: [1, 0] }[e.key];
    if (!d) return;
    e.preventDefault();
    e.stopPropagation();
    setAt((p) => (p ? { r: Math.max(0, Math.min(rows.length - 1, p.r + d[0]!)), c: Math.max(0, Math.min(23, p.c + d[1]!)) } : { r: 0, c: 0 }));
  };
  /** What a cell shows: the middle of its hour; the first, this moment (as the answer over it says). */
  const when = (c: number) => (c ? (hours[c]! + 0.5) * 3_600_000 : now);
  const wordAt = (i: number, c: number) => O.word(O.openAt(way.bands[i]!.open[mode], when(c)));
  /** The signal over the noise then (null: not known either side of it). */
  const snrAt = (i: number, c: number) => {
    const v = way.bands[i]!.snr;
    const h = hours[c]!;
    const [a, b] = [v[h] ?? v[(h + 1) % 24], v[(h + 1) % 24] ?? v[h]];
    return a == null || b == null ? null : O.openAt(v.map((x, k) => x ?? (k === h ? a : b)), when(c));
  };
  const say = () => {
    if (!at) return 'Point at an hour, or tap it, for its figures.';
    const h = hours[at.c]!;
    const b = way.bands[rows[at.r]!.i]!;
    const w = wordAt(rows[at.r]!.i, at.c);
    const snr = snrAt(rows[at.r]!.i, at.c);
    const more = [
      snr !== null && w !== 'closed' ? `signal ${snrText(snr)} over the noise in 2.5 kHz` : '',
      b.hops[h] ? `${b.hops[h]} hop${b.hops[h] === 1 ? '' : 's'}` : '',
      b.up[h] !== null && b.up[h] !== undefined ? `leaving at ${Math.round(b.up[h]!)}°` : '',
    ].filter(Boolean);
    return `${O.bandText(rows[at.r]!.name)}, ${at.c ? `${pad(h)} to ${pad((h + 1) % 24)} UTC` : 'now'}: ${w}${more.length ? ` (${more.join(', ')})` : ''}. Highest usable frequency ${freq(way.muf[h]!)} MHz.`;
  };
  return (
    <section className="opn-chart" aria-label={`The next 24 hours by band, ${name}`}>
      <div className="opn-key">
        <b>The next 24 hours, {name}</b>
        {(['good', 'fair', 'poor'] as const).map((w) => (
          <Word key={w} w={w} />
        ))}
        <span className="dim">blank: closed</span>
      </div>
      <div className="opn-grid" onMouseLeave={() => setAt(null)}>
        <div className="opn-names">
          {rows.map((b) => (
            <GoBand key={b.name} name={b.name} mode={mode} />
          ))}
        </div>
        <div className="opn-cells" role="img" tabIndex={0} aria-label={`${name} by band and hour. The arrow keys move over it; the figures are under it`} onKeyDown={key} onFocus={(e) => e.target.matches(':focus-visible') && setAt((p) => p ?? { r: 0, c: 0 })}>
          {rows.map((b, r) =>
            hours.map((_, c) => {
              const w = wordAt(b.i, c);
              return (
                <span key={`${r}/${c}`} className={`opn-cell ${at?.r === r && at.c === c ? 'at' : ''}`} onMouseEnter={() => setAt({ r, c })} onClick={() => setAt({ r, c })}>
                  <i className={`is-${w}`} />
                </span>
              );
            }),
          )}
        </div>
        <div className="opn-hours" aria-hidden="true">
          {hours.map((h, c) => (
            <span key={h}>{c === 0 ? 'now' : c > 1 && h % 3 === 0 ? String(h).padStart(2, '0') : ''}</span>
          ))}
        </div>
        <span className="opn-utc dim">UTC</span>
      </div>
      <p className="opn-say" aria-live="polite">
        {say()}
      </p>
      <details className="opn-figs">
        <summary>Figures</summary>
        <div className="opn-scroll">
          <table>
            <thead>
              <tr>
                <th scope="col">UTC</th>
                <th scope="col" title="The highest usable frequency (MHz): what half the days reach">
                  MUF
                </th>
                <th scope="col" title="...and what nine days in ten, and one in ten, reach">
                  9 in 10 – 1 in 10
                </th>
                {rows.map((b) => (
                  <th scope="col" key={b.name}>
                    {O.bandText(b.name)}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {hours.map((h, c) => (
                <tr key={h}>
                  <th scope="row">{pad(h)}</th>
                  <td>{freq(way.muf[h]!)}</td>
                  <td>
                    {freq(way.muf90[h]!)} – {freq(way.muf10[h]!)}
                  </td>
                  {rows.map((b) => {
                    const w = wordAt(b.i, c);
                    const snr = snrAt(b.i, c);
                    return (
                      <td key={b.name} className={w === 'closed' ? 'dim' : ''}>
                        {w}
                        {w !== 'closed' && snr !== null ? ` ${snrText(snr, '')}` : ''}
                      </td>
                    );
                  })}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        <p className="opn-hint">Beside each word: the signal over the noise in 2.5 kHz, dB, on the middle day.</p>
      </details>
    </section>
  );
}

/** A signal over the noise in 1 Hz (dB), as in 2.5 kHz (as decoders report it). */
const snrText = (db: number, unit = ' dB'): string => {
  const v = Math.round(db - 34);
  return `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v)}${unit}`;
};

// ---------------------------------------------------------------------------------------------------------------
// The map

/** A picture (propmap.ts) laid over the map, in each copy of the world it shows; null: none. */
function useOverlay(map: L.Map | null, pic: Uint8ClampedArray | null, pane: string, z: number): void {
  useEffect(() => {
    if (!map || !pic) return;
    const c = document.createElement('canvas');
    c.width = M.W;
    c.height = M.H;
    const ctx = c.getContext('2d');
    if (!ctx) return;
    ctx.putImageData(new ImageData(pic as Uint8ClampedArray<ArrayBuffer>, M.W, M.H), 0, 0);
    const p = map.getPane(pane) ?? map.createPane(pane);
    p.style.zIndex = String(z);
    p.style.pointerEvents = 'none';
    const url = c.toDataURL('image/png');
    const all = [-1, 0, 1].map((k) => L.imageOverlay(url, [[-MAX_LAT, -180 + 360 * k], [MAX_LAT, 180 + 360 * k]], { pane, interactive: false }).addTo(map));
    return () => all.forEach((o) => o.remove());
  }, [map, pic, pane, z]);
}

/** A layer's news, asked while it's shown. */
function useLayer<T extends object>(id: M.LayerId, on: boolean): { l: M.Layer<T> | null; failed: string } {
  const [l, setL] = useState<M.Layer<T> | null>(null);
  const [failed, setFailed] = useState('');
  useEffect(() => {
    if (!on) return;
    let live = true;
    const ask = () => void M.fetchLayer<T>(id).then((x) => live && (setL(x), setFailed('')), (e: Error) => live && setFailed(e.message));
    ask();
    const iv = window.setInterval(ask, M.LAYERS.find((d) => d.id === id)!.every);
    return () => {
      live = false;
      window.clearInterval(iv);
    };
  }, [id, on]);
  return { l, failed };
}

function Reach({ me, asked }: { me: MH.LatLon; asked: Asked }) {
  const now = useTick(30_000);
  const radioBand = useStore((s) => (s.selectedRx === null ? '' : LF.bandOf(tune.dialOf(s.selectedRx))));
  const [bandSet, setBand] = useState('');
  // (hours from now)
  const [ahead, setAhead] = useState(0);
  const [layers, setLayers] = useState(() => P.get('openLayers'));
  const hourNow = new Date(now).getUTCHours();
  const hour = (hourNow + ahead) % 24;
  const { got, err, again } = useAnswer(`${me.lat},${me.lon}/${stationKey(asked.station)}/${asked.mode}/${hour}/${dayOf(now)}`, () => O.fetchReach(me, asked.station, asked.mode, hour));
  const names = got?.bands.map((b) => b.name) ?? [];
  const band = bandSet || (names.includes(radioBand) ? radioBand : '20m');
  const i = names.indexOf(band);

  const box = useRef<HTMLDivElement>(null);
  const map = useLeaflet(box);
  const at = useMemo(() => M.polar(me), [me]);
  const open = useMemo(() => (got && i >= 0 ? O.bytes(got.open[i]!) : null), [got, i]);
  const pic = useMemo(() => (got && open ? M.reachImage(got, open, at) : null), [got, open, at]);
  useOverlay(map, pic, 'reach', 260);
  useEffect(() => {
    if (!map) return;
    map.setView([Math.max(-50, Math.min(50, me.lat)), me.lon], 2);
    const dot = L.circleMarker([me.lat, me.lon], { radius: 5, color: '#fff', weight: 2, fillColor: '#ffb020', fillOpacity: 1 }).addTo(map).bindTooltip('You');
    return () => void dot.remove();
  }, [map, me]);

  const on = (id: M.LayerId) => layers.includes(id);
  const aurora = useLayer<{ grid: string }>('aurora', on('aurora'));
  const drap = useLayer<M.Absorption>('absorption', on('absorption'));
  const muf = useLayer<{ stations: M.Sonde[] }>('muf', on('muf'));
  const auroraPic = useMemo(() => (on('aurora') && aurora.l?.data ? M.auroraImage(O.bytes(aurora.l.data.grid)) : null), [layers, aurora.l]); // eslint-disable-line react-hooks/exhaustive-deps
  const mhz = got?.bands[i]?.mhz ?? 14;
  const drapPic = useMemo(() => (on('absorption') && drap.l?.data ? M.absorptionImage(drap.l.data, mhz) : null), [layers, drap.l, mhz]); // eslint-disable-line react-hooks/exhaustive-deps
  useOverlay(map, auroraPic, 'aurora', 262);
  useOverlay(map, drapPic, 'absorption', 264);
  useEffect(() => {
    const st = on('muf') ? muf.l?.data?.stations : null;
    if (!map || !st) return;
    const g = L.layerGroup(
      st.map((s) =>
        L.marker([s.lat, s.lon], { icon: L.divIcon({ className: `opn-sonde ${s.muf >= mhz ? 'up' : ''}`, html: `${s.muf >= mhz ? '▲' : '▼'}${s.muf.toFixed(0)}`, iconSize: [38, 18] }), keyboard: false }).bindTooltip(
          tipText(`${s.name}: MUF ${s.muf.toFixed(1)} MHz over 3,000 km, measured ${O.utc(s.atMs)} UTC`),
        ),
      ),
    ).addTo(map);
    return () => void g.remove();
  }, [map, layers, muf.l, mhz]); // eslint-disable-line react-hooks/exhaustive-deps

  const news: Record<M.LayerId, { l: M.Layer<object> | null; failed: string }> = { muf, aurora, absorption: drap };
  const none = on('absorption') && drap.l?.data && !drap.l.error && drap.l.data.most < mhz;
  const words = got && open ? reachText(got, open, me, band, asked.mode) : '';
  return (
    <div className="opn-body opn-map-body">
      <div className="opn-mapctl">
        <span className="seg opn-bands" role="group" aria-label="Band">
          {names.map((n) => (
            <button key={n} type="button" className={n === band ? 'on' : ''} aria-pressed={n === band} onClick={() => setBand(n)}>
              {n.replace('m', '')}
            </button>
          ))}
        </span>
        <GoBand name={band} mode={asked.mode}>{`Go to ${O.bandText(band)}`}</GoBand>
        <label className="opn-time">
          <input type="range" min={0} max={23} value={ahead} aria-label="Hours from now" aria-valuetext={ahead ? `${pad(hour)} UTC` : 'now'} onChange={(e) => setAhead(Number(e.target.value))} />
          <span>{ahead ? `${pad(hour)} UTC` : 'Now'}</span>
        </label>
      </div>
      {err ? (
        <Failed err={err} again={again} />
      ) : (
        <p className="opn-now opn-reach" aria-live="polite">
          {words ? `${ahead ? `At ${pad(hour)} UTC` : 'Now'}: ${words}` : 'Working it out…'}
        </p>
      )}
      <div className="opn-key">
        {(['good', 'fair', 'poor'] as const).map((w) => (
          <span key={w} className="opn-word" title={O.WORD_TIP[w]}>
            <i className="opn-sw full" style={{ background: `rgb(${M.REACH_RGB[w].join(' ')})` }} aria-hidden="true" />
            {w}
          </span>
        ))}
        <span className="dim">Right-click (or press and hold) a place for its openings.</span>
      </div>
      <div className="opn-map qrz-map" ref={box} />
      <div className="opn-layers" role="group" aria-label="Measured now">
        <span>Measured now:</span>
        {M.LAYERS.map((d) => (
          <label key={d.id} title={d.tip}>
            <input
              type="checkbox"
              checked={on(d.id)}
              onChange={(e) => {
                const v = e.target.checked ? [...layers, d.id] : layers.filter((x) => x !== d.id);
                setLayers(v);
                P.put('openLayers', v);
              }}
            />
            {d.name}
          </label>
        ))}
      </div>
      {M.LAYERS.filter((d) => on(d.id)).map((d) => {
        const t = M.layerText(d, news[d.id].l, news[d.id].failed, now);
        return (
          <p key={d.id} className={t.bad ? 'opn-warn' : 'opn-hint'}>
            {t.text}. {d.id === 'muf' ? `▲ above ${O.bandText(band)}, ▼ below it. ` : ''}
            {d.id === 'absorption' && none ? `Nothing on ${O.bandText(band)} now. ` : `${d.tip}. `}
            <a href={d.href} target="_blank" rel="noreferrer noopener">
              {d.credit}
            </a>
          </p>
        );
      })}
      {got && <p className="opn-basis">{O.basisText(got)}</p>}
    </div>
  );
}

/** Text for a Leaflet tooltip (it takes HTML, and the names come from outside). */
const tipText = (t: string): HTMLElement => {
  const el = document.createElement('span');
  el.textContent = t;
  return el;
};

const listed = (a: string[]) => (a.length > 1 ? `${a.slice(0, -1).join(', ')} and ${a[a.length - 1]}` : a[0]!);

/** Where a band is open to, in words: the parts of the world, and how near is too near. */
export function reachText(r: O.ReachAnswer, open: Uint8Array, me: MH.LatLon, band: string, mode: O.OpMode): string {
  const n = r.km.length;
  const to: Record<O.Word, string[]> = { good: [], fair: [], poor: [], closed: [] };
  for (const a of O.AREAS) {
    const p = MH.between(me, a.at);
    to[O.word(O.reachAt(r, open, p.km, p.deg))].push(a.name);
  }
  // (each bearing's nearest place open)
  const near: number[] = [];
  for (let b = 0; b < r.bearings; b++) {
    const j = r.km.findIndex((_, k) => open[b * n + k]! >= O.FROM.fair);
    if (j >= 0) near.push(r.km[j]!);
  }
  near.sort((a, b) => a - b);
  const what = `${O.bandText(band)} ${O.OP_MODES.find((m) => m[0] === mode)![1]}`;
  if (!near.length) return `${what} is closed, or poor, everywhere from here`;
  const from = near[Math.floor(near.length / 2)]!;
  const where = (['good', 'fair'] as const).filter((w) => to[w].length).map((w) => `${w} to ${listed(to[w])}`);
  const skip = from > r.km[0]! * 1.5;
  return `${what} is ${where.length ? where.join(', ') : 'open only to where the map shows it'}${skip ? `. Nearer than about ${km(from)} is mostly the skip zone: too close to be heard` : ''}`;
}

// ---------------------------------------------------------------------------------------------------------------
// The beacons

function Beacons({ me }: { me: MH.LatLon | null }) {
  const now = useTick(500);
  const dial = useStore((s) => (s.selectedRx === null ? 0 : tune.dialOf(s.selectedRx)));
  const on = B.BEACON_BANDS.findIndex((b) => Math.abs(b.hz - dial) <= 1000);
  const chosen = on < 0 ? 0 : on;
  const away = (b: B.Beacon) => {
    if (!me) return '';
    const p = MH.between(me, B.whereOf(b));
    return `${km(p.km)} at ${Math.round(p.deg)}°`;
  };
  const f = (hz: number) => (hz / 1e6).toFixed(3);
  return (
    <div className="opn-body">
      <p className="opn-now">Hear a beacon and the band is open to it.</p>
      <p className="opn-hint">18 beacons round the world take turns on five frequencies, ten seconds each: the call in CW and a dash at 100 W, then dashes at 10, 1 and 0.1 W. Listening never transmits.</p>
      {!me && (
        <p className="opn-warn">
          Their distances and bearings need your locator.{' '}
          <button className="btn" type="button" onClick={() => useStore.getState().set({ stationOpen: true })}>
            Set my locator…
          </button>
        </p>
      )}
      <ul className="opn-bcn" aria-label="On the air now">
        {B.BEACON_BANDS.map((bb, i) => {
          const b = B.BEACONS[B.sending(i, now)]!;
          const next = B.BEACONS[B.sending(i, now + 10_000)]!;
          return (
            <li key={bb.band} className={on === i ? 'on' : ''}>
              <span className="opn-bf">
                <b>{O.bandText(bb.band)}</b> {f(bb.hz)}
              </span>
              <span className="opn-bnow">
                <b>{b.call}</b> {b.place}
                <span className="dim">{away(b)}</span>
              </span>
              <span className="opn-bnext dim">
                in {Math.ceil(B.left(now) / 1000)} s: {next.call}, {next.place}
              </span>
              <button className={`btn ${on === i ? 'on' : ''}`} type="button" aria-pressed={on === i} title={`Tune the receiver to ${f(bb.hz)} MHz, CW`} onClick={() => ctl.listen(bb.hz, 'the beacons, one every ten seconds')}>
                {on === i ? 'Listening' : 'Listen'}
              </button>
            </li>
          );
        })}
      </ul>
      <details className="opn-figs">
        <summary>All 18, and when each is next on {f(B.BEACON_BANDS[chosen]!.hz)} MHz</summary>
        <table className="opn-all">
          <tbody>
            {B.BEACONS.map((b, n) => {
              const t = B.nextOn(n, chosen, now);
              return (
                <tr key={b.call}>
                  <th scope="row">
                    <button className="opn-link" type="button" title={`Openings to ${b.call}`} onClick={() => ctl.showPlace({ label: `${b.call}, ${b.place}`, where: B.whereOf(b), source: b.grid })}>
                      {b.call}
                    </button>
                  </th>
                  <td>{b.place}</td>
                  <td>{away(b)}</td>
                  <td>{t <= now ? 'now' : new Date(t).toISOString().slice(11, 19)}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </details>
      <p className="opn-basis">
        Now and then one is off the air:{' '}
        <a href="https://www.ncdxf.org/beacon/" target="_blank" rel="noreferrer noopener">
          ncdxf.org/beacon
        </a>{' '}
        says which.
      </p>
    </div>
  );
}
