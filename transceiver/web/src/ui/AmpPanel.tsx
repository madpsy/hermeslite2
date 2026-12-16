/** The amplifier panel: a linear amplifier's state and readings, and what its family lets it be told (operate,
 *  standby, switching on and off, faults cleared, antenna, tuner mode, power level, input). Shown while the radio held
 *  has an amplifier link (its state in the TX status). Every control and reading comes from what the family can do
 *  (`AmpCaps`); keying stays the radio's PTT output's. */
import { AmpAction, AmpReading, AmpState, type AmpStatus } from '../wire/gen/control_pb';
import { useCallback, useEffect, useRef, useState } from 'react';
import * as AMP from '../engine/amp';
import { has, limits, SWR_RATED, SWR_WARN } from '../engine/amp';
import { PeakHold, powerScale, SWR_FULL, swrPos } from '../engine/meters';
import { swrText } from '../engine/swr';
import { Confirm } from './Confirm';
import { ampScale, Bar, fmtW } from './TxMeters';
import { useStore } from '../store';

/** How long after Clear a fault still reported counts as standing. */
const CLEAR_WAIT_MS = 2000;

const ATU_MODES: [string, number, string][] = [
  ['auto', 1, 'Auto: it recalls its memories and tunes by itself when the SWR is high'],
  ['manual', 2, 'Manual: it recalls its memories, and tunes only when asked'],
  ['bypass', 3, 'Bypass: its tuner out of line'],
];

