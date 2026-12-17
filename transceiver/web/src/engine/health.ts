// The station's health, for notifications: what the transmitter's status and each over's record say went wrong (pure:
// ui/watchctl.ts feeds it what /ws/tx sends and posts what it returns).
//
//   an over cut short       a trip, a fault, the time-out, the PTT lease lost (not the server stopping)
//   SWR rising              an over's average SWR well above the session's at the same frequency (antenna or
//                           feedline trouble: water, a connector, a broken element)
//   the amplifier           a fault it reports; its link lost after it was up
//   PA temperature          the radio's warning (at the warning level set under TX limits)
//   the ATU                 a tune that ended without a match
//   the reference clock     the radio's PLL lost lock ("clock" among its faults)

export type Level = 'info' | 'warn' | 'alarm';

export interface HealthNote {
  level: Level;
  title: string;
  body: string;
  /** One per key (a repeat freshens it). */
  key: string;
}

/** What's read of an over's record (TxOver). */
export interface Over {
  startMs: number;
  freqHz: number;
  band: string;
  mode: string;
  result: string;
  cut: boolean;
  faults: string[];
  swrAvg: number;
  swrMax: number;
  peakW: number;
  /** The amplifier whose readings these are ('' the radio's). */
  amp: string;
}

/** What's read of the transmitter's status (TxStatus). */
export interface Status {
  faults: string[];
  warning: string;
  atuBusy: boolean;
  atu: string;
  atuFailed: boolean;
  atuSwr: number;
  amp?: { link: string; model: string; fault: string; faultDetail: string } | undefined;
}

const MHZ = (hz: number) => (hz / 1e6).toFixed(3);
const swrText = (s: number) => (s >= 100 ? '∞' : s.toFixed(1));

/** An over's end that is trouble (null: it ended as asked, or the server stopped). */
export function overTrouble(o: Pick<Over, 'result' | 'cut'>): { level: Level; what: string } | null {
  const r = o.result.trim();
  const radio = r.startsWith('radio:');
  if (!o.cut && !radio) return null;
  if (r === 'server stopping') return null;
  if (r.startsWith('transmit time-out')) return { level: 'warn', what: r.replace('transmit time-out', 'the transmit time-out') };
  if (r.startsWith('connection lost')) return { level: 'warn', what: "the page's connection dropped (the PTT wasn't renewed)" };
  return { level: 'alarm', what: r };
}

/** The SWR at a frequency this session, over by over. */
interface SwrSeen {
  hz: number;
  swr: number;
  at: number;
  amp: string;
}

export const SWR = {
  /** Earlier overs this close in frequency are compared with. */
  nearHz: 15_000,
  /** And this recent. */
  withinMs: 6 * 3600_000,
  /** At least this many of them. */
  min: 2,
  /** Rising: at least this, this many times the lowest of them, and this much above it. */
  floor: 1.6,
  factor: 1.3,
  rise: 0.4,
  /** Said again on a band only this much higher, or after this long. */
  again: 0.5,
  againMs: 30 * 60_000,
};

export class Health {
  private swr: SwrSeen[] = [];
  private told = new Map<string, { swr: number; at: number }>();
  private last: Status | null = null;
  private ampUpSince = 0;
  private tempAt = -Infinity;

