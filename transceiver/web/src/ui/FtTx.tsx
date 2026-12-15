// A decoder window's transmitting, as WSJT-X's: Enable Tx and Halt Tx, the slot (Tx even/1st), the Tx and Rx audio
// frequencies, the DX call and grid, the report, the six messages (each selectable, editable, and sent at once with
// its "Tx N" button), Auto Seq and the CQ reply choice; the flow options behind ⚙; the log dialog. The QSO itself
// runs in the main window (ftqso.ts), so it goes on with this window closed.

import { useEffect, useState, useSyncExternalStore } from 'react';
import { FLIP_AFTER, FLIP_STAY, HUNT_AGAIN_MIN, HUNT_CALLS, IGNORE_AFTER, IGNORE_FOR_MIN, IGNORE_WITHIN_MIN, MAX_CALLS, OPERATOR_MIN, type FtQso } from '../engine/ftqso';
import * as cand from '../engine/candidates';
import { PlaceFilters } from './PlaceFilters';
import { RESPOND, type Respond, type SpecOp } from '../engine/ftseq';
import * as LB from '../engine/logbook';
import { openLog } from './Logbook';
import * as datatx from '../engine/datatx';

const SPECOPS: [SpecOp, string][] = [
  ['NONE', 'None'],
  ['NA_VHF', 'NA VHF contest'],
  ['EU_VHF', 'EU VHF contest'],
  ['FIELD_DAY', 'ARRL Field Day'],
  ['RTTY', 'ARRL RTTY Roundup'],
  ['WW_DIGI', 'WW Digi contest'],
  ['ARRL_DIGI', 'ARRL Digi contest'],
];

const PROGRESS: Record<string, string> = {
  CALLING: 'calling CQ',
  REPLYING: 'calling',
  REPORT: 'sending the report',
  ROGER_REPORT: 'sending R + report',
  ROGERS: 'sending RRR / RR73',
  SIGNOFF: 'signing off',
};

function useDataReady(): boolean {
  return useSyncExternalStore(datatx.onChange, datatx.ready);
}

