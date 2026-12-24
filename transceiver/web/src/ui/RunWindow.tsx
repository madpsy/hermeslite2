// The Run window: the FT run (ftqso.ts's run mode, the hunt, odd and even) in its own window. Start and stop it,
// see what it's doing and why, its numbers since it started, who to call now (the candidates), and its settings.

import { CallFlag } from './CallFlag';
import { useEffect, useState, useSyncExternalStore } from 'react';
import { create } from 'zustand';
import * as cand from '../engine/candidates';
import * as never from '../engine/never';
import * as cty from '../engine/cty';
import * as H from '../engine/hearing';
import * as LF from '../engine/logfields';
import * as P from '../engine/prefs';
import * as RS from '../engine/runstats';
import * as vfo from '../engine/vfo';
import * as V from '../engine/vfos';
import * as windows from '../engine/windows';
import * as D from '../engine/decoders/spec';
import * as ftqso from '../engine/ftqso';
import { FLIP_AFTER, FLIP_STAY, HUNT_AGAIN_MIN, HUNT_CALLS, IGNORE_AFTER, IGNORE_FOR_MIN, IGNORE_WITHIN_MIN, OPERATOR_MIN, type FtQso } from '../engine/ftqso';
import { useStation } from '../engine/station';
import { useStore } from '../store';
import * as decwin from './decwin';
import { CandidateTable, useCandidates, useFtState } from './Candidates';
import { PlaceFilters } from './PlaceFilters';
import * as watchctl from './watchctl';

export const RUN_WIN = 'ftrun';
const useRunWin = create<{ rx: number | null }>(() => ({ rx: null }));

/** The Run window opened (for this receiver's decoder, if given). */
export function openRun(rx: number | null = null): void {
  if (rx !== null) useRunWin.setState({ rx });
  windows.open(RUN_WIN, { size: { w: 1040, h: 720 }, at: P.get('ftRunWin'), onMoved: (g) => P.put('ftRunWin', g) });
}

const PROGRESS: Record<string, string> = {
  REPLYING: 'Calling',
  REPORT: 'Sending the report to',
  ROGER_REPORT: 'Sending R + report to',
  ROGERS: 'Sending RR73 to',
  SIGNOFF: 'Signing off with',
};

const hms = (ms: number) => new Date(ms).toISOString().slice(11, 19);
const dur = (ms: number) => {
  const m = Math.max(0, Math.floor(ms / 60_000));
  return m < 60 ? `${m} min` : `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, '0')}`;
};
const mmss = (ms: number) => {
  const s = Math.max(0, Math.ceil(ms / 1000));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
};

export function RunWindow() {
  const decoders = useStore((s) => s.decoders);
  const receivers = useStore((s) => s.receivers);
  const want = useRunWin((s) => s.rx);
  const ids = Object.keys(receivers).map(Number);
  // (the FT decoders: the one asked for, else one with Enable Tx on, else the first)
  const fts = Object.entries(decoders)
    .filter(([, d]) => d.kind === 'ft')
    .map(([k]) => Number(k));
  const live = ftqso.all().find(([rx, q]) => fts.includes(rx) && q.seq.auto)?.[0];
  const rx = want !== null && fts.includes(want) ? want : (live ?? fts[0] ?? null);
  const q = rx === null ? null : decwin.ftQsoOf(rx);
  if (rx === null || !q) {
    return (
      <div className="run run-empty">
        <p>No FT8, FT4, FT2 or FST4 decoder is running. Start one (Decode menu), then open this window from it, or press ▶ Run in its toolbar.</p>
      </div>
    );
  }
  return <Run key={rx} rx={rx} q={q} fts={fts} letter={(r) => V.letter(ids, r)} />;
}

