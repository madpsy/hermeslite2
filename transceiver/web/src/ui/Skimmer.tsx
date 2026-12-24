// The skimmer's panel: which bands and modes it listens for (the order is their priority for DDCs), how deep each
// mode is decoded, what each has decoded (its last cycle and its total), where each band is heard, and whether the
// decoding keeps up. engine/skim/ does the work.

import { useState, useSyncExternalStore } from 'react';
import { MODE, MODES, dialOf, modesOn, type SkimMode } from '../engine/skim/modes';
import { MAX_THREADS, autoThreads, move, tick, type SkimSettings } from '../engine/skim/settings';
import { skimmer, type View } from '../engine/skim/skimmer';
import { cell, sum, type Cell } from '../engine/skim/stats';
import { fixes } from '../engine/skim/timing';
import { gainDb } from '../engine/n2adr';
import { useSettings } from '../engine/reporting';
import { useStation } from '../engine/station';
import { useStore } from '../store';
import { openQsos } from './FtQsos';
import { openSkimMap } from './SkimMap';
import { openWsprMap } from './WsprMap';

/** Cut by the receive filters this much: said. */
const LOSS_DB = 6;

export function useSkimmer(): View {
  const s = skimmer();
  return useSyncExternalStore(s.subscribe, s.get);
}

const put = (s: SkimSettings) => skimmer().set(s);
const secs = (ms: number) => (ms < 9950 ? (ms / 1000).toFixed(1) : String(Math.round(ms / 1000)));
/** A total, short enough for its cell. */
export const short = (n: number) => (n < 10_000 ? n.toLocaleString('en-GB') : n < 1e6 ? `${n < 1e5 ? (n / 1e3).toFixed(1) : Math.round(n / 1e3)}k` : `${(n / 1e6).toFixed(1)}M`);

/** The mark on the panel's title, seen when it's collapsed too. */
export function SkimMark() {
  const { level } = useSkimmer();
  if (level === 'ok') return null;
  return <span className={`panel-mark ${level}`}>{level === 'behind' ? 'falling behind' : 'close to falling behind'}</span>;
}

