/** The ACOM panel: the amplifier's state and readings, operate / standby and switching it on and off. Shown while the
 *  radio held has an ACOM set (its link in the TX status); keying stays the radio's PTT output's. */
import { AcomAction, type AcomStatus } from '../wire/gen/control_pb';
import { useRef } from 'react';
import * as ACOM from '../engine/acom';
import { limits, SWR_RATED, SWR_WARN } from '../engine/acom';
import { PeakHold, powerScale, SWR_FULL, swrPos } from '../engine/meters';
import { swrText } from '../engine/swr';
import { acomScale, Bar, fmtW } from './TxMeters';

const MODE_STANDBY = 5;
const MODE_OPERATE = 6;
const MODE_TX = 7;

export function AcomPanel({
  a,
  keyed,
  radioW,
  maxDriveW,
  act,
  err,
}: {
  a: AcomStatus;
  keyed: boolean;
  radioW: number;
  /** The radio's power limit: the drive scale. */
  maxDriveW: number;
  act: (x: AcomAction) => void;
  err: string | null;
}) {
  const peaks = useRef<Record<string, PeakHold>>({});
  const now = performance.now();
  const peak = (k: string, pos: number) => (peaks.current[k] ??= new PeakHold()).update(pos, now);
  const up = a.link === 'up';
  const known = up && a.mode !== 0;
  const transmitting = keyed || a.mode === MODE_TX;
  const ready = known && !transmitting && (a.mode === MODE_STANDBY || a.mode === MODE_OPERATE);
  const off = a.link === 'no answer';
  const st = ACOM.statusText(a);
  const why = transmitting ? 'Not while transmitting' : !up ? "The amplifier doesn't answer" : !known ? 'Its state isn’t known yet' : '';
  const switchingOff = a.mode === 10 || a.mode === 0xa2;
  // Its band against the transmit frequency's: green on it, red off it (none to compare through a transverter, or off
  // its bands: plain).
  const bandTone = !up || !a.band || !a.txBand ? '' : a.bandOk ? 'acom-band-ok' : 'acom-band-bad';
  const bandTitle = !a.txBand
    ? 'The transmit frequency is on none of its bands'
    : a.bandOk
      ? `On the transmit frequency's band (${a.txBand})`
      : `Not the transmit frequency's band: that's ${a.txBand}${a.follow ? ' (band following moves it once the frequency rests, unkeyed)' : ''}`;
  // The drive: its own reading, or the radio's output while keyed (the same thing, measured at the other end).
  const drive = a.driveW > 0 ? a.driveW : keyed ? radioW : 0;
  // The scales: the model's (ACOM Controller's limits), else from its name's rating; the drive's to the radio's limit.
  const lim = limits(a.model);
  const fwdRated = lim?.fwd || ACOM.rated(a.model) || 1000;
  const fs = acomScale(lim?.fwdMax ?? Math.round(fwdRated * 1.15));
  const revRated = lim?.rev ?? Math.round(fwdRated * 0.18);
  const rs = acomScale(lim?.revMax ?? Math.round(revRated * 1.3));
  const ds = powerScale(maxDriveW);
  const hotC = lim?.hotC ?? 65;
  // (its readings mean something while it transmits; between overs they read 0)
  const tx = up && a.mode === MODE_TX;
  const swr = tx && a.fwdW >= 1 && a.swr >= 1 ? a.swr : undefined;
  return (
    <div className="acom-panel">
      <div className="txrow">
        <span className={`txstate ${a.mode === MODE_TX ? 'on' : ''} ${a.mode === MODE_OPERATE ? 'acom-operate' : ''}`}>
          {a.powering ? 'Switching on…' : off ? 'Off' : !up ? 'Not connected' : a.modeName || '…'}
        </span>
        {up ? (
          <>
            <span className="dim">{a.model}</span>
            <span className={`acom-band ${bandTone}`} title={bandTitle}>
              {a.band || 'band not known'}
            </span>
            {a.txBand && !a.bandOk && <span className="dim">TX on {a.txBand}</span>}
          </>
        ) : (
          <span className="dim">{a.port}</span>
        )}
      </div>
      <div className="txmeters acom-meters">
        <Bar
          label="OUT"
          pos={tx ? a.fwdW / fs.full : 0}
          peak={peak('fwd', tx ? a.fwdW / fs.full : 0)}
          text={up ? `${Math.round(tx ? a.fwdW : 0)} W` : '—'}
          ticks={fs.ticks.map((t) => ({ at: t / fs.full, label: String(t) }))}
          zones={[{ from: fwdRated / fs.full, to: 1, level: 'warn' }]}
          mark={fwdRated / fs.full}
          title={lim ? `Output power as the ${a.model} measures it (read while it transmits): rated ${lim.fwd} W, ${lim.fwdMax} W at most` : 'Output power as the amplifier measures it (read while it transmits)'}
          live={tx}
        />
        <Bar
          label="REF"
          pos={tx ? a.revW / rs.full : 0}
          peak={peak('rev', tx ? a.revW / rs.full : 0)}
          text={up ? `${Math.round(tx ? a.revW : 0)} W` : '—'}
          ticks={rs.ticks.map((t) => ({ at: t / rs.full, label: String(t) }))}
          zones={[{ from: revRated / rs.full, to: 1, level: 'alarm' }]}
          mark={revRated / rs.full}
          title={lim ? `Reflected power at its output: it's rated to take ${lim.rev} W (about ${SWR_RATED}:1 at full power), ${lim.revMax} W at most` : 'Reflected power at its output'}
          live={tx}
        />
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
          title={`The antenna's SWR as the amplifier measures it (while it transmits): amber from ${SWR_WARN}:1, red past the ${SWR_RATED}:1 it's rated for at full power`}
          live={tx}
        />
        <Bar
          label="DRV"
          pos={drive / ds.full}
          peak={peak('drive', drive / ds.full)}
          text={up || keyed ? `${fmtW(drive)} W` : '—'}
          ticks={ds.ticks.map((t) => ({ at: t / ds.full, label: String(t) }))}
          zones={[{ from: maxDriveW / ds.full, to: 1, level: 'warn' }]}
          mark={maxDriveW / ds.full}
          title={a.driveW > 0 ? `Drive from the radio, as the amplifier measures it; the radio's limit is ${maxDriveW} W` : `Drive: the radio's own output (its limit ${maxDriveW} W)`}
          live={keyed}
        />
        <Bar
          label="TEMP"
          pos={up && a.tempC > 0 ? a.tempC / 100 : 0}
          peak={0}
          text={up && a.tempC > 0 ? `${Math.round(a.tempC)} °C` : '—'}
          ticks={[0, 25, 50, 75, 100].map((v) => ({ at: v / 100, label: String(v) }))}
          zones={[{ from: hotC / 100, to: 1, level: 'alarm' }]}
          mark={hotC / 100}
          title={`The amplifier's temperature${a.fan ? `, its fan on step ${a.fan}` : ''}: red from ${hotC} °C`}
          live={up}
        />
        {up && a.fan > 0 && <span className="dim acom-fan">Fan step {a.fan}</span>}
      </div>
      <div className="txrow">
        <button
          className={`btn ${a.mode === MODE_OPERATE ? 'on' : ''}`}
          disabled={!ready || a.mode === MODE_OPERATE}
          title={why || 'In line: it amplifies when the radio keys it'}
          onClick={() => act(AcomAction.ACOM_OPERATE)}
        >
          Operate
        </button>
        <button
          className={`btn ${a.mode === MODE_STANDBY ? 'on' : ''}`}
          disabled={!ready || a.mode === MODE_STANDBY}
          title={why || 'Bypassed: the radio’s signal goes straight through'}
          onClick={() => act(AcomAction.ACOM_STANDBY)}
        >
          Standby
        </button>
        <span className="txsep" />
        {up ? (
          <button
            className="btn"
            disabled={transmitting || !known || switchingOff}
            title={transmitting ? 'Not while transmitting' : switchingOff ? 'It’s switching off' : 'Switch the amplifier off (it cools down first if it’s warm)'}
            onClick={() => window.confirm(`Switch the ${a.model || 'amplifier'} off?`) && act(AcomAction.ACOM_POWER_OFF)}
          >
            Power off
          </button>
        ) : (
          <button
            className="btn"
            disabled={!off || a.powering}
            title={off ? 'Switch it on through its remote power-on input (DTR and RTS raised until it answers)' : 'Its serial port isn’t open'}
            onClick={() => act(AcomAction.ACOM_POWER_ON)}
          >
            {a.powering ? 'Switching on…' : 'Power on'}
          </button>
        )}
      </div>
      {(a.fault || a.note || (!up && st.tone === 'warn')) && <div className="warn">{a.fault ? `Reports: ${a.fault}` : a.note || st.text}</div>}
      {err && <div className="warn">{err}</div>}
    </div>
  );
}