function Run({ rx, q, fts, letter }: { rx: number; q: FtQso; fts: number[]; letter: (rx: number) => string }) {
  useSyncExternalStore(q.subscribe, q.getVersion);
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const t = window.setInterval(() => setNow(Date.now()), 500);
    return () => window.clearInterval(t);
  }, []);
  const [tab, setTab] = useState<'cands' | 'settings' | 'ignored' | 'never'>('cands');
  const [hearsOnly, setHearsOnly] = useState(false);
  const r = useStore((s) => s.receivers[rx]);
  const dial = r ? vfo.rxHz(r.params) : 0;
  const band = LF.bandOf(dial);
  const mode = D.MODE_NAME[q.mode];
  const me = useStation().call;
  const st = useFtState(rx);
  const c = useCandidates(st.decodes, band, mode, me, q, now, undefined, D.recentMs(q.mode));
  const spots = H.useHearing((x) => x.spots);
  const neverN = never.useNever((x) => x.list).length;
  const ignoredN = Object.keys(cand.useIgnore((x) => x.ignored)).length;
  const s = q.seq;
  const run = q.run;
  const cur = q.cur;
  const onAir = cur?.state === 'on';
  const running = s.auto;

  // What it's doing now: with the station in hand, its flag, call and country
  let doing: React.ReactNode;
  if (!running) doing = 'Stopped';
  else if (s.dxCall && s.ntx !== 6) {
    const e = cty.lookup(s.dxCall);
    doing = (
      <>
        {s.progress === 'CALLING' ? 'Calling' : (PROGRESS[s.progress] ?? 'Working')}
        <span className="run-dx">
          <CallFlag call={s.dxCall} />
          {s.dxCall}
          {e && <span className="run-dx-cty"> ({e.name})</span>}
        </span>
      </>
    );
  } else doing = 'Calling CQ';
  const awayAt = q.awayAt;
  const last = run.events.at(-1);

  // Who hears me: receivers spotting me on this band and mode in the last 20 min
  const hearers = new Map<string, number>();
  for (const x of spots) if (x.band === band && x.mode === mode && now - x.tMs <= cand.HEARS_MS) hearers.set(x.rx, Math.max(hearers.get(x.rx) ?? -99, x.snr ?? -99));
  const news = RS.newCounts(run);
  const hr = RS.huntRate(run);
  const tiles: [string, string, string][] = [
    ['QSOs', String(run.qsos.length), `Logged since ${hms(run.since)} UTC`],
    ['Rate', `${RS.rate(run, now).toFixed(0)}/h`, 'QSOs an hour (the last hour once the run is that long)'],
    ['Running', dur(now - run.since), 'Since the run was started or its numbers cleared'],
    ['New', `${news.cont} · ${news.dxcc} · ${news.grid}`, 'New on the band when logged: continents · countries · squares'],
    ['Hunted', hr === null ? '—' : `${run.qsos.filter((x) => x.hunted).length}/${run.hunts}`, 'Stations the hunt called, and how many of them were worked'],
    ['Gave up', String(run.giveUps), 'Stations given up on (no answer in the calls allowed)'],
    ['Overs', `${run.overs}`, `My transmissions, ${run.cqs} of them CQ`],
    ['Odd/even', String(run.flips), 'Moves between the odd and even cycles'],
    ['Hear me', String(hearers.size), `Stations reporting me on ${band} ${mode} in the last 20 min (PSK Reporter)`],
    ['Ready', String(c.ready), 'Candidates calling CQ or free that hear me'],
    ['Ignored', String(ignoredN), 'Stations that hear me and never answered'],
  ];

  return (
    <div className={`run ${running ? 'running' : ''} ${onAir ? 'onair' : ''}`}>
      <header className="run-head">
        {fts.length > 1 && (
          <select className="run-dec" aria-label="Decoder" value={rx} onChange={(e) => useRunWin.setState({ rx: Number(e.target.value) })}>
            {fts.map((x) => (
              <option key={x} value={x}>
                {letter(x)} {D.MODE_NAME[ftqso.existing(x)?.mode ?? 'ft8']}
              </option>
            ))}
          </select>
        )}
        <div className="run-where">
          <b>
            {letter(rx)} {mode}
          </b>
          <span>
            {band} · {(dial / 1e3).toFixed(1)} kHz
          </span>
        </div>
        {running ? (
          <>
            <button className="btn run-stop" title="Enable Tx off: the over on the air finishes, nothing after it" onClick={() => q.stopRun(false)}>
              ■ Stop
            </button>
            <button className="btn run-halt" title="Halt Tx: the over on the air cut now, Enable Tx off" onClick={() => q.stopRun(true)}>
              Halt
            </button>
          </>
        ) : (
          <button className="btn run-start" title="Auto Seq on, callers answered, CQ (or the QSO in hand), Enable Tx on: the run goes on by itself until stopped or Away stop" onClick={() => q.startRun()}>
            ▶ Start
          </button>
        )}
        <div className="run-state" role="status">
          <div className="run-doing">
            {onAir && <span className="run-air">ON AIR</span>}
            {doing}
            <span className="run-side">{s.txFirst ? 'even' : 'odd'}</span>
          </div>
          <div className="run-last" title={last ? `${hms(last.ms)} UTC` : undefined}>
            {onAir ? cur!.sent || cur!.text : (q.note || last?.text) ?? ''}
          </div>
        </div>
        {running && awayAt !== null && (
          <div className={`run-away ${awayAt - now < 120_000 ? 'soon' : ''}`} title={`Away stop: Enable Tx goes off ${s.s.operatorMin} min after your last key or click; any click in a window of the page starts it again`}>
            Away stop
            <b>{mmss(awayAt - now)}</b>
          </div>
        )}
      </header>
      <div className="run-body">
        <section className="run-left">
          <div className="run-tiles">
            {tiles.map(([k, v, t]) => (
              <div key={k} className="run-tile" title={t}>
                <span>{k}</span>
                <b>{v}</b>
              </div>
            ))}
            <button className="btn run-clear" title="The numbers and the activity started again from now (the run itself goes on)" onClick={() => q.clearRun()}>
              Clear
            </button>
          </div>
          <div className="run-feed" aria-label="Activity">
            <div className="run-sub">Activity</div>
            <ol>
              {[...run.events].reverse().map((e, i) => (
                <li key={`${e.ms}-${i}`} className={/^(Logged|QSO complete) /.test(e.text) ? 'ok' : /No answer|ignored|Away|watchdog|cut|refused|Halt/i.test(e.text) ? 'warn' : ''}>
                  <time>{hms(e.ms)}</time>
                  <span>{e.text}</span>
                </li>
              ))}
              {!run.events.length && <li className="none">Nothing yet: ▶ Start, or work stations as usual</li>}
            </ol>
          </div>
          <div className="run-qsos" aria-label="QSOs this run">
            <div className="run-sub">QSOs this run</div>
            <ol>
              {[...run.qsos].reverse().map((x, i) => (
                <li key={`${x.ms}-${i}`}>
                  <time>{hms(x.ms)}</time>
                  <span className="run-flag">
                    <CallFlag call={x.call} />
                  </span>
                  <b title={cty.lookup(x.call)?.name}>{x.call}</b>
                  <span className="run-band">{x.band}</span>
                  {x.news.map((n) => (
                    <span key={n} className={`nw nw-${n}`}>
                      {n === 'cont' ? 'CONT' : n === 'dxcc' ? 'DXCC' : 'SQ'}
                    </span>
                  ))}
                  {x.hunted && <span className="run-hunted">hunted</span>}
                </li>
              ))}
              {!run.qsos.length && <li className="none">None yet</li>}
            </ol>
          </div>
        </section>
        <section className="run-right">
          <div className="seg run-tabs" role="tablist">
            <button role="tab" aria-selected={tab === 'cands'} className={`btn ${tab === 'cands' ? 'on' : ''}`} onClick={() => setTab('cands')}>
              Candidates {c.ready ? <span className="run-ready">{c.ready}</span> : null}
            </button>
            <button role="tab" aria-selected={tab === 'settings'} className={`btn ${tab === 'settings' ? 'on' : ''}`} onClick={() => setTab('settings')}>
              Settings
            </button>
            <button role="tab" aria-selected={tab === 'ignored'} className={`btn ${tab === 'ignored' ? 'on' : ''}`} onClick={() => setTab('ignored')}>
              Ignored ({ignoredN})
            </button>
            <button role="tab" aria-selected={tab === 'never'} className={`btn ${tab === 'never' ? 'on' : ''}`} title="Callsigns and prefixes the run never calls or answers" onClick={() => setTab('never')}>
              Never ({neverN})
            </button>
          </div>
          {tab === 'cands' && (
            <div className="run-pane">
              <div className="run-panebar">
                <span>
                  Heard in the last 2 min, not worked on {band}
                  {c.feed === 'live' ? '' : c.feed === 'off' ? ' · no callsign: who hears me not known' : ` · PSK Reporter ${c.feed}`}
                </span>
                <label className="dec-check">
                  <input type="checkbox" checked={hearsOnly} onChange={(e) => setHearsOnly(e.target.checked)} />
                  Hearing me only
                </label>
              </div>
              <div className="run-cands">
                <CandidateTable c={c} q={q} at={{ band, mode }} now={now} hearsOnly={hearsOnly} />
              </div>
            </div>
          )}
          {tab === 'settings' && <RunSettings q={q} />}
          {tab === 'ignored' && <IgnoreList forMin={s.s.ignoreForMin} />}
          {tab === 'never' && <NeverList />}
        </section>
      </div>
    </div>
  );
}