export function SkimmerPanel() {
  const v = useSkimmer();
  const s = v.settings;
  const status = useStore((x) => x.status);
  const radio = useStore((x) => x.radios.find((r) => r.radioId === x.bound));
  const station = useStation();
  const reports = useSettings();
  const [over, setOver] = useState<string | null>(null);
  const [drag, setDrag] = useState<string | null>(null);
  const n2adr = radio?.filterBoard === 'n2adr';
  const auto = (radio?.ocRxFilter || 'manual') === 'auto';
  const on = v.state === 'running';
  const ticked = s.bands.filter((b) => b.modes.length > 0);
  const own = ticked.filter((b) => v.bands[b.band]?.ddc && !v.bands[b.band]!.shared).length;
  const waiting = ticked.filter((b) => on && v.bands[b.band] && !v.bands[b.band]!.ddc);
  const cores = navigator.hardwareConcurrency || 4;
  const threads = s.threads || autoThreads(cores);
  const loss = (band: string) => (n2adr && status ? Math.max(...modesOn(band).map((m) => -gainDb(status.rxOc, dialOf(band, m)!))) : 0);
  const noStation = !station.call || !station.locator;
  // (off here, and the radio's skimmer running all the same: another page's, or another session's)
  const others = useStore((x) => v.state === 'off' && !!x.windows?.windows.some((w) => w.skim.length > 0));

  const drop = (to: string) => {
    if (drag && drag !== to) put(move(s, drag, to));
    setDrag(null);
    setOver(null);
  };

  return (
    <section className="rxstrip rxp skim" aria-label="Skimmer">
      <div className="skim-row">
        <button className={`btn ${s.on ? 'on' : ''}`} aria-pressed={s.on} title={s.on ? 'Stop the skimmer' : 'Listen for the ticked modes on the ticked bands, all at once, and decode them here'} onClick={() => put({ ...s, on: !s.on })}>
          {s.on ? 'On' : 'Off'}
        </button>
        <span className="skim-state" role="status">
          {others ? (
            'Off here, but another page runs this radio’s skimmer'
          ) : v.state === 'off' ? (
            `${ticked.length} band${ticked.length === 1 ? '' : 's'} ticked`
          ) : v.state === 'no radio' ? (
            'Waiting for a radio'
          ) : v.state === 'elsewhere' ? (
            'Another page runs this radio’s skimmer'
          ) : (
            <span title={`Its own DDCs: ${own} (the lowest priority: given up when a receiver or a spectrum needs one). The busiest of its ${v.threads} decoding threads is at work ${Math.round(v.busy * 100)}% of the time.`}>
              <b>{own}</b> DDC{own === 1 ? '' : 's'} · <b>{v.threads}</b> thread{v.threads === 1 ? '' : 's'} · <b>{(v.kbps / 1000).toFixed(1)}</b> Mb/s
            </span>
          )}
        </span>
        {v.state === 'elsewhere' && (
          <button className="btn" onClick={() => skimmer().take()}>
            Run it here
          </button>
        )}
        {(others || v.state === 'elsewhere') && (
          <button className="btn" title="Turn the radio’s skimmer off, whichever page runs it (that page turns its own off too)" onClick={() => skimmer().stopRadio()}>
            Turn it off
          </button>
        )}
      </div>

      {v.error && <div className="skim-alert">{v.error}</div>}
      {MODES.filter((m) => v.timing[m.id].level !== 'ok').map((m) => {
        const t = v.timing[m.id];
        return (
          <div key={m.id} className={`skim-alert ${t.level}`} role="alert">
            {t.level === 'behind'
              ? `${m.name} decoding is falling behind: ${t.ms !== null ? `${secs(t.ms)} s of its ${m.periodMs / 1000} s` : 'no cycle finished yet'}${t.dropped ? `; ${t.dropped} cycle${t.dropped === 1 ? '' : 's'} dropped in 10 minutes (${t.bands.join(', ')} m)` : ''}.`
              : `${m.name} decoding takes ${secs(t.ms ?? 0)} s of its ${m.periodMs / 1000} s: close to falling behind.`}
            <div className="skim-row">
              Try
              {fixes(s, m.id, threads, cores).map((f) => (
                <button key={f.text} className="btn" onClick={() => put(f.to)}>
                  {f.text}
                </button>
              ))}
            </div>
          </div>
        );
      })}

      <div className="skim-wrap">
      <table className="skim-grid">
        <thead>
          <tr>
            <th className="skim-c-band">Band</th>
            {MODES.map((m) => {
              const t = v.timing[m.id];
              const all = s.bands.filter((b) => modesOn(b.band).includes(m.id));
              const every = all.every((b) => b.modes.includes(m.id));
              return (
                <th key={m.id}>
                  <button className="skim-name" title={every ? `No ${m.name} on any band` : `${m.name} on every band that has it`} onClick={() => put(all.reduce((x, b) => tick(x, b.band, m.id, !every), s))}>
                    {m.name}
                  </button>
                  {m.depth === null ? (
                    // (none to choose: as tall as the others' all the same, so that the names are in line)
                    <select className="skim-depth none" aria-hidden disabled tabIndex={-1} />
                  ) : (
                    <select
                      className="skim-depth"
                      value={s.depth[m.id]}
                      aria-label={`${m.name} decoding depth`}
                      title={`${m.name}’s decoding depth, on every band: 1 fast, 2 normal, 3 deep (more of the weak ones; several times the work on a busy band)`}
                      onChange={(e) => put({ ...s, depth: { ...s.depth, [m.id]: Number(e.target.value) } })}
                    >
                      {[1, 2, 3].map((d) => (
                        <option key={d} value={d}>
                          {d}
                        </option>
                      ))}
                    </select>
                  )}
                  {on && (
                    <div title={t.ms === null ? `No ${m.name} cycle decoded yet` : `The last cycle’s decoding took ${secs(t.ms)} s of the ${m.periodMs / 1000} s there are, from its last sample to the last band being done`}>
                      <div className={`skim-bar ${t.level}`}>
                        <i style={{ width: `${Math.min(100, ((t.ms ?? 0) / m.periodMs) * 100)}%` }} />
                      </div>
                      <span className={`skim-time ${t.level}`}>{t.ms === null ? '–' : `${secs(t.ms)} s`}</span>
                    </div>
                  )}
                </th>
              );
            })}
            <th className="skim-c-ddc">DDC</th>
          </tr>
        </thead>
        <tbody>
          {s.bands.map((b) => {
            const has = modesOn(b.band);
            const st = v.bands[b.band];
            const db = b.modes.length ? loss(b.band) : 0;
            const tot = sum(v.figures, { band: b.band });
            return (
              <tr
                key={b.band}
                className={`${b.modes.length ? '' : 'off'} ${over === b.band && drag !== b.band ? 'over' : ''}`}
                onDragOver={(e) => drag && (e.preventDefault(), setOver(b.band))}
                onDrop={(e) => (e.preventDefault(), drop(b.band))}
              >
                <td>
                  <span
                    className="skim-grip"
                    draggable
                    tabIndex={0}
                    role="button"
                    aria-label={`${b.band} m: move (arrow keys)`}
                    title="Drag (or the arrow keys) to set the order: with too few DDCs, the bands at the bottom go without first"
                    onDragStart={(e) => (e.dataTransfer.setData('text/plain', b.band), (e.dataTransfer.effectAllowed = 'move'), setDrag(b.band))}
                    onDragEnd={() => (setDrag(null), setOver(null))}
                    onKeyDown={(e) => {
                      const i = s.bands.indexOf(b) + (e.key === 'ArrowUp' ? -1 : e.key === 'ArrowDown' ? 1 : 0);
                      if (i === s.bands.indexOf(b)) return;
                      e.preventDefault();
                      const to = s.bands[i];
                      if (to) put(move(s, b.band, to.band));
                    }}
                  >
                    ⠿
                  </span>
                  <button
                    className="skim-name"
                    title={`${b.modes.length === has.length ? 'Nothing' : 'Every mode it has'} on ${b.band} m${tot.total ? ` · ${short(tot.total)} decodes` : ''}`}
                    onClick={() => put(has.reduce((x, m) => tick(x, b.band, m, b.modes.length !== has.length), s))}
                  >
                    {b.band}
                  </button>
                </td>
                {MODES.map((m) => (
                  <td key={m.id}>{has.includes(m.id) && <ModeCell band={b.band} mode={m.id} on={b.modes.includes(m.id)} c={cell(v.figures, b.band, m.id)} set={(x) => put(tick(s, b.band, m.id, x))} />}</td>
                ))}
                <td className="skim-ddc">
                  {!b.modes.length || !on || !st ? (
                    ''
                  ) : !st.ddc ? (
                    <span className="warn-text" title="Every DDC is in use by receivers, spectra, programs or the bands above it">
                      no DDC free
                    </span>
                  ) : (
                    <span title={st.shared ? 'On a DDC a receiver or a spectrum has anyway: it costs nothing' : 'A DDC of its own, as narrow as it needs'}>
                      {st.shared ? `shares ${st.ddc - 1}` : `${st.ddc - 1}: ${Math.round(st.rate / 1e3)}k`}
                    </span>
                  )}
                  {db >= LOSS_DB && (
                    <span className="warn-text" title="The receive filters switched in now cut this band (RX filters)">
                      filters −{Math.round(db)} dB
                    </span>
                  )}
                </td>
              </tr>
            );
          })}
        </tbody>
        <tfoot>
          <tr title={`Since ${new Date(v.figures.since).toLocaleString('en-GB', { timeZone: 'UTC' })} UTC`}>
            <td>All</td>
            {MODES.map((m) => {
              const t = sum(v.figures, { mode: m.id });
              return (
                <td key={m.id}>
                  <div className="skim-cell">
                    <span />
                    <span className="skim-last">{t.last}</span>
                    <span className="skim-total">{short(t.total)}</span>
                  </div>
                </td>
              );
            })}
            <td className="skim-ddc">
              <span className="skim-total">{short(sum(v.figures, {}).total)}</span>
            </td>
          </tr>
        </tfoot>
      </table>
      </div>

      <div className="skim-row">
        <button className="btn" title="The stations the skimmer has heard, on a map or as a table: its own window" onClick={openSkimMap}>
          Map
        </button>
        <button className="btn" title="The QSOs it hears going on (FT8, FT4, FT2 and JS8), as a table or on a map: their own window" onClick={() => openQsos('skim')}>
          QSOs
        </button>
        <button className="btn" title="The WSPR stations it hears, as a table or on a map by SNR: their own window" onClick={() => openWsprMap('skimmer')}>
          WSPR
        </button>
        <button className="btn" title="The figures from nothing again (who has been heard stays)" onClick={() => skimmer().resetFigures()}>
          Reset counts
        </button>
      </div>
      {waiting.length > 0 && <div className="dim skim-row">Not heard, for want of a DDC: {waiting.map((b) => `${b.band} m`).join(', ')}.</div>}
      <div className="skim-row">
        <label className="dec-check" title={reports.psk ? 'Its spots to PSK Reporter, as this session’s station' : 'The session’s own switch (Station) is off: nothing is sent whatever this says'}>
          <input type="checkbox" checked={s.psk} onChange={(e) => put({ ...s, psk: e.target.checked })} />
          PSK Reporter
        </label>
        <label className="dec-check" title={reports.wsprnet ? 'Its WSPR spots to WSPRnet, as this session’s station' : 'The session’s own switch (Station) is off: nothing is sent whatever this says'}>
          <input type="checkbox" checked={s.wsprnet} onChange={(e) => put({ ...s, wsprnet: e.target.checked })} />
          WSPRnet
        </label>
      </div>
      {noStation && (s.psk || s.wsprnet) && <div className="warn-text skim-row">Nothing is reported until the station’s callsign and locator are set.</div>}
      {!noStation && ((s.psk && !reports.psk) || (s.wsprnet && !reports.wsprnet)) && (
        <div className="warn-text skim-row">The session’s own reporting is off for {[s.psk && !reports.psk && 'PSK Reporter', s.wsprnet && !reports.wsprnet && 'WSPRnet'].filter(Boolean).join(' and ')}.</div>
      )}
      <div className="skim-row">
        {n2adr && (
          <label
            className="dec-check"
            title={`The automatic receive filters pass the skimmer’s bands as well as the receivers’.${auto ? '' : ' (The RX filters are set by hand or by the band: never touched.)'} On 160 m the high-pass comes out, letting medium-wave broadcast into the ADC; the highest band sets the low-pass.`}
          >
            <input type="checkbox" checked={s.openFilters} onChange={(e) => put({ ...s, openFilters: e.target.checked })} />
            Open the RX filters for it
          </label>
        )}
        <label className="dec-check" title={`Decoding threads, its own. Auto: all but three of this computer’s ${cores}, eight at most.`}>
          Threads
          <select value={s.threads} onChange={(e) => put({ ...s, threads: Number(e.target.value) })}>
            <option value={0}>Auto ({autoThreads(cores)})</option>
            {Array.from({ length: Math.min(MAX_THREADS, Math.max(cores, s.threads)) }, (_, i) => (
              <option key={i + 1} value={i + 1}>
                {i + 1}
              </option>
            ))}
          </select>
        </label>
      </div>
    </section>
  );
}