export function AmpPanel({
  a,
  keyed,
  radioW,
  maxDriveW,
  act,
  err,
}: {
  a: AmpStatus;
  keyed: boolean;
  radioW: number;
  /** The radio's power limit: the drive scale. */
  maxDriveW: number;
  act: (x: AmpAction, arg?: number) => void;
  err: string | null;
}) {
  const peaks = useRef<Record<string, PeakHold>>({});
  // (its max power as set in Radios, if it is)
  const ratedW = useStore((x) => x.radios.find((r) => r.radioId === x.bound)?.ampRatedW ?? 0);
  const [askOff, setAskOff] = useState(false);
  const noOff = useCallback(() => setAskOff(false), []);
  // Clear pressed: the fault it was pressed for, then whether it's still reported once the amplifier has had time to
  // act (a fault whose cause stands, such as a CAT error with nothing on its CAT port, comes straight back).
  const [clearing, setClearing] = useState<{ fault: string; done: boolean } | null>(null);
  useEffect(() => {
    if (!clearing || clearing.done) return;
    const t = window.setTimeout(() => setClearing((c) => c && { ...c, done: true }), CLEAR_WAIT_MS);
    return () => window.clearTimeout(t);
  }, [clearing]);
  useEffect(() => {
    // (gone, or another one now: the question's over)
    if (clearing && a.fault !== clearing.fault) setClearing(null);
  }, [a.fault, clearing]);
  const now = performance.now();
  const peak = (k: string, pos: number) => (peaks.current[k] ??= new PeakHold()).update(pos, now);
  const caps = a.caps;
  const up = a.link === 'up';
  const known = up && a.state !== AmpState.AMP_STATE_UNKNOWN;
  const tuning = a.state === AmpState.AMP_TUNING;
  const transmitting = keyed || a.state === AmpState.AMP_TRANSMITTING;
  const busy = transmitting || tuning;
  const operate = a.state === AmpState.AMP_OPERATE || a.state === AmpState.AMP_TRANSMITTING;
  const standby = a.state === AmpState.AMP_STANDBY;
  const ready = known && !busy && (operate || standby);
  const off = a.link === 'no answer';
  const st = AMP.statusText(a);
  const why = transmitting ? 'Not while transmitting' : tuning ? 'Not while it’s tuning' : !up ? 'The amplifier isn’t answering (switched off?)' : !known ? 'Its state isn’t known yet' : !ready ? `Not while it’s ${a.stateName}` : '';
  const switchingOff = a.state === AmpState.AMP_SWITCHING_OFF || a.state === AmpState.AMP_COOLING;
  // Its band against the transmit frequency's: green on it, red off it (none to compare through a transverter, or off
  // its bands: plain).
  const bandTone = !up || !a.band || !a.txBand ? '' : a.bandOk ? 'amp-band-ok' : 'amp-band-bad';
  const bandTitle = !a.txBand
    ? 'The transmit frequency is on none of its bands'
    : a.bandOk
      ? `On the transmit frequency's band (${a.txBand})`
      : `Not the transmit frequency's band: that's ${a.txBand}${a.follow && caps?.bandSet ? ' (band following moves it once the frequency rests, unkeyed)' : caps?.bandSet ? '' : ' (it changes band from the drive itself)'}`;
  // The drive: its own reading, or the radio's output while keyed (the same thing, measured at the other end).
  const drive = a.driveW > 0 ? a.driveW : keyed ? radioW : 0;
  const lim = limits(a, ratedW);
  const fs = ampScale(lim.fwdMax);
  const rs = ampScale(lim.revMax);
  const ds = powerScale(maxDriveW);
  // (its readings mean something while it transmits; between overs they read 0)
  const tx = up && a.state === AmpState.AMP_TRANSMITTING;
  const swr = tx && a.fwdW >= 1 && a.swr >= 1 ? a.swr : undefined;
  const fault = a.fault;
  const hours = Math.floor(a.opTimeS / 3600);
  const temps = [a.temp2C, a.temp3C].filter((t) => t > 0);
  const info = [
    a.vcc5V > 0 && `5 V supply ${a.vcc5V.toFixed(2)} V`,
    a.vcc26V > 0 && `26 V supply ${a.vcc26V.toFixed(1)} V`,
    a.dcInW > 0 && `DC input ${Math.round(a.dcInW)} W`,
    a.opTimeS > 0 && `operating time ${hours} h ${Math.floor(a.opTimeS / 60) % 60} min`,
    a.hardFaults > 0 && `${a.hardFaults} hard fault${a.hardFaults === 1 ? '' : 's'} on record`,
    temps.length > 0 && `other temperatures ${temps.map((t) => AMP.tempText(a, t)).join(', ')}`,
    a.attenuator && `its input attenuator is in${a.attenReason ? ` (${a.attenReason})` : ''}`,
    a.firmware && `firmware ${a.firmware}`,
    a.serial && `serial ${a.serial}`,
    a.baud > 0 && `${a.baud} bit/s`,
  ]
    .filter(Boolean)
    .join(' · ');
  const hot = !a.tempUnitUnknown;
  return (
    <div className="amp-panel">
      <div className="txrow">
        <span className={`txstate ${a.state === AmpState.AMP_TRANSMITTING ? 'on' : ''} ${a.state === AmpState.AMP_OPERATE ? 'amp-operate' : ''}`}>{AMP.stateText(a)}</span>
        {up ? (
          <>
            <span className="dim">{a.model}</span>
            <span className={`amp-band ${bandTone}`} title={bandTitle}>
              {a.band || 'band not known'}
            </span>
            {a.txBand && !a.bandOk && <span className="dim">TX on {a.txBand}</span>}
          </>
        ) : (
          <span className="dim" title={`On ${a.port}`}>
            {caps ? `${caps.maker} ${caps.family.replace(/\s*\(.*\)$/, '')}` : 'Amplifier'}
          </span>
        )}
      </div>
      <div className="txmeters amp-meters">
        {has(a, AmpReading.AMP_FWD) && (
          <Bar
            label="OUT"
            pos={tx ? a.fwdW / fs.full : 0}
            peak={peak('fwd', tx ? a.fwdW / fs.full : 0)}
            text={up ? `${Math.round(tx ? a.fwdW : 0)} W` : '—'}
            ticks={fs.ticks.map((t) => ({ at: t / fs.full, label: String(t) }))}
            zones={[{ from: lim.fwd / fs.full, to: 1, level: 'warn' }]}
            mark={lim.fwd / fs.full}
            title={`Output power as the ${a.model || 'amplifier'} measures it (read while it transmits): rated ${lim.fwd} W, ${lim.fwdMax} W at most`}
            live={tx}
          />
        )}
        {has(a, AmpReading.AMP_REV) && (
          <Bar
            label="REF"
            pos={tx ? a.revW / rs.full : 0}
            peak={peak('rev', tx ? a.revW / rs.full : 0)}
            text={up ? `${Math.round(tx ? a.revW : 0)} W` : '—'}
            ticks={rs.ticks.map((t) => ({ at: t / rs.full, label: String(t) }))}
            zones={[{ from: lim.rev / rs.full, to: 1, level: 'alarm' }]}
            mark={lim.rev / rs.full}
            title={`Reflected power at its output: it's rated to take ${lim.rev} W (about ${SWR_RATED}:1 at full power), ${lim.revMax} W at most`}
            live={tx}
          />
        )}
        {has(a, AmpReading.AMP_SWR) && (
          <Bar
            label="SWR"
            pos={swr !== undefined ? swrPos(swr) : 0}
            peak={peak('swr', swr !== undefined ? swrPos(swr) : 0)}
            text={swr !== undefined ? `${swrText(swr)}:1` : '—'}
            ticks={[1, 1.5, 2, 3, SWR_FULL].map((v) => ({ at: swrPos(v), label: String(v) }))}
            zones={[
              { from: swrPos(SWR_WARN), to: swrPos(SWR_RATED), level: 'warn' },
              { from: swrPos(SWR_RATED), to: 1, level: 'alarm' },
            ]}
            title={`The antenna's SWR as the amplifier measures it (while it transmits): amber from ${SWR_WARN}:1, red past ${SWR_RATED}:1`}
            live={tx}
          />
        )}
        <Bar
          label="DRV"
          pos={drive / ds.full}
          peak={peak('drive', drive / ds.full)}
          text={up || keyed ? `${fmtW(drive)} W` : '—'}
          ticks={ds.ticks.map((t) => ({ at: t / ds.full, label: String(t) }))}
          zones={[{ from: maxDriveW / ds.full, to: 1, level: 'warn' }]}
          mark={maxDriveW / ds.full}
          title={
            (a.driveW > 0 ? `Drive from the radio, as the amplifier measures it; the radio's limit is ${maxDriveW} W` : `Drive: the radio's own output (its limit ${maxDriveW} W)`) +
            (caps?.driveFullW ? `. It wants about ${caps.driveFullW} W for full output, ${caps.driveMaxW} W at most` : '')
          }
          live={keyed}
        />
        {has(a, AmpReading.AMP_TEMP) && (
          <Bar
            label="TEMP"
            pos={up && a.tempC > 0 ? a.tempC / (hot ? 100 : 200) : 0}
            peak={0}
            text={up && a.tempC > 0 ? AMP.tempText(a, a.tempC) : '—'}
            ticks={(hot ? [0, 25, 50, 75, 100] : [0, 50, 100, 150, 200]).map((v) => ({ at: v / (hot ? 100 : 200), label: String(v) }))}
            zones={hot ? [{ from: lim.hotC / 100, to: 1, level: 'alarm' }] : []}
            mark={hot ? lim.hotC / 100 : undefined}
            title={hot ? `The amplifier's temperature${a.fan ? `, its fan on step ${a.fan}` : ''}: red from ${lim.hotC} °C` : 'Its temperature, in °C or °F as the amplifier is set (it doesn’t say which)'}
            live={up}
          />
        )}
      </div>
      {up && (
        <div className="amp-info" title={info}>
          {a.hvV > 0 && <span title="The PA's high voltage">HV {a.hvV.toFixed(1)} V</span>}
          {has(a, AmpReading.AMP_SUPPLY_V) && a.supplyV > 0 && <span title="The PA's supply">{a.supplyV.toFixed(1)} V</span>}
          {has(a, AmpReading.AMP_DRAIN_A) && <span title="The PA's current">PA {a.drainA.toFixed(1)} A</span>}
          {tx && has(a, AmpReading.AMP_DISS) && <span title="The PA's dissipation: what it turns into heat">Diss {Math.round(a.dissW)} W</span>}
          {a.carrierKhz > 0 && <span title="The drive's frequency as its own counter measures it (the last transmission's)">{(a.carrierKhz / 1000).toFixed(3)} MHz</span>}
          {tx && a.swrAtu >= 1 && <span title="The SWR before its tuner">ATU SWR {swrText(a.swrAtu)}</span>}
          {!tx && a.swrAtu >= 1 && caps?.atuModes && <span title="The antenna's SWR as its tuner last measured it, bypassed">Ant SWR {swrText(a.swrAtu)}</span>}
          {a.fan > 0 && <span>Fan {a.fan}</span>}
          {a.atu && <span title="Its tuner">ATU {a.atu}</span>}
          {a.attenuator && <span title={a.attenReason ? `Its input attenuator is in (${a.attenReason})` : 'Its input attenuator is in'}>ATT</span>}
          {hours > 0 && <span className="dim">{hours} h</span>}
        </div>
      )}
      <div className="txrow">
        <button className={`btn ${operate ? 'on' : ''}`} disabled={!ready || operate} title={why || 'In line: it amplifies when the radio keys it'} onClick={() => act(AmpAction.AMP_OPERATE_CMD)}>
          Operate
        </button>
        <button className={`btn ${standby ? 'on' : ''}`} disabled={!ready || standby} title={why || 'Bypassed: the radio’s signal goes straight through'} onClick={() => act(AmpAction.AMP_STANDBY_CMD)}>
          Standby
        </button>
        {(caps?.powerOff || caps?.powerOn) && <span className="txsep" />}
        {up
          ? caps?.powerOff && (
              <button
                className="btn"
                disabled={busy || !known || switchingOff}
                title={busy ? why : switchingOff ? 'It’s switching off' : 'Switch the amplifier off (it cools down first if it needs to)'}
                onClick={() => setAskOff(true)}
              >
                Power off
              </button>
            )
          : caps?.powerOn && (
              <button
                className="btn"
                disabled={!off || a.powering}
                title={!off ? 'Its serial port isn’t open' : caps.powerOnHow === 'lines' ? 'Switch it on through its remote power-on input (DTR and RTS raised until it answers)' : 'Switch it on over its link'}
                onClick={() => act(AmpAction.AMP_POWER_ON)}
              >
                {a.powering ? 'Switching on…' : 'Power on'}
              </button>
            )}
      </div>
      {up && caps && ((caps.antennas > 0 && a.antennas > 0) || (caps.atuModes && !!a.atu) || caps.levels || caps.inputs > 1) && (
        <div className="txrow">
          {caps.antennas > 0 &&
            a.antennas > 0 &&
            (caps.antennaNextOnly ? (
              <button className="btn" disabled={!ready} title={why || 'Its next antenna for this band'} onClick={() => act(AmpAction.AMP_ANTENNA, 0)}>
                Ant {a.antenna || '?'} ›
              </button>
            ) : (
              Array.from({ length: a.antennas }, (_, i) => i + 1).map((n) => (
                <button key={n} className={`btn ${a.antenna === n ? 'on' : ''}`} disabled={!ready || a.antenna === n} title={why || `Antenna ${n}`} onClick={() => act(AmpAction.AMP_ANTENNA, n)}>
                  Ant {n}
                </button>
              ))
            ))}
          {caps.atuModes &&
            !!a.atu &&
            ATU_MODES.filter(([m]) => m !== 'manual' || caps.atuManual).map(([m, n, t]) => (
              <button key={m} className={`btn ${a.atu === m ? 'on' : ''}`} disabled={!ready || a.atu === m} title={why || t} onClick={() => act(AmpAction.AMP_ATU_MODE, n)}>
                {m[0]!.toUpperCase() + m.slice(1)}
              </button>
            ))}
          {caps.levels && (
            <button className="btn" disabled={!ready} title={why || 'Its next power level'} onClick={() => act(AmpAction.AMP_LEVEL)}>
              {a.level || 'Level'} ›
            </button>
          )}
          {caps.inputs > 1 && (
            <button className="btn" disabled={!ready} title={why || 'Its other input'} onClick={() => act(AmpAction.AMP_INPUT)}>
              In {a.input || '?'} ›
            </button>
          )}
        </div>
      )}
      {fault && (
        <div className="warn amp-fault">
          <span title={[a.faultCode && `Code ${a.faultCode}`, a.faultDetail].filter(Boolean).join(', ')}>
            Fault: {fault}
            {a.faultDetail ? ` (${a.faultDetail})` : ''}
          </span>
          {caps?.faultClear && (
            <button
              className="btn"
              disabled={busy || !known || (!!clearing && !clearing.done)}
              title={busy ? why : 'Clear its faults: one that has passed goes; one whose cause is still there stays reported'}
              onClick={() => {
                setClearing({ fault, done: false });
                act(AmpAction.AMP_CLEAR_FAULTS);
              }}
            >
              {clearing && !clearing.done ? 'Clearing…' : 'Clear'}
            </button>
          )}
        </div>
      )}
      {fault && clearing?.done && clearing.fault === fault && (
        <div className="dim">Still reported after clearing: its cause is still there, so it can only go once that's put right.</div>
      )}
      {up && a.warning && (
        <div className="warn" title={a.warningCode ? `Code ${a.warningCode}: a warning, not a fault (nothing to clear)` : 'A warning, not a fault (nothing to clear)'}>
          {a.warning}
        </div>
      )}
      {!fault && (a.note || !up) && (
        <div className={a.note ? 'warn' : st.tone} title={up ? undefined : `On ${a.port}`}>
          {a.note || st.text}
        </div>
      )}
      {err && <div className="warn">{err}</div>}
      {askOff && (
        <Confirm
          title={`Switch the ${a.model || 'amplifier'} off?`}
          yes="Power off"
          danger
          onNo={noOff}
          onYes={() => {
            setAskOff(false);
            act(AmpAction.AMP_POWER_OFF);
          }}
        >
          {caps?.powerOn ? (
            <p>It cools down first if it needs to. Power on switches it back on from here.</p>
          ) : (
            <p>It cools down first if it needs to. It can't be switched back on from here: that's its own power switch.</p>
          )}
        </Confirm>
      )}
    </div>
  );
}