/** A setting: its name, its control, a line on what it does. */
function Row({ name, help, children }: { name: string; help: string; children: React.ReactNode }) {
  return (
    <div className="run-row">
      <span className="run-lab">{name}</span>
      <div className="run-ctl">{children}</div>
      <span className="run-help">{help}</span>
    </div>
  );
}

const minText = (n: number) => (n === 0 ? 'until removed' : n < 60 ? `${n} min` : n < 1440 ? `${n / 60} h` : n === 1440 ? '1 day' : `${n / 1440} days`);

function RunSettings({ q }: { q: FtQso }) {
  const set = q.seq.s;
  const pick = <T extends string | number>(v: T, opts: [T, string][], put: (v: T) => void, label: string) => (
    <select aria-label={label} value={v} onChange={(e) => put((typeof v === 'number' ? Number(e.target.value) : e.target.value) as T)}>
      {opts.map(([k, t]) => (
        <option key={k} value={k}>
          {t}
        </option>
      ))}
    </select>
  );
  const flag = (v: boolean, put: (v: boolean) => void, label: string) => (
    <label className="dec-check">
      <input type="checkbox" checked={v} onChange={(e) => put(e.target.checked)} />
      {label}
    </label>
  );
  return (
    <div className="run-pane run-settings">
      <h3>Safety</h3>
      <Row name="Away stop" help="Enable Tx off this long after your last key or click in any window of the page, however many QSOs; a QSO in hand finished first (3 min at most; FST4: 6 periods). Never off.">
        {pick(set.operatorMin, OPERATOR_MIN.map((n) => [n, n < 60 ? `${n} min` : `${n / 60} h`]), (v) => q.act((x) => (x.s.operatorMin = v)), 'Away stop')}
      </Row>
      <Row name="Watchdog" help="Operating by hand: Enable Tx off after this long with the same message going out (it starts again with each new one). 0: off. A run started here isn't stopped by it: Away stop is its limit.">
        <input type="number" min={0} max={99} value={set.watchdogMin} onChange={(e) => q.act((x) => (x.s.watchdogMin = Math.max(0, Math.min(99, Math.round(Number(e.target.value) || 0)))))} /> min
      </Row>

      <h3>Hunting</h3>
      <Row name="Hunt" help="When nobody answers my CQ: call the best station heard instead of another CQ into silence.">
        {flag(set.hunt, (v) => q.act((x) => (x.s.hunt = v)), 'Hunt when nobody calls')}
      </Row>
      <Row name="Chase" help="Stations calling CQ, or those and stations just finishing a QSO with another (their RR73 or 73).">
        {pick(set.huntWho, [['cq', 'CQ only'], ['free', 'CQ and finishing']], (v) => q.act((x) => (x.s.huntWho = v)), 'Chase')}
      </Row>
      <Row name="Ranked by" help="Hears me first: every station PSK Reporter shows hearing me before any not known; one shown not hearing me, never.">
        {pick(set.huntBy, [['hears', 'hears me first'], ['only', 'hears me only'], ['signal', 'signal only']], (v) => q.act((x) => (x.s.huntBy = v)), 'Ranked by')}
      </Row>
      <Row name="Priority" help="What's new on the band in the logbook comes first, in this order; then the ranking above. With hears me first, a station that hears me comes before any that doesn't say, and the priority orders each of the two.">
        <Priority value={set.huntPriority} onChange={(v) => q.act((x) => (x.s.huntPriority = v))} />
      </Row>
      <Row name="Want" help="Stations worked on this band and mode are never called. Narrow it to only what's new.">
        {pick(set.huntNeed, [['any', 'any not worked'], ['new', 'a new country or square'], ['dxcc', 'a new country']], (v) => q.act((x) => (x.s.huntNeed = v)), 'Want')}
      </Row>
      <Row name="Where" help="Only these continents and countries hunted (none chosen: anywhere). Stations calling me are still answered.">
        <PlaceFilters
          what="stations hunted"
          f={{ countries: cand.placesOf(set.huntCountries, '').countries, continents: cand.placesOf('', set.huntContinents).continents }}
          onChange={(f) =>
            q.act((x) => {
              x.s.huntCountries = cand.joinPlaces(f.countries);
              x.s.huntContinents = cand.joinPlaces(f.continents);
            })
          }
        />
        <WantedPlaces onPick={(countries) => q.act((x) => (x.s.huntCountries = cand.joinPlaces(countries)))} />
        {flag(set.skipHome, (v) => q.act((x) => (x.s.skipHome = v)), 'Skip my own country')}
      </Row>
      <Row name="Give up after" help="Calls to a station the hunt chose, unanswered, before moving on.">
        {pick(set.huntCalls, HUNT_CALLS.map((n) => [n, `${n} ${n === 1 ? 'call' : 'calls'}`]), (v) => q.act((x) => (x.s.huntCalls = v)), 'Hunt give up after')}
      </Row>
      <Row name="Try again after" help="A station that didn't answer isn't called again for this long.">
        {pick(set.huntAgainMin, HUNT_AGAIN_MIN.map((n) => [n, `${n} min`]), (v) => q.act((x) => (x.s.huntAgainMin = v)), 'Try again after')}
      </Row>
      <Row name="Squares" help="Stations heard without a locator looked up (through the server, each once, with a QRZ.com or HamQTH account set).">
        {flag(set.qrzGrids, (v) => q.act((x) => (x.s.qrzGrids = v)), 'Squares looked up')}
      </Row>

      <h3>Odd and even</h3>
      <Row name="Move" help="Sending in one cycle I can't hear, nor be heard by, the stations sending in it. Between QSOs, move to the other. Never with Tx even/1st frozen (right-click it).">
        {pick(set.flip, [['smart', 'smart'], ['every', 'every so many overs'], ['off', 'never']], (v) => q.act((x) => (x.s.flip = v)), 'Odd and even')}
      </Row>
      {set.flip !== 'off' && (
        <Row name="After" help={set.flip === 'every' ? 'Overs on a cycle before moving.' : 'CQs in a row nobody answered, then try the other cycle.'}>
          {pick(set.flipAfter, FLIP_AFTER.map((n) => [n, `${n} ${set.flip === 'every' ? 'overs' : 'CQs unanswered'}`]), (v) => q.act((x) => (x.s.flipAfter = v)), 'After')}
        </Row>
      )}
      {set.flip === 'smart' && (
        <Row name="Stay" help="At least this many overs on a cycle before moving for the stations heard in the other (worth half as much again).">
          {pick(set.flipStay, FLIP_STAY.map((n) => [n, `${n} overs`]), (v) => q.act((x) => (x.s.flipStay = v)), 'Stay')}
        </Row>
      )}

      <h3>Ignore list</h3>
      <Row name="Ignore after" help="A station PSK Reporter says hears me, given up on this many times by the hunt within the time, is never hunted again until it comes off.">
        {pick(set.ignoreAfter, IGNORE_AFTER.map((n) => [n, n === 0 ? 'never' : `${n} attempts`]), (v) => q.act((x) => (x.s.ignoreAfter = v)), 'Ignore after')}
        {set.ignoreAfter > 0 && pick(set.ignoreWithinMin, IGNORE_WITHIN_MIN.map((n) => [n, `within ${minText(n)}`]), (v) => q.act((x) => (x.s.ignoreWithinMin = v)), 'Within')}
      </Row>
      {set.ignoreAfter > 0 && (
        <Row name="Kept for" help="Conditions change: then it may be hunted again.">
          {pick(set.ignoreForMin, IGNORE_FOR_MIN.map((n) => [n, minText(n)]), (v) => q.act((x) => (x.s.ignoreForMin = v)), 'Kept for')}
        </Row>
      )}
    </div>
  );
}