export function FtTx({ q }: { q: FtQso }) {
  useSyncExternalStore(q.subscribe, q.getVersion);
  const ready = useDataReady();
  const [opts, setOpts] = useState(false);
  const s = q.seq;
  const set = s.s;
  const cur = q.cur;
  const onAir = cur?.state === 'on';
  const tx1Fixed = s.elideTx1NotAllowed() || ['NA_VHF', 'FIELD_DAY', 'RTTY', 'WW_DIGI', 'ARRL_DIGI', 'EU_VHF'].includes(set.specOp);

  const num = (v: string, lo: number, hi: number, d: number) => {
    const n = Math.round(Number(v));
    return Number.isFinite(n) ? Math.max(lo, Math.min(hi, n)) : d;
  };

  let status: string;
  if (onAir) status = `Transmitting ${cur!.sent || cur!.text}`;
  else if (cur) status = `Next: ${cur.text}`;
  else if (s.auto) status = `Tx enabled, ${PROGRESS[s.progress]}${s.dxCall ? ` with ${s.dxCall}` : ''}: ${s.txFirst ? 'even/1st' : 'odd/2nd'} periods`;
  else status = s.dxCall ? `${s.dxCall}: Enable Tx to ${PROGRESS[s.progress]}` : 'Double-click a decode to answer it, or Enable Tx to call CQ';

  return (
    <div className="ftx" role="group" aria-label="Transmit">
      <div className="ftx-row">
        <button
          className={`btn ftx-enable ${s.auto ? 'on' : ''}`}
          aria-pressed={s.auto}
          disabled={!ready && !s.auto}
          title={ready ? 'Enable Tx: transmit the selected message in my periods (Auto Seq moves it on)' : 'Transmitting needs the Transmit panel connected'}
          onClick={() => q.enableTx(!s.auto)}
        >
          Enable Tx
        </button>
        <button className={`btn ftx-halt ${onAir ? 'live' : ''}`} title="Halt Tx: stop now, Enable Tx off (Alt+H; Escape also drops the QSO)" onClick={() => q.act((x) => x.haltTx())}>
          Halt Tx
        </button>
        <label className="dec-check" title="Transmit in the even (first) periods: :00 and :30 for FT8 (Ctrl+E / Shift+E). A double-click sets it from the decode">
          <input type="checkbox" checked={s.txFirst} onChange={(e) => q.act((x) => (x.txFirst = e.target.checked))} />
          Tx even/1st
        </label>
        <label className="dec-check" title="Keep the Tx frequency when answering (Shift or Ctrl with the double-click moves it anyway)">
          <input type="checkbox" checked={set.holdTxFreq} onChange={(e) => q.act((x) => (x.s.holdTxFreq = e.target.checked))} />
          Hold Tx Freq
        </label>
        <label
          className="dec-check"
          title={
            set.holdTxFreq
              ? 'Off while Hold Tx Freq is on'
              : 'With CQ selected: at each decode of my cycle (the even or odd periods, as Tx even/1st is set), transmitting or not, the Tx frequency moves if someone is on it, to the widest clear gap (not at all if there is none). Answering moves to the station called, as always.'
          }
        >
          <input type="checkbox" disabled={set.holdTxFreq} checked={q.clearTx && !set.holdTxFreq} onChange={(e) => q.setClearTx(e.target.checked)} />
          Clear Tx for CQ
        </label>
        <span className="ftx-freqs">
          <label title="Tx audio frequency, Hz above the dial">
            Tx
            <input type="number" min={100} max={3200} step={10} value={s.txFreq} onChange={(e) => q.setTxFreq(num(e.target.value, 100, 3200, s.txFreq))} />
          </label>
          <button className="btn" title="Tx ← Rx" onClick={() => q.setTxFreq(s.rxFreq)}>
            ←
          </button>
          <button className="btn" title="Rx ← Tx" onClick={() => q.act((x) => (x.rxFreq = x.txFreq))}>
            →
          </button>
          <label title="Rx audio frequency, Hz above the dial (follows each decode worked)">
            Rx
            <input type="number" min={100} max={3200} step={10} value={s.rxFreq} onChange={(e) => q.act((x) => (x.rxFreq = num(e.target.value, 100, 3200, x.rxFreq)))} />
          </label>
        </span>
        <label className="ftx-field" title="The station worked (typing it clears the grid; Generate Std Msgs makes the messages)">
          DX Call
          <input value={s.dxCall} spellCheck={false} onChange={(e) => q.act((x) => x.setDxCall(e.target.value.toUpperCase().replace(/[^A-Z0-9/]/g, '')))} />
        </label>
        <label className="ftx-field ftx-grid">
          Grid
          <input value={s.dxGrid} spellCheck={false} onChange={(e) => q.act((x) => (x.dxGrid = e.target.value.slice(0, 6)))} />
        </label>
        <button className="btn" title="Generate Std Msgs: the messages for the DX call and report" onClick={() => q.act((x) => x.genStdMsgsButton())}>
          Generate
        </button>
        <button className="btn" title="Clear the DX call: the QSO dropped, back to CQ (F4)" onClick={() => q.act((x) => x.clearDx())}>
          Clear
        </button>
        <button className="btn" title="Call CQ: the QSO dropped, CQ selected and Enable Tx on, from my next period" onClick={() => q.act((x) => x.backToCq())}>
          CQ
        </button>
        <label className="ftx-field ftx-rpt" title="The report sent: set from each decode worked">
          Report
          <input type="number" min={-50} max={49} value={s.rpt} onChange={(e) => q.act((x) => x.setRpt(num(e.target.value, -50, 49, x.rpt)))} />
        </label>
        <label className="dec-check" title="Auto Seq: each decode from the DX moves the QSO on; a 73 sent ends it (Enable Tx off, back to CQ)">
          <input type="checkbox" checked={set.autoSeq} onChange={(e) => q.act((x) => (x.s.autoSeq = e.target.checked))} />
          Auto Seq
        </label>
        {set.autoSeq && (
          <select
            aria-label="Answering my CQ"
            title="Answering my CQ (Alt+C): None waits for a double-click; First takes the first caller; Max Dist the farthest of a period's callers, Max dB the strongest, Min dB the weakest"
            value={set.respondCQ}
            onChange={(e) => q.act((x) => (x.s.respondCQ = e.target.value as Respond))}
          >
            {RESPOND.map((r) => (
              <option key={r} value={r}>
                {r}
              </option>
            ))}
          </select>
        )}
        <label className="ftx-level" title="The data's level under the transmitter's drive, dB">
          Level
          <input type="range" min={-30} max={0} step={1} value={q.levelDb} onChange={(e) => q.setLevel(Number(e.target.value))} />
          <span>{q.levelDb} dB</span>
        </label>
        <button className={`btn ftx-opts ${opts ? 'on' : ''}`} aria-expanded={opts} title="Sequencing options" onClick={() => setOpts(!opts)}>
          ⚙
        </button>
      </div>
      {opts && <Options q={q} />}
      <div className="ftx-msgs" role="radiogroup" aria-label="Messages">
        {[1, 2, 3, 4, 5, 6].map((n) => {
          const sel = s.ntx === n;
          const live = sel && !!cur;
          return (
            <div key={n} className={`ftx-msg ${sel ? 'sel' : ''} ${live && onAir ? 'live' : ''}`}>
              <input type="radio" name={`ftx-${q.rx}`} aria-label={`Select Tx${n}`} title={`Next: Tx${n} (the QSO's step isn't changed)`} checked={sel} onChange={() => q.act((x) => x.setTxMsg(n))} />
              <input
                className="ftx-text"
                aria-label={`Tx${n}`}
                spellCheck={false}
                value={s.tx[n]}
                onChange={(e) => q.act((x) => (x.tx[n] = e.target.value.toUpperCase()))}
              />
              <button className="btn" title={`Tx ${n}: this message next, and the QSO at this step${n === 6 ? ' (CQ)' : ''}`} onClick={() => q.act((x) => (n === 6 ? x.callCq() : x.txButton(n)))}>
                Tx {n}
              </button>
              {n === 1 && (
                <label className="dec-check" title={tx1Fixed ? 'This call (or the activity) needs Tx1' : 'Skip Tx1: answer a CQ with the report (Tx2)'}>
                  <input
                    type="checkbox"
                    disabled={tx1Fixed}
                    checked={!s.tx1Enabled}
                    onChange={(e) =>
                      q.act((x) => {
                        x.s.tx1Enabled = !e.target.checked;
                        x.tx1Enabled = x.s.tx1Enabled || x.elideTx1NotAllowed();
                        if (!x.tx1Enabled && x.ntx === 1) x.ntx = 2;
                      })
                    }
                  />
                  skip
                </label>
              )}
              {n === 4 && (
                <label className="dec-check" title={q.mode === 'ft4' ? 'FT4 always sends RR73' : 'RR73 in place of RRR (Alt+R / Ctrl+R): it ends the QSO as a 73 does'}>
                  <input type="checkbox" disabled={q.mode === 'ft4'} checked={s.sendRR73} onChange={() => q.act((x) => x.toggleTx4())} />
                  RR73
                </label>
              )}
            </div>
          );
        })}
      </div>
      <div className={`ftx-status ${onAir ? 'live' : ''}`} role="status">
        <span>{status}</span>
        {q.note && <span className="dec-err">{q.note}</span>}
        <LogLink />
      </div>
      {q.logAsk && <LogDialog q={q} />}
    </div>
  );
}