  /** An over ended. */
  over(o: Over, now: number): HealthNote[] {
    const out: HealthNote[] = [];
    const t = overTrouble(o);
    if (t) {
      const clock = /\bclock\b/.test(o.result);
      const peak = o.peakW > 0 ? ` · ${o.peakW < 10 ? o.peakW.toFixed(1) : o.peakW.toFixed(0)} W` : '';
      const swr = o.swrMax > 0 ? `, SWR ${swrText(o.swrMax)}` : '';
      out.push({
        level: clock ? 'alarm' : t.level,
        title: clock ? 'Reference clock lost: TX stopped' : `TX stopped: ${t.what}`,
        body: `${MHZ(o.freqHz)} MHz ${o.mode}${peak}${swr}${o.faults.length ? ` · the radio's faults: ${o.faults.join(', ')}` : ''}`,
        key: clock ? 'clock' : `cut:${o.startMs}`,
      });
    }
    // (tuning and test signals: the SWR there is the tuner's business)
    if (o.swrAvg > 0 && o.mode !== 'Tune' && !/test signal/.test(o.mode)) {
      const near = this.swr.filter((s) => Math.abs(s.hz - o.freqHz) <= SWR.nearHz && now - s.at <= SWR.withinMs && s.amp === o.amp);
      if (near.length >= SWR.min) {
        const base = Math.min(...near.map((s) => s.swr));
        const rising = o.swrAvg >= SWR.floor && o.swrAvg >= base * SWR.factor && o.swrAvg - base >= SWR.rise;
        const k = `swr:${o.band}`;
        const told = this.told.get(k);
        if (rising && (!told || o.swrAvg >= told.swr + SWR.again || now - told.at >= SWR.againMs)) {
          this.told.set(k, { swr: o.swrAvg, at: now });
          out.push({
            level: 'warn',
            title: `SWR rising on ${o.band || `${MHZ(o.freqHz)} MHz`}: ${swrText(base)} → ${swrText(o.swrAvg)}`,
            body: `The last over's average at ${MHZ(o.freqHz)} MHz (${o.mode}${o.amp ? `, ${o.amp}` : ''}); it was ${swrText(base)} there earlier this session. The antenna or feedline may need a look.`,
            key: k,
          });
        }
      }
      this.swr.push({ hz: o.freqHz, swr: o.swrAvg, at: now, amp: o.amp });
      if (this.swr.length > 500) this.swr.splice(0, 100);
    }
    return out;
  }

  /** The transmitter's status, as it comes. */
  status(s: Status, now: number): HealthNote[] {
    const out: HealthNote[] = [];
    const was = this.last;
    this.last = s;
    if (!was) {
      if (s.amp?.link === 'up') this.ampUpSince = now;
      return out;
    }
    // the reference clock
    if (s.faults.includes('clock') && !was.faults.includes('clock'))
      out.push({ level: 'alarm', title: 'Reference clock lost', body: "The radio's PLL lost lock: its reference clock stopped or is off frequency. The radio won't transmit, and what it receives may be off frequency.", key: 'clock' });
    // the amplifier
    const a = s.amp;
    const wa = was.amp;
    if (a && a.fault && a.fault !== (wa?.fault ?? ''))
      out.push({ level: 'alarm', title: `Amplifier fault: ${a.fault}`, body: [a.model, a.faultDetail].filter(Boolean).join(' · ') || 'As the amplifier reports it', key: `amp:${a.fault}` });
    if (a?.link === 'up' && wa?.link !== 'up') this.ampUpSince = now;
    if (a && wa?.link === 'up' && a.link !== 'up' && a.link !== '' && this.ampUpSince && now - this.ampUpSince > 30_000)
      out.push({ level: 'warn', title: `${a.model || 'The amplifier'} stopped answering`, body: `Its link: ${a.link}. Check its cable and power.`, key: 'amp:link' });
    // PA temperature (said once in 10 minutes)
    if (s.warning.startsWith('PA temperature') && !was.warning.startsWith('PA temperature') && now - this.tempAt > 10 * 60_000) {
      this.tempAt = now;
      out.push({ level: 'warn', title: s.warning, body: 'At the warning level set under TX limits: TX stops at the trip.', key: 'temp' });
    }
    // the ATU
    if (was.atuBusy && !s.atuBusy && s.atuFailed)
      out.push({ level: 'warn', title: "The ATU didn't find a match", body: `${s.atu || 'no match'}${s.atuSwr > 0 ? ` · SWR ${swrText(s.atuSwr)}` : ''}`, key: 'atu' });
    return out;
  }
}