const NEWS: cand.New[] = ['cont', 'dxcc', 'grid'];

/** The hunt's priority: up to three of a new continent, country, square, in order ('—' ends it). */
function Priority({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const list = cand.priorityOf(value);
  const set = (i: number, v: string) => {
    const next = list.slice(0, i);
    if (v) next.push(v as cand.New);
    for (const x of list.slice(i + 1)) if (v && x !== v) next.push(x);
    onChange(next.join(','));
  };
  return (
    <span className="run-prio">
      {[0, 1, 2].slice(0, list.length + 1).map((i) => (
        <select key={i} aria-label={`Priority ${i + 1}`} value={list[i] ?? ''} onChange={(e) => set(i, e.target.value)}>
          <option value="">{i === 0 ? 'none' : '—'}</option>
          {NEWS.filter((n) => n === list[i] || !list.slice(0, i).includes(n)).map((n) => (
            <option key={n} value={n}>
              {cand.NEW_TEXT[n]}
            </option>
          ))}
        </select>
      ))}
    </span>
  );
}

/** The stations ignored (they hear me and never answered): taken off one, several or all at a time. */
function IgnoreList({ forMin }: { forMin: number }) {
  const ignored = cand.useIgnore((s) => s.ignored);
  const [picked, setPicked] = useState<string[]>([]);
  useEffect(() => {
    cand.expireIgnored(forMin * 60_000);
    const t = window.setInterval(() => cand.expireIgnored(forMin * 60_000), 60_000);
    return () => window.clearInterval(t);
  }, [forMin]);
  const calls = Object.keys(ignored).sort((a, b) => ignored[b]!.at - ignored[a]!.at);
  const toggle = (c: string) => setPicked(picked.includes(c) ? picked.filter((x) => x !== c) : [...picked, c]);
  return (
    <div className="run-pane run-ign">
      <div className="run-panebar">
        <span>Stations that hear me (PSK Reporter) and never answered the hunt: not hunted while listed{forMin ? `, each for ${minText(forMin)}` : ''}</span>
        <button className="btn" disabled={!picked.length} onClick={() => (cand.unignore(picked), setPicked([]))}>
          Remove {picked.length || ''}
        </button>
        <button className="btn" disabled={!calls.length} onClick={() => (cand.unignore('all'), setPicked([]))}>
          Remove all
        </button>
      </div>
      <table className="cand-table">
        <thead>
          <tr>
            <th></th>
            <th>Call</th>
            <th>Band</th>
            <th>Since (UTC)</th>
            <th className="num">Attempts</th>
          </tr>
        </thead>
        <tbody>
          {calls.map((c) => (
            <tr key={c} className={picked.includes(c) ? 'picked' : ''} onClick={() => toggle(c)}>
              <td>
                <input type="checkbox" aria-label={`Pick ${c}`} checked={picked.includes(c)} onChange={() => toggle(c)} onClick={(e) => e.stopPropagation()} />
              </td>
              <td className="dec-cand-call">{c}</td>
              <td>{ignored[c]!.band}</td>
              <td>{new Date(ignored[c]!.at).toISOString().slice(5, 16).replace('T', ' ')}</td>
              <td className="num">{ignored[c]!.n}</td>
            </tr>
          ))}
        </tbody>
      </table>
      {!calls.length && <div className="dec-cand-none">Nobody ignored</div>}
    </div>
  );
}

/** The never-answer list (never.ts): calls and prefixes typed here, or added from a decode. */
function NeverList() {
  const list = never.useNever((s) => s.list);
  const [typed, setTyped] = useState('');
  const [bad, setBad] = useState<string[]>([]);
  return (
    <div className="run-pane run-ign">
      <div className="run-panebar">
        <span>Never called or answered by the run, until you take them off. A double-click on one still works</span>
      </div>
      <form
        className="run-panebar"
        onSubmit={(e) => {
          e.preventDefault();
          const b = never.add(typed);
          setBad(b);
          setTyped(b.join(' '));
        }}
      >
        <input type="text" autoCapitalize="characters" spellCheck={false} aria-label="Calls or prefixes to never answer" placeholder="K1ABC or UA9" value={typed} onChange={(e) => setTyped(e.target.value)} />
        <button className="btn" disabled={!typed.trim()} title="A whole callsign (it with any /P or prefix too), or a prefix: UA9 is every call starting with it">
          Add
        </button>
        <span role="alert">{bad.length > 0 && `Not a callsign or prefix: ${bad.join(' ')}`}</span>
      </form>
      <table className="cand-table">
        <thead>
          <tr>
            <th>Call or prefix</th>
            <th>Since (UTC)</th>
            <th></th>
          </tr>
        </thead>
        <tbody>
          {[...list].reverse().map((n) => (
            <tr key={n.p}>
              <td className="dec-cand-call">{n.p}</td>
              <td>{n.at ? new Date(n.at).toISOString().slice(0, 16).replace('T', ' ') : ''}</td>
              <td>
                <button className="btn" onClick={() => never.remove([n.p])}>
                  Remove
                </button>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      {!list.length && <div className="dec-cand-none">Nobody yet. Type a call or a prefix, or right-click a decode (hold a finger on it)</div>}
    </div>
  );
}

/** The hunt's countries from the wanted list (Notifications → Watching): its entries switched on, their entities. */
function WantedPlaces({ onPick }: { onPick: (countries: string[]) => void }) {
  const c = useSyncExternalStore(watchctl.onCfg, watchctl.cfg);
  const names = [...new Set(c.wanted.filter((w) => w.on).flatMap((w) => w.entities))];
  return (
    <button className="btn" disabled={!names.length} title={names.length ? `Hunt only ${names.join(', ')}` : 'Nothing on your wanted list (Notifications → Watching)'} onClick={() => onPick(names)}>
      From my wanted list{names.length ? ` (${names.length})` : ''}
    </button>
  );
}