function Options({ q }: { q: FtQso }) {
  const set = q.seq.s;
  const flag = (k: 'quickCall' | 'disableTxOn73' | 'forceCallFirst' | 'promptToLog' | 'autoLog' | 'contestingOnly' | 'clearDXcall' | 'clearDXgrid' | 'waitFeatures' | 'alternateBindings', label: string, title: string) => (
    <label className="dec-check" title={title}>
      <input type="checkbox" checked={set[k]} onChange={(e) => q.act((x) => (x.s[k] = e.target.checked))} />
      {label}
    </label>
  );
  return (
    <div className="ftx-opts-box">
      {flag('quickCall', 'Double-click sets Tx enable', 'A double-click on a decode switches Enable Tx on')}
      {flag('disableTxOn73', 'Disable Tx after sending 73', 'Enable Tx goes off when a 73 or RR73 has been sent (with Auto Seq it always does)')}
      {flag('forceCallFirst', 'Calling CQ forces CQ: First', 'Calling CQ with CQ: None turns on Auto Seq and CQ: First')}
      {flag('waitFeatures', 'Wait & Reply', 'With Enable Tx off, the DX calling me switches it on again (for 8 periods)')}
      {flag('promptToLog', 'Prompt me to log QSO', 'Ask to log each QSO as it ends')}
      {flag('autoLog', 'Log automatically', 'Log each QSO as it ends (without asking only in a contest activity, or with "Contesting only" off)')}
      {flag('contestingOnly', 'Contesting only', 'Log without asking only in a contest activity')}
      {flag('clearDXcall', 'Clear DX call after QSO', 'Once logged, back to CQ with the DX call cleared')}
      {flag('clearDXgrid', 'Clear DX grid after QSO', 'Once logged, the DX grid cleared too')}
      {flag('alternateBindings', 'Alternate F1–F6', 'F1 Enable Tx + CQ, F2–F5 Enable Tx + Tx2–Tx5, F6 the CQ reply choice')}
      <label className="dec-check" title="Tx watchdog: Enable Tx goes off after this long with no key or click in this window (0: never)">
        Watchdog
        <input type="number" min={0} max={99} value={set.watchdogMin} onChange={(e) => q.act((x) => (x.s.watchdogMin = Math.max(0, Math.min(99, Math.round(Number(e.target.value) || 0)))))} />
        min
      </label>
      <label className="dec-check" title="Enable Tx goes off this long after my last key or click in any of the page's windows, however many QSOs the run has made (the watchdog starts again with each new message; this doesn't). A QSO in hand is finished first, for 3 minutes at most">
        Away stop
        <select value={set.operatorMin} onChange={(e) => q.act((x) => (x.s.operatorMin = Number(e.target.value)))}>
          {OPERATOR_MIN.map((n) => (
            <option key={n} value={n}>
              {n < 60 ? `${n} min` : `${n / 60} h`}
            </option>
          ))}
        </select>
      </label>
      <label className="dec-check" title="The same message to a station this many times in a row with no answer, and no more (the watchdog still applies)">
        Give up after
        <select value={set.maxCalls} onChange={(e) => q.act((x) => (x.s.maxCalls = Number(e.target.value)))}>
          {MAX_CALLS.map((n) => (
            <option key={n} value={n}>
              {n === 0 ? 'never' : `${n} calls`}
            </option>
          ))}
        </select>
        <select value={set.afterMaxCalls} aria-label="Then" onChange={(e) => q.act((x) => (x.s.afterMaxCalls = e.target.value as 'stop' | 'cq'))}>
          <option value="stop">then stop</option>
          <option value="cq">then call CQ</option>
        </select>
      </label>
      <label className="dec-check" title="With Auto Seq, once my 73 is sent: go back to calling CQ (Enable Tx stays on; the watchdog still stops it), or stop">
        After a QSO
        <select value={set.afterQso} onChange={(e) => q.act((x) => (x.s.afterQso = e.target.value as 'stop' | 'cq'))}>
          <option value="cq">call CQ</option>
          <option value="stop">stop</option>
        </select>
      </label>
      <div className="ftx-hunt" role="group" aria-label="Hunting">
        <label className="dec-check ftx-hunt-on" title="Nobody calling me after a CQ of mine: call the best station heard instead of another CQ into silence (never switches Enable Tx on; Away stop ends it)">
          <input type="checkbox" checked={set.hunt} onChange={(e) => q.act((x) => (x.s.hunt = e.target.checked))} />
          Hunt when nobody calls
        </label>
        <label className="dec-check" title="Whom the hunt calls: stations calling CQ, or those and stations just finishing a QSO (their RR73 or 73 to another)">
          Chase
          <select value={set.huntWho} onChange={(e) => q.act((x) => (x.s.huntWho = e.target.value as 'cq' | 'free'))}>
            <option value="cq">CQ only</option>
            <option value="free">CQ and finishing</option>
          </select>
        </label>
        <label className="dec-check" title="Ranked by: my report of them; those PSK Reporter shows hearing me first (by the weaker way of the path), the rest after, any shown not hearing me never; or only those hearing me">
          By
          <select value={set.huntBy} onChange={(e) => q.act((x) => (x.s.huntBy = e.target.value as 'signal' | 'hears' | 'only'))}>
            <option value="hears">hears me first</option>
            <option value="only">hears me only</option>
            <option value="signal">signal only</option>
          </select>
        </label>
        <label className="dec-check" title="Against the logbook on this band (worked on this band and mode are never called): any not worked, or only a new country or square, or only a new country">
          Want
          <select value={set.huntNeed} onChange={(e) => q.act((x) => (x.s.huntNeed = e.target.value as 'any' | 'new' | 'dxcc'))}>
            <option value="any">any not worked</option>
            <option value="new">new country or square</option>
            <option value="dxcc">new country</option>
          </select>
        </label>
        <Priority value={set.huntPriority} onChange={(v) => q.act((x) => (x.s.huntPriority = v))} />
        <label className="dec-check" title="Stations heard without a locator: their square looked up on QRZ.com (through the server, each once; with a QRZ account set), so a new square and the distance are known">
          <input type="checkbox" checked={set.qrzGrids} onChange={(e) => q.act((x) => (x.s.qrzGrids = e.target.checked))} />
          Squares from QRZ
        </label>
        <label className="dec-check" title="Calls to a station the hunt chose, unanswered, before moving on">
          Give up after
          <select value={set.huntCalls} onChange={(e) => q.act((x) => (x.s.huntCalls = Number(e.target.value)))}>
            {HUNT_CALLS.map((n) => (
              <option key={n} value={n}>
                {n} {n === 1 ? 'call' : 'calls'}
              </option>
            ))}
          </select>
        </label>
        <label className="dec-check" title="A station the hunt called that didn't answer isn't called again for this long">
          Again after
          <select value={set.huntAgainMin} onChange={(e) => q.act((x) => (x.s.huntAgainMin = Number(e.target.value)))}>
            {HUNT_AGAIN_MIN.map((n) => (
              <option key={n} value={n}>
                {n} min
              </option>
            ))}
          </select>
        </label>
        <label className="dec-check" title="A station PSK Reporter says hears me that the hunt has given up on this many times (each attempt its calls above, unanswered) is ignored: never hunted again until taken off the list (one calling me is still answered)">
          Ignore after
          <select value={set.ignoreAfter} onChange={(e) => q.act((x) => (x.s.ignoreAfter = Number(e.target.value)))}>
            {IGNORE_AFTER.map((n) => (
              <option key={n} value={n}>
                {n === 0 ? 'never' : `${n} attempts`}
              </option>
            ))}
          </select>
          {set.ignoreAfter > 0 && (
            <select value={set.ignoreWithinMin} aria-label="Within" title="The attempts counted within this long, however far apart in it" onChange={(e) => q.act((x) => (x.s.ignoreWithinMin = Number(e.target.value)))}>
              {IGNORE_WITHIN_MIN.map((n) => (
                <option key={n} value={n}>
                  within {n < 60 ? `${n} min` : n < 1440 ? `${n / 60} h` : n === 1440 ? '1 day' : `${n / 1440} days`}
                </option>
              ))}
            </select>
          )}
        </label>
        {set.ignoreAfter > 0 && (
          <label className="dec-check" title="How long a station stays ignored (conditions change): then it may be hunted again">
            for
            <select value={set.ignoreForMin} onChange={(e) => q.act((x) => (x.s.ignoreForMin = Number(e.target.value)))}>
              {IGNORE_FOR_MIN.map((n) => (
                <option key={n} value={n}>
                  {n === 0 ? 'until removed' : n < 1440 ? `${n / 60} h` : n === 1440 ? '1 day' : `${n / 1440} days`}
                </option>
              ))}
            </select>
          </label>
        )}
        <IgnoreList forMin={set.ignoreForMin} />
        <label className="dec-check" title="The hunt, and stations who called while I was busy, not from my own country (England, Scotland, Wales... count as one); a station calling me now is still answered">
          <input type="checkbox" checked={set.skipHome} onChange={(e) => q.act((x) => (x.s.skipHome = e.target.checked))} />
          Skip my own country
        </label>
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
      </div>
      <div className="ftx-hunt" role="group" aria-label="Odd and even">
        <label className="dec-check" title="Sending in one cycle I can't hear the stations sending in it, nor they me: between QSOs, move to the other cycle. Smart: after CQs unanswered, or sooner when the stations heard in the other were worth more (hearing me, wanted, calling CQ). Every: after so many overs. Never with Tx even/1st frozen (right-click it) or the watchdog off">
          Odd/even
          <select value={set.flip} onChange={(e) => q.act((x) => (x.s.flip = e.target.value as 'off' | 'smart' | 'every'))}>
            <option value="smart">smart</option>
            <option value="every">every</option>
            <option value="off">never</option>
          </select>
        </label>
        {set.flip !== 'off' && (
          <label className="dec-check" title={set.flip === 'every' ? 'Overs on a cycle before moving to the other' : 'CQs in a row nobody answered before trying the other cycle'}>
            after
            <select value={set.flipAfter} onChange={(e) => q.act((x) => (x.s.flipAfter = Number(e.target.value)))}>
              {FLIP_AFTER.map((n) => (
                <option key={n} value={n}>
                  {n} {set.flip === 'every' ? 'overs' : 'CQs unanswered'}
                </option>
              ))}
            </select>
          </label>
        )}
        {set.flip === 'smart' && (
          <label className="dec-check" title="At least this many overs on a cycle before moving for the stations heard in the other">
            stay
            <select value={set.flipStay} onChange={(e) => q.act((x) => (x.s.flipStay = Number(e.target.value)))}>
              {FLIP_STAY.map((n) => (
                <option key={n} value={n}>
                  {n} overs
                </option>
              ))}
            </select>
          </label>
        )}
      </div>
      <label className="dec-check" title="A DX station (another continent, or over 3000 km) is worth more calls before giving up">
        DX: give up after
        <select value={set.dxCalls} onChange={(e) => q.act((x) => (x.s.dxCalls = Number(e.target.value)))}>
          {MAX_CALLS.filter((n) => n > 0).map((n) => (
            <option key={n} value={n}>
              {n} calls
            </option>
          ))}
        </select>
      </label>
      <label className="dec-check" title="Their RR73 after my roger: the QSO is logged then and done; no 73 of mine after it, the next caller or CQ in that slot instead">
        <input type="checkbox" checked={set.skip73} onChange={(e) => q.act((x) => (x.s.skip73 = e.target.checked))} />
        No 73 after their RR73
      </label>
      <label className="dec-check" title="While the station I'm working hasn't sent me a roger yet: if it goes quiet for a period and another station is calling me in it, answer that one instead">
        <input type="checkbox" checked={set.answerOthers} onChange={(e) => q.act((x) => (x.s.answerOthers = e.target.checked))} />
        Answer another caller when the DX goes quiet
      </label>
      <label className="dec-check" title="A special operating activity: its CQ and exchanges">
        Activity
        <select value={set.specOp} onChange={(e) => q.act((x) => {
          x.s.specOp = e.target.value as SpecOp;
          x.tx1Enabled = x.s.tx1Enabled;
          if (['NA_VHF', 'FIELD_DAY', 'RTTY', 'WW_DIGI', 'ARRL_DIGI'].includes(x.s.specOp)) x.tx1Enabled = false;
          if (x.s.specOp === 'EU_VHF' || x.elideTx1NotAllowed()) x.tx1Enabled = true;
          x.genStdMsgs(String(x.rpt));
        })}>
          {SPECOPS.map(([v, l]) => (
            <option key={v} value={v}>
              {l}
            </option>
          ))}
        </select>
      </label>
      {set.specOp === 'FIELD_DAY' && (
        <label className="dec-check" title="Field Day exchange: class and section">
          Exchange
          <input value={set.fdExchange ?? '1A EMA'} onChange={(e) => q.act((x) => (x.s.fdExchange = e.target.value.toUpperCase()))} />
        </label>
      )}
      {set.specOp === 'RTTY' && (
        <label className="dec-check" title="RTTY Roundup exchange: state or province (DX or #: a serial number)">
          Exchange
          <input value={set.rttyExchange ?? 'MA'} onChange={(e) => q.act((x) => (x.s.rttyExchange = e.target.value.toUpperCase()))} />
        </label>
      )}
      {set.specOp === 'EU_VHF' && (
        <label className="dec-check" title="EU VHF: my 6-character locator">
          Grid6
          <input value={set.myGrid6 ?? ''} onChange={(e) => q.act((x) => (x.s.myGrid6 = e.target.value))} />
        </label>
      )}
      {(set.specOp === 'RTTY' || set.specOp === 'EU_VHF') && (
        <label className="dec-check" title="The next serial number sent">
          Serial
          <input type="number" min={1} value={set.serial ?? 1} onChange={(e) => q.act((x) => (x.s.serial = Math.max(1, Math.round(Number(e.target.value) || 1))))} />
        </label>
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
    // (the rest kept, less the one now chosen)
    for (const x of list.slice(i + 1)) if (v && x !== v) next.push(x);
    onChange(next.join(','));
  };
  return (
    <span className="dec-check ftx-prio" title="What the hunt goes for first, by what's new on this band in the logbook; then whether they hear me, then signal">
      Priority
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

/** The stations ignored (they hear me and never answer): taken off one, several or all at a time. */
function IgnoreList({ forMin }: { forMin: number }) {
  const ignored = cand.useIgnore((s) => s.ignored);
  const [open, setOpen] = useState(false);
  const [picked, setPicked] = useState<string[]>([]);
  // (the expired taken off as the list is looked at, and each minute)
  useEffect(() => {
    cand.expireIgnored(forMin * 60_000);
    const t = window.setInterval(() => cand.expireIgnored(forMin * 60_000), 60_000);
    return () => window.clearInterval(t);
  }, [forMin, open]);
  const calls = Object.keys(ignored).sort((a, b) => ignored[b]!.at - ignored[a]!.at);
  return (
    <span className="ftx-ign">
      <button className={`btn ${open ? 'on' : ''}`} aria-expanded={open} disabled={!calls.length && !open} title="Stations that hear me (PSK Reporter) and never answered the hunt" onClick={() => setOpen(!open)}>
        Ignored ({calls.length})
      </button>
      {open && (
        <div className="ftx-ign-box" role="dialog" aria-label="Ignored stations">
          {calls.length ? (
            <select multiple size={Math.min(8, Math.max(3, calls.length))} value={picked} onChange={(e) => setPicked([...e.target.selectedOptions].map((o) => o.value))}>
              {calls.map((c) => (
                <option key={c} value={c}>
                  {c} · {ignored[c]!.band} · {new Date(ignored[c]!.at).toISOString().slice(5, 16).replace('T', ' ')}
                </option>
              ))}
            </select>
          ) : (
            <span className="ftx-ign-none">Nobody ignored</span>
          )}
          <div className="ftx-row">
            <button
              className="btn"
              disabled={!picked.length}
              onClick={() => {
                cand.unignore(picked);
                setPicked([]);
              }}
            >
              Remove {picked.length > 1 ? `${picked.length}` : ''}
            </button>
            <button className="btn" disabled={!calls.length} onClick={() => cand.unignore('all')}>
              Remove all
            </button>
            <button className="btn" onClick={() => setOpen(false)}>
              Close
            </button>
          </div>
        </div>
      )}
    </span>
  );
}

function LogDialog({ q }: { q: FtQso }) {
  const ask = q.logAsk!;
  const [v, setV] = useState(ask);
  useEffect(() => setV(ask), [ask]);
  const f = (k: 'call' | 'grid' | 'rptSent' | 'rptRcvd' | 'comment', label: string) => (
    <label className="ftx-field">
      {label}
      <input value={v[k]} onChange={(e) => setV({ ...v, [k]: e.target.value })} />
    </label>
  );
  const t = (ms: number) => new Date(ms).toISOString().slice(11, 19);
  const book = LB.useLog((s) => LB.activeBook(s));
  return (
    <div className="ftx-log" role="dialog" aria-label="Log QSO">
      <div className="ftx-log-title">
        Log QSO into {book ? book.name : 'the logbook'}
        {book?.station_call ? ` (as ${book.station_call})` : ''}: {v.mode} {(v.freqHz / 1e6).toFixed(6)} MHz, {t(v.timeOn)}–{t(v.timeOff)} UTC
        {q.logAsks.length > 1 && <span className="ftx-log-more"> · {q.logAsks.length - 1} more waiting</span>}
      </div>
      <div className="ftx-row">
        {f('call', 'Call')}
        {f('grid', 'Grid')}
        {f('rptSent', 'Sent')}
        {f('rptRcvd', 'Rcvd')}
      </div>
      <div className="ftx-row">
        {f('comment', 'Comment')}
        <button className="btn on" onClick={() => q.logAnswer(v)}>
          OK
        </button>
        <button className="btn" onClick={() => q.logAnswer(null)}>
          Cancel
        </button>
      </div>
    </div>
  );
}

/** The logbook this session logs into (its window: the QSOs, the entry, the logbooks). */
function LogLink() {
  const book = LB.useLog((s) => LB.activeBook(s));
  return (
    <button className="btn ftx-adif" title={`QSOs are logged into ${book?.name ?? 'the logbook'}: open the log window (search, edit, export as ADIF, other logbooks)`} onClick={openLog}>
      Log: {book ? `${book.name} (${book.count})` : '—'}
    </button>
  );
}