function ModeCell({ band, mode, on, c, set }: { band: string; mode: SkimMode; on: boolean; c: Cell; set: (on: boolean) => void }) {
  const m = MODE[mode];
  const lines = [
    `${m.name} on ${(dialOf(band, mode)! / 1e6).toFixed(4).replace(/0$/, '')} MHz`,
    ...(c.cycles
      ? [
          `Last cycle: ${c.last} decode${c.last === 1 ? '' : 's'}`,
          `Total: ${c.total.toLocaleString('en-GB')} in ${c.cycles.toLocaleString('en-GB')} cycles (${(c.total / c.cycles).toFixed(1)} a cycle, ${c.best} at best)`,
          ...(c.lo !== null && c.hi !== null ? [`SNR ${c.lo} to ${c.hi} dB`] : []),
        ]
      : []),
    ...(c.short ? [`${c.short} cycle${c.short === 1 ? '' : 's'} with too much missing (transmitting, or no DDC)`] : []),
    ...(c.dropped ? [`${c.dropped} dropped: decoding was behind`] : []),
  ];
  return (
    <label className="skim-cell" title={lines.join('\n')}>
      <input type="checkbox" checked={on} aria-label={`${m.name} on ${band} m`} onChange={(e) => set(e.target.checked)} />
      <span className="skim-last">{on && c.cycles ? c.last : ''}</span>
      {c.total > 0 && <span className="skim-total">{short(c.total)}</span>}
    </label>
  );
}
