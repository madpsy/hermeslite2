// A decoder's QSOs: WSJT-X's sequencing (ftseq.ts) run on this page's clock, its decodes and the server's data
// transmissions. One per decoder (receiver), living in the main window beside the decoder, so a QSO goes on with
// its window closed.
//
// The timing is WSJT-X's: a period's decodes come at its decode point (FT8 14.4 s, FT4 6.05 s), are put through the
// sequencer in order, and the next message is fixed then; my slot's transmission is asked for straight after (the
// server starts it on the slot, 0.5 s in). With no decodes by a moment after the slot's start, it goes with what it
// has; a decode that changes the message later changes the rest of the transmission (WSJT-X's restart). Enable Tx
// can start a transmission part way into my slot, but only while it can still be decoded (`LATE_MS`: WSJT-X goes up
// to 75% in, which sends what no one can decode); later, it waits for my next slot.
//
// FT2 has under a second between one station's over and the next's. A period's decodes come some 0.2 s after they can;
// an over asked for up to `LATE_MS` into the slot goes out whole, a little late, as Decodium's do, and from then on it's
// left as it is (a later decode changes the next one). Decodes of the same period may come in a second and third lot.

import { clearSpot, HI_HZ, inMyCycle, interference, LO_HZ, myCycle, pickTxFreq, quietestTxFreq, SIGNAL_HZ, type Heard } from './ftclear';
import { baseCallsign, DEFAULT_SETTINGS, FtSeq, looksStandard, SIGNOFF, type Decode, type Mod, type Progress, type SeqSettings, type SeqState } from './ftseq';
import * as datatx from './datatx';
import { DataState } from './datatx';
import * as ftfiles from './ftfiles';
import * as host from './decoders/host';
import type { FtDecode } from './decoders/ft';
import { Fst4Instance } from './decoders/fst4';
import { SfoxDecoder, type FoxDecode } from './decoders/sfox';
import { fst4Period, isFst4, MODE_NAME, PERIOD_MS, type FtMode } from './decoders/spec';
import { bandOf } from './logfields';
import { HARD_CAP, RunMemory } from './ftrun';
import { callingHz, CALL_LIMIT_MS, CALLS_FROM_HZ, FOX_TOP_HZ } from './fthound';
import * as cty from './cty';
import { path as gridPath } from './maidenhead';
import * as Q from './qrz';

/** How far into my slot a transmission may still start (ms from the slot's start; the message nominally starts 0.5 s
 *  in): about 2 s of FT8's 12.6 s, 1 s of FT4's 5 s, lost from its start, and it still decodes. FST4: a sixth of its period, as FT8.
 *  FT2's goes whole: the latest that has it start by 0.65 s, with time for the other end to answer in its slot. */
export const LATE_MS: Record<FtMode, number> = { ft8: 2500, ft4: 1500, ft2: 350, 'fst4-15': 2500, 'fst4-30': 5000, 'fst4-60': 10_000, 'fst4-120': 20_000, 'fst4-300': 50_000 };
/** The weakest CQ the hunt answers, dB: 3 over what a mode decodes (it has to hear me too). */
const HUNT_SNR: Record<FtMode, number> = { ft8: -18, ft4: -18, ft2: -11, 'fst4-15': -17, 'fst4-30': -21, 'fst4-60': -25, 'fst4-120': -28, 'fst4-300': -32 };
/** Where FST4 goes when it's put on a clear frequency, Hz: WSJT-X's F Low and F High for it. Under WSPR's and FST4W's
 *  1400–1600, and inside 2200 m's 2.1 kHz. */
const FST4_HZ: [number, number] = [600, 1400];

const NOT_BELOW = `Hound: calls to a Fox go above ${CALLS_FROM_HZ} Hz`;
/** Calls to a station unanswered after which the Tx moves to the quietest spot for the rest (Clear Tx on). */
export const MOVE_AFTER_CALLS = 2;
/** The choices for how many times a message goes to a station unanswered (0: no limit). */
export const MAX_CALLS = [0, 3, 4, 5, 6, 8, 10];
import { hhmmss } from './decoders/periods';
import { serverNow } from './clock';
import { loadStation as sessionStation, onStation } from './station';
import * as LB from './logbook';
import * as cand from './candidates';
import * as never from './never';
import * as gridfill from './gridfill';
import * as RS from './runstats';

/** The station FT goes out as: the logbook's call and locator where it has its own, else the session's. */
const loadStation = () => LB.myStation(sessionStation());
import * as grids from './grids';
import * as qsolog from './qsolog';
import type { DataTxState } from '../wire/gen/control_pb';
import * as ticker from './ticker';

// ---------------------------------------------------------------------------------------------------- settings

/** What's kept of a decoder's TX (WSJT-X keeps the same): the flow options and the panel's controls. */
export interface FtTxSettings {
  seq: Omit<SeqSettings, 'mode' | 'trS' | 'txFirstFrozen'>;
  txFreq: number;
  rxFreq: number;
  /** FST4's own (its place in the band is another). */
  fst4Tx: number;
  fst4Rx: number;
  txFirst: boolean;
  /** The data's level, dB (≤ 0) under the transmitter's drive. */
  levelDb: number;
  /** Calling CQ: start on a frequency clear of the stations heard in my cycle (not with Hold Tx Freq). */
  clearTx: boolean;
}

const { mode: _m, ...WSJTX_DEFAULTS } = DEFAULT_SETTINGS;
/** The sequencer's defaults here: WSJT-X's, but for running (as many QSOs as the band gives): a caller to my CQ
 * answered at once (CQ: First), RR73 (the QSO done in my over, not waiting a period for the DX's 73), and every QSO
 * seen through to its end logged as it ends (not only in a contest: no dialog to answer, none lost). */
const SEQ_DEFAULTS: typeof WSJTX_DEFAULTS = { ...WSJTX_DEFAULTS, respondCQ: 'CQ: Max dB', sendRR73: true, contestingOnly: false, skip73: false, hunt: true, skipHome: true, maxCalls: 3, dxCalls: 5, huntBy: 'hears', flip: 'smart', huntPriority: 'cont,dxcc,grid', qrzGrids: true, ignoreAfter: 3, ignoreForMin: 1440 };

/** `flipAfter`'s and `flipStay`'s choices. */
export const FLIP_AFTER = [2, 3, 4, 6, 8, 10, 15, 20];
export const FLIP_STAY = [2, 3, 4, 6, 8];
/** `ignoreAfter`'s choices. */
export const IGNORE_AFTER = [0, 2, 3, 4, 5, 8];
/** `operatorMin`'s choices (never off). */
export const OPERATOR_MIN = [10, 15, 20, 30, 45, 60, 120, 240, 720, 1440];
/** The operator timeout tripped in a QSO: finished first, for at most this long. */
export const RUN_GRACE_MS = 3 * 60_000;
/** ...or a QSO's six periods, in the slower modes. */
const graceMs = (m: FtMode) => Math.max(RUN_GRACE_MS, isFst4(m) ? 6 * PERIOD_MS[m] : 0);
/** `ignoreWithinMin`'s choices. */
export const IGNORE_WITHIN_MIN = [30, 60, 180, 720, 1440, 10080];
/** `ignoreForMin`'s choices (0: until taken off). */
export const IGNORE_FOR_MIN = [60, 180, 360, 720, 1440, 4320, 10080, 0];
/** `huntCalls`' choices. */
export const HUNT_CALLS = [1, 2, 3, 4, 5];
/** `huntAgainMin`'s choices. */
export const HUNT_AGAIN_MIN = [2, 5, 10, 20, 30, 60];
/** Further than this, or on another continent: DX (`dxCalls`). */
const DX_KM = 3000;
export const DEFAULTS: FtTxSettings = { seq: SEQ_DEFAULTS, txFreq: 1500, rxFreq: 1500, fst4Tx: 1000, fst4Rx: 1000, txFirst: false, levelDb: 0, clearTx: false };

const KEY = 'hl2trx.ftTx';

function cleanSeq(v: unknown): FtTxSettings['seq'] {
  const o = (v && typeof v === 'object' ? v : {}) as Record<string, unknown>;
  const out = { ...SEQ_DEFAULTS } as Record<string, unknown>;
  for (const [k, d] of Object.entries(SEQ_DEFAULTS)) {
    const x = o[k];
    if (typeof d === 'boolean' && typeof x === 'boolean') out[k] = x;
    else if (typeof d === 'number' && typeof x === 'number' && Number.isFinite(x)) out[k] = x;
    else if (typeof d === 'string' && typeof x === 'string') out[k] = x;
  }
  for (const k of ['fdExchange', 'rttyExchange', 'myGrid6'] as const) if (typeof o[k] === 'string') out[k] = o[k];
  if (typeof o.serial === 'number' && Number.isFinite(o.serial)) out.serial = Math.max(1, Math.round(o.serial));
  const s = out as FtTxSettings['seq'];
  if (!['CQ: None', 'CQ: First', 'CQ: Max Dist', 'CQ: Max dB', 'CQ: Min dB'].includes(s.respondCQ)) s.respondCQ = 'CQ: None';
  if (!['NONE', 'NA_VHF', 'EU_VHF', 'FIELD_DAY', 'RTTY', 'WW_DIGI', 'ARRL_DIGI', 'HOUND'].includes(s.specOp)) s.specOp = 'NONE';
  s.watchdogMin = Math.max(0, Math.min(99, Math.round(s.watchdogMin)));
  s.maxCalls = MAX_CALLS.includes(s.maxCalls) ? s.maxCalls : DEFAULT_SETTINGS.maxCalls;
  s.dxCalls = MAX_CALLS.includes(s.dxCalls) ? s.dxCalls : DEFAULT_SETTINGS.dxCalls;
  s.huntAgainMin = HUNT_AGAIN_MIN.includes(s.huntAgainMin) ? s.huntAgainMin : DEFAULT_SETTINGS.huntAgainMin;
  if (s.afterMaxCalls !== 'stop' && s.afterMaxCalls !== 'cq') s.afterMaxCalls = DEFAULT_SETTINGS.afterMaxCalls;
  if (s.afterQso !== 'stop' && s.afterQso !== 'cq') s.afterQso = DEFAULT_SETTINGS.afterQso;
  s.logOnRrr = s.logOnRrr !== false;
  if (!['signal', 'hears', 'only'].includes(s.huntBy)) s.huntBy = SEQ_DEFAULTS.huntBy;
  if (!['any', 'new', 'dxcc'].includes(s.huntNeed)) s.huntNeed = SEQ_DEFAULTS.huntNeed;
  if (s.huntWho !== 'cq' && s.huntWho !== 'free') s.huntWho = SEQ_DEFAULTS.huntWho;
  s.huntCalls = HUNT_CALLS.includes(s.huntCalls) ? s.huntCalls : SEQ_DEFAULTS.huntCalls;
  if (!['off', 'smart', 'every'].includes(s.flip)) s.flip = SEQ_DEFAULTS.flip;
  s.huntPriority = cand.priorityOf(s.huntPriority).join(',');
  s.operatorMin = OPERATOR_MIN.includes(s.operatorMin) ? s.operatorMin : SEQ_DEFAULTS.operatorMin;
  s.ignoreAfter = IGNORE_AFTER.includes(s.ignoreAfter) ? s.ignoreAfter : SEQ_DEFAULTS.ignoreAfter;
  s.ignoreWithinMin = IGNORE_WITHIN_MIN.includes(s.ignoreWithinMin) ? s.ignoreWithinMin : SEQ_DEFAULTS.ignoreWithinMin;
  s.ignoreForMin = IGNORE_FOR_MIN.includes(s.ignoreForMin) ? s.ignoreForMin : SEQ_DEFAULTS.ignoreForMin;
  s.flipAfter = FLIP_AFTER.includes(s.flipAfter) ? s.flipAfter : SEQ_DEFAULTS.flipAfter;
  s.flipStay = FLIP_STAY.includes(s.flipStay) ? s.flipStay : SEQ_DEFAULTS.flipStay;
  return s;
}

const hz = (v: unknown, d: number) => (typeof v === 'number' && Number.isFinite(v) ? Math.max(100, Math.min(3200, Math.round(v))) : d);

export function loadSettings(): FtTxSettings {
  try {
    const o = JSON.parse(localStorage.getItem(KEY) ?? 'null') as Record<string, unknown> | null;
    if (!o || typeof o !== 'object') return structuredClone(DEFAULTS);
    return {
      seq: cleanSeq(o.seq),
      txFreq: hz(o.txFreq, DEFAULTS.txFreq),
      rxFreq: hz(o.rxFreq, DEFAULTS.rxFreq),
      fst4Tx: hz(o.fst4Tx, DEFAULTS.fst4Tx),
      fst4Rx: hz(o.fst4Rx, DEFAULTS.fst4Rx),
      txFirst: o.txFirst === true,
      levelDb: typeof o.levelDb === 'number' && Number.isFinite(o.levelDb) ? Math.max(-30, Math.min(0, o.levelDb)) : 0,
      clearTx: o.clearTx === true,
    };
  } catch {
    return structuredClone(DEFAULTS);
  }
}

export function saveSettings(s: FtTxSettings): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(s));
  } catch {
    /* (storage blocked: kept for the page) */
  }
}

// ---------------------------------------------------------------------------------------------------- the driver

/** What this station sent, shown among the decodes (WSJT-X's "Tx" lines). */
export interface TxLine {
  periodMs: number;
  freq: number;
  message: string;
}

/** A transmission in hand. */
interface Cur {
  id: number;
  slotMs: number;
  text: string;
  audioHz: number;
  state: 'queued' | 'armed' | 'on' ;
  /** What the server says is going out. */
  sent: string;
  /** Another decoder's queued one this replaces: it lets go once the server takes this one. */
  replacing?: FtQso;
  /** Asked for in the cycle just left (odd/even moved): it goes all the same, the new cycle's first a period after it. */
  keep?: boolean;
}

/** A QSO for the log dialog. */
export type LogAsk = qsolog.Qso;

/** How long after my slot's start to wait for the other period's decodes before going without them (ms). */
/** A transmission on the air moved to a new Tx frequency at most this often (a marker dragged). */
const MOVE_MS = 250;

/** How long before my slot (by the server's clock) its transmission is asked for: with the message as it stands
 * then, the server keying 250 ms before the signal (0.5 s into an FT8 slot, 0.3 s into FT4's) and never late. The
 * period before's decodes, coming in after it, change it where it waits, or on the air while it's still in its first
 * sync tones (the same in every message: nothing lost). */
export const ASK_MS: Record<FtMode, number> = { ft8: 1500, ft4: 1000, ft2: 400, 'fst4-15': 1500, 'fst4-30': 1500, 'fst4-60': 1500, 'fst4-120': 1500, 'fst4-300': 1500 };
/** CQ: First takes one caller in this long. */
const LATCH_MS = 6000;

export interface Env {
  /** The receiver's dial (USB), Hz. */
  dialHz(): number;
  /** "FT8 on B": what every page shows while it's on the air. */
  source(): string;
}

export class FtQso {
  seq: FtSeq;
  mode: FtMode;
  cur: Cur | null = null;
  /** The last thing worth telling (a refusal, the watchdog...), or ''. Each said goes in the run's record too. */
  get note(): string {
    return this.noteText;
  }
  set note(v: string) {
    if (v && v !== this.noteText) RS.said(this.run, v, Date.now());
    this.noteText = v;
  }
  private noteText = '';
  /** The run's record (the Run window). */
  run: RS.RunStats = RS.newRun(Date.now());
  /** A run started in the Run window, going: Away stop, the give-up limits and the cap per station govern it, not the
   *  Tx watchdog (the same message for so many minutes: a CQ into silence, a station's repeats). Over once Enable Tx
   *  is off, however; Enable Tx turned on by hand is operating by hand, the watchdog's. */
  running = false;
  /** The stations the hunt called this run (base calls). */
  private hunted = new Set<string>();
  /** Which of the page's decoders transmits when two want overlapping slots: the one the operator turned to last
   * (Enable Tx turned on, a double-click), higher first. */
  prio = 0;
  private wasAuto = false;
  /** The Tx watchdog stopped it, and the operator hasn't been back. */
  private doggedAt: number | null = null;
  get dogged(): boolean {
    return this.doggedAt !== null && !this.seq.auto && this.seq.touchedAt <= this.doggedAt;
  }
  /** The Rx Frequency pane cleared: this station's lines from before then not shown in it. */
  rxFrom = -Infinity;
  /** QSOs waiting for the log dialog's answer, oldest first: one finished while another waits joins the queue
   * (never replaces it: in a run they come faster than they're answered). */
  logAsks: LogAsk[] = [];
  /** The one the dialog shows. */
  get logAsk(): LogAsk | null {
    return this.logAsks[0] ?? null;
  }
  txLines: TxLine[] = [];
  /** The decodes that went in the Rx Frequency pane (by id: decided as each came, as WSJT-X does). */
  rxIds = new Set<number>();
  /** A period's decodes are in hand (its start), or -Infinity. */
  private doneFor = -Infinity;
  /** Periods this station transmitted in (their decodes are its own signal). */
  private txPeriods = new Set<number>();
  /** The periods heard (not transmitted in): their signals' frequencies, Hz (a clear Tx frequency for CQ). */
  private heardHz = new Map<number, number[]>();
  /** The last minute's signals (both cycles), for `retune`. */
  private heardSig = new Map<number, Heard[]>();
  /** My CQs in a row that nobody answered. */
  private cqMisses = 0;
  /** My last CQ's slot (a CQ in the slot after it goes on where it was). */
  private lastCq = -Infinity;
  /** The slots my CQs were asked for, lately. */
  private cqSlots = new Set<number>();
  private chain: Promise<void> = Promise.resolve();
  private minute = Math.floor(serverNow() / 60000);
  private latchAt = 0;
  /** The slot of the operator's CQ (the CQ button, Tx 6) once it went out: see `FtSeq.freshCq`. */
  private cqSlot: { ms: number; press: number } | null = null;
  /** Who I called first, gave up on, logged, and my overs to each: kept across loading the page again (ftrun.ts). */
  private mem = new RunMemory('hl2trx.ftrun', () => serverNow());
  private wr: { until: number; calls: number } | null = null;
  private qsoStart: number | null = null;
  /** The station in hand last sent to the lookup window. */
  private lookedUp = '';
  private lastDx = '';
  private stopTick: () => void;
  private offInst: (() => void) | null = null;
  private inst: host.FtLike | undefined;
  /** Hound: the SuperFox decoder beside the FT8 one (made when Hound is first on; its decodes stay when it's off). */
  fox: SfoxDecoder | null = null;
  private offHost: () => void;
  private offStation: () => void;
  private subs = new Set<() => void>();
  private version = 0;
  private std = new Map<string, boolean>();
  private settings: FtTxSettings;

  constructor(
    readonly rx: number,
    mode: FtMode,
    private readonly env: Env,
  ) {
    this.mode = mode;
    this.settings = loadSettings();
    this.seq = this.make(mode, {});
    this.stopTick = ticker.every(200, () => this.tick());
    this.offHost = host.onChange(() => this.hook());
    const offA = onStation(() => this.station());
    const offB = LB.onBookStation(() => this.station());
    this.offStation = () => {
      offA();
      offB();
    };
    this.hook();
    this.offTheFox();
  }

  // ------------------------------------------------------------------------------------------------ for the window

  subscribe = (f: () => void): (() => void) => {
    this.subs.add(f);
    return () => this.subs.delete(f);
  };

  /** Changes whenever anything shown does. */
  getVersion = (): number => this.version;

  get levelDb(): number {
    return this.settings.levelDb;
  }

  /** The QSO in hand (a call being called, or worked), or null: for the FT maps. Calling CQ (Tx6) is no QSO in hand,
   *  whatever call the DX call still holds from the last. */
  get inHand(): { call: string; grid: string; progress: Progress; dialHz: number; txFreq: number; startMs: number | null; rptSent: string; rptRcvd: string } | null {
    const s = this.seq;
    if (!s.dxCall || s.ntx === 6) return null;
    return { call: s.dxCall, grid: s.dxGrid, progress: s.progress, dialHz: this.env.dialHz(), txFreq: s.txFreq, startMs: this.qsoStart, rptSent: s.rptSent, rptRcvd: s.rptRcvd };
  }

  /** Working a Fox as a hound. */
  get hound(): boolean {
    return this.seq.hound;
  }

  /** When a hound's calling stops (Enable Tx off, unless it's set again), ms; null: not calling. */
  get houndUntil(): number | null {
    const s = this.seq;
    return s.hound && s.auto && s.ntx !== 3 ? s.autoSetAt + CALL_LIMIT_MS : null;
  }

  /** Whether a decode is of interest: a hound's are the Fox's part of the passband (Rx all: every one). */
  shows(d: { freq: number }): boolean {
    return !this.hound || this.seq.s.houndRxAll || d.freq <= FOX_TOP_HZ;
  }

  /** The SuperFox decoder on while a hound listens. */
  private followFox(): void {
    const on = this.hound && !!this.inst;
    if (on)
      this.fox ??= new SfoxDecoder(this.rx, {
        dialHz: () => this.env.dialHz(),
        calls: () => [this.seq.myCall, this.seq.dxCall],
        heard: (d, p) => this.heardFox(d, p),
        changed: () => this.changed(),
      });
    this.fox?.listen(on);
  }

  /** An FST4 or FT2 decoder told where the QSO is, how far and with whom: what it tries first and a priori. */
  private aim(): void {
    const { rxFreq: rxHz, qsoProgress: progress, dxCall } = this.seq;
    if (this.inst instanceof Fst4Instance) this.inst.aim({ rxHz, progress, dxCall });
    else if (this.inst && 'setWorking' in this.inst) this.inst.setWorking(this.inHand ? { hisCall: dxCall, progress, rxFreq: rxHz } : null);
  }

  private changed(): void {
    host.setNoSpots(this.rx, this.hound);
    this.followFox();
    this.aim();
    // (what WSJT-X saves, saved as it changes)
    const { mode: _mm, trS: _t, txFirstFrozen: _f, ...seq } = this.seq.s;
    if (this.mode !== 'ft4' && this.mode !== 'ft2') seq.sendRR73 = this.seq.sendRR73;
    else seq.sendRR73 = this.settings.seq.sendRR73;
    const at = isFst4(this.mode) ? { fst4Tx: this.seq.txFreq, fst4Rx: this.seq.rxFreq } : { txFreq: this.seq.txFreq, rxFreq: this.seq.rxFreq };
    this.settings = { ...this.settings, seq, ...at, txFirst: this.seq.txFirst };
    saveSettings(this.settings);
    if (this.seq.dxCall !== this.lastDx) {
      this.lastDx = this.seq.dxCall;
      this.qsoStart = null;
    }
    // (a station now in hand, however it came to be (a double-click, the Worked map, an answer to my CQ, a hunt):
    // looked up in the lookup window, if it's open, as a click on it would)
    const hand = this.inHand?.call ?? '';
    if (hand !== this.lookedUp) {
      this.lookedUp = hand;
      if (hand) lookUp(hand);
    }
    this.version++;
    for (const f of this.subs) f();
  }

  /** An operator's action on the sequencer (the watchdog restarts, the result is applied). */
  act(f: (s: FtSeq) => void): void {
    this.seq.touched();
    f(this.seq);
    this.after();
  }

  /** Enable Tx, by the operator (a transmission asked for but not started yet goes when it's switched off). */
  enableTx(on: boolean): void {
    this.wr = null;
    this.act((s) => s.autoTxMode(on));
    if (!on && this.cur && this.cur.state === 'queued' && serverNow() < this.cur.slotMs) this.stop(false);
    if (on) this.note = '';
    this.tick();
  }

  /** The Run window's Start: Auto Seq on, callers answered (CQ: Max dB if it was None), CQ unless a QSO is in hand,
   *  Enable Tx on. An operator's action, as the buttons are. */
  startRun(): void {
    if (this.hound) {
      this.note = 'Hound is on: no run. Double-click the Fox to call it';
      this.changed();
      return;
    }
    this.act((s) => {
      s.s.autoSeq = true;
      if (s.s.respondCQ === 'CQ: None') s.s.respondCQ = 'CQ: Max dB';
      if (!s.dxCall || s.ntx === 6) s.backToCq();
    });
    this.enableTx(true);
    this.running = this.seq.auto;
    RS.said(this.run, 'Run started', Date.now());
    this.changed();
  }

  /** Stop: Enable Tx off (an over on the air finishes); `now`: halted, the over cut too. */
  stopRun(now: boolean): void {
    if (now) this.act((s) => s.haltTx());
    else this.enableTx(false);
    RS.said(this.run, now ? 'Run halted' : 'Run stopped', Date.now());
    this.changed();
  }

  /** The run's record cleared. */
  clearRun(): void {
    this.run = RS.newRun(Date.now());
    this.hunted.clear();
    this.changed();
  }

  /** When the operator timeout stops Enable Tx (ms), if it's on. */
  get awayAt(): number | null {
    return this.seq.auto ? this.seq.touchedAt + this.seq.s.operatorMin * 60_000 : null;
  }

  /** A SuperFox heard lately: the one being called, or with nobody chosen yet, any. */
  private superFoxHeard(): boolean {
    const last = this.fox?.get().last;
    if (!last || last.periodMs < serverNow() - CALL_LIMIT_MS) return false;
    const dx = this.seq.dxCall;
    return !dx || baseCallsign(last.fox.replace(/[<>]/g, '')) === baseCallsign(dx);
  }

  /** The lowest Tx frequency, Hz. A hound calls an ordinary Fox from 1000 Hz up (WSJT-X sees to it only as a call
   *  starts, so that one moved while it's on the air, or about to be, goes out on the Fox). Not its answer to the Fox's
   *  report, which goes on the Fox's own frequency, nor a SuperFox's hounds, who call anywhere. */
  get lowestTx(): number {
    const s = this.seq;
    return !s.hound || s.answeringFox || (s.superFox ?? this.superFoxHeard()) ? 100 : CALLS_FROM_HZ;
  }

  /** A Tx frequency below where a hound may call, moved to somewhere it may: Hound just pressed, or on as the page opens;
   *  a QSO over, that ended on the Fox's frequency; a Fox double-clicked with Shift. */
  private offTheFox(): void {
    const s = this.seq;
    if (s.txFreq >= this.lowestTx) return;
    s.txFreq = s.randomHz();
    if (this.cur && s.auto) s.restart = true;
  }

  /** The Tx frequency (a transmission in progress moves with it). */
  setTxFreq(f: number): void {
    this.act((s) => {
      const lowest = this.lowestTx;
      s.txFreq = Math.max(lowest, Math.min(3200, Math.round(f)));
      if (f < lowest && lowest === CALLS_FROM_HZ) this.note = NOT_BELOW;
      else if (this.note === NOT_BELOW) this.note = '';
      if (!s.transmitting) return;
      // (a marker dragged gives a move each pointer event: the over on the air moved at most every MOVE_MS, the
      // last place it's dragged to always sent)
      const wait = this.movedAt + MOVE_MS - Date.now();
      if (wait <= 0) {
        this.movedAt = Date.now();
        s.restart = true;
      } else
        this.moveTimer ??= setTimeout(() => {
          this.moveTimer = undefined;
          this.movedAt = Date.now();
          if (this.cur) {
            this.seq.restart = true;
            this.after();
          }
        }, wait);
    });
  }
  private movedAt = 0;
  private moveTimer: ReturnType<typeof setTimeout> | undefined;

  get clearTx(): boolean {
    return this.settings.clearTx;
  }

  setClearTx(on: boolean): void {
    this.settings.clearTx = on;
    this.changed();
  }

  setLevel(db: number): void {
    this.settings.levelDb = Math.max(-30, Math.min(0, db));
    this.changed();
  }

  /** A double-click on a decode (with its modifier keys). */
  async doubleClick(d: FtDecode, mods: Mod[]): Promise<void> {
    const fox = 'sfox' in d ? (d as FoxDecode) : null;
    if (fox && /^<\.\.\.>$/.test(fox.fox)) {
      this.note = 'The Fox’s call isn’t known yet: wait for its CQ, or type it in DX Call';
      this.changed();
      return;
    }
    const dec = await this.lineOf(d);
    this.prio = ++turnedTo;
    let r: string | null = null;
    this.act((s) => {
      r = s.doubleClick(dec, mods);
    });
    if (r === 'notFox') {
      this.note = 'Hound: a Fox sends in the even periods (:00 and :30), this one is in the other';
      this.changed();
    }
    this.tick();
  }

  // What a program listening to the session's WSJT-X UDP messages asks (digilink.ts). None of it is the operator's
  // presence: the watchdog starts again, as in WSJT-X, but not the operator timeout. `may`: it may transmit.

  /** A decode answered. Allowed to transmit: as a double-click, which turns Enable Tx on (if that's set) for a CQ, a
   *  QRZ, a station signing off, or with Hold Tx Freq on; any other message only sets the QSO up. Not allowed: the QSO
   *  set up, Enable Tx left off; nothing at all while it's on. */
  async remoteReply(d: FtDecode, mods: Mod[], may: boolean): Promise<void> {
    // (a SuperFox's line comes back from it as any other)
    const dec = await this.lineOf(this.fox?.get().decodes.find((x) => x.periodMs === d.periodMs && x.message === d.message) ?? d);
    const s = this.seq;
    const who = d.message.trim();
    if (!may && (s.auto || this.cur)) {
      this.note = `Another program asked to answer ${who}: not while Enable Tx is on (it isn’t allowed to transmit)`;
      return this.changed();
    }
    const w = words(d.message);
    const off = /^(73|RR73)$/.test(w.at(-1) ?? '');
    // (their sign-off, while my 73 to them is going out: that QSO is done)
    if (off && s.dxCall && w.includes(s.dxCall) && this.cur?.state === 'on' && / (RR)?73$/.test(this.cur.sent || this.cur.text)) return;
    s.idleMinutes = 0;
    const quick = s.s.quickCall;
    s.s.quickCall = quick && may && (/^(CQ|QRZ)$/.test(w[0] ?? '') || off || s.s.holdTxFreq);
    const r = s.doubleClick(dec, mods);
    s.s.quickCall = quick;
    this.prio = ++turnedTo;
    if (r === 'notFox') this.note = 'Hound: a Fox sends in the even periods (:00 and :30), this one is in the other';
    else if (s.dxCall && w.includes(s.dxCall)) this.note = `${s.dxCall} chosen in another program${s.auto ? '' : ': press Enable Tx to call'}`;
    this.after();
    this.tick();
  }

  /** Transmitting stopped: at once (`now`), or Enable Tx off with the over on the air finished. */
  remoteHalt(now: boolean): void {
    const s = this.seq;
    if (!s.auto && !this.cur) return;
    this.wr = null;
    this.note = now ? 'Transmitting stopped by another program (Enable Tx is off)' : 'Enable Tx is off: another program asked';
    if (now) s.haltTx();
    else {
      s.autoTxMode(false);
      if (this.cur?.state === 'queued' && serverNow() < this.cur.slotMs) this.stop(false);
    }
    this.after();
  }

  /** The free text (Tx 5) set, and chosen as the next message (`send`), as WSJT-X does: Enable Tx isn't touched. Not
   *  allowed to transmit: only set, and not while it's the message going out. */
  remoteText(text: string, send: boolean, may: boolean): void {
    const s = this.seq;
    const t = text.trim().toUpperCase();
    if (!may && s.ntx === 5 && (s.auto || this.cur)) {
      this.note = 'Another program sent a free text: not while Tx 5 is being sent (it isn’t allowed to transmit)';
      return this.changed();
    }
    s.idleMinutes = 0;
    if (t || !send) s.tx[5] = t;
    if (send && may && s.tx[5]!.trim()) {
      s.setTxMsg(5);
      s.qsoProgress = SIGNOFF;
      if (s.transmitting) s.restart = true;
      this.prio = ++turnedTo;
    } else if (send && !may) this.note = `Free text from another program in Tx 5: choose it to send it`;
    this.after();
  }

  /** The Rx Frequency pane emptied. */
  clearRx(): void {
    this.rxIds.clear();
    this.rxFrom = serverNow();
    this.changed();
  }

  /** A double-click on one of this station's own lines. */
  doubleClickTx(t: TxLine, mods: Mod[]): void {
    this.prio = ++turnedTo;
    this.act((s) => s.doubleClick({ utc: hhmmss6(t.periodMs), snr: 0, dt: 0, freq: t.freq, message: t.message, isStandard: true, isTxLine: true }, mods));
  }

  /** The log dialog answered. */
  logAnswer(q: LogAsk | null): void {
    if (q) {
      qsolog.add(q);
      // (what logging clears, only while it's still that QSO: not one begun since the dialog opened)
      const dx = this.seq.dxCall;
      if (!dx || baseCallsign(dx) === baseCallsign(q.call)) this.seq.acceptQso();
    }
    this.logAsks = this.logAsks.slice(1);
    this.after();
  }

  /** The window's keys (WSJT-X's), true when one was taken. */
  key(name: string): boolean {
    const known = ['Escape', 'Alt+H', 'Alt+C', 'Alt+G', 'Alt+R', 'Ctrl+R', 'Shift+E', 'Ctrl+E', 'F4'];
    const alt = this.seq.s.alternateBindings && ['F1', 'F2', 'F3', 'F5', 'F6'].includes(name);
    if (!known.includes(name) && !alt) return false;
    this.act((s) => s.key(name));
    return true;
  }

  /** The mode changed (a new sequencer, carrying the QSO; anything in hand stops). */
  setMode(mode: FtMode): void {
    if (mode === this.mode) return;
    this.stop(true);
    this.mode = mode;
    const s = this.seq;
    this.seq = this.make(mode, {
      dxCall: s.dxCall,
      dxGrid: s.dxGrid,
      qsoProgress: s.progress,
      ntx: s.ntx,
      txEnabled: false,
      rpt: s.rpt,
      lastCallsign: s.lastCallsign,
    });
    this.doneFor = -Infinity;
    this.offTheFox();
    this.changed();
  }

  dispose(): void {
    this.stop(true);
    this.stopTick();
    host.setNoSpots(this.rx, false);
    this.offInst?.();
    this.fox?.listen(false);
    this.offHost();
    this.offStation();
    this.subs.clear();
  }

  // ------------------------------------------------------------------------------------------------ inside

  private make(mode: FtMode, st: Partial<SeqState>): FtSeq {
    const me = loadStation();
    const set = this.settings;
    const seq = new FtSeq(
      { ...set.seq, ...(isFst4(mode) ? { mode: 'FST4', trS: fst4Period(mode) } : { mode: MODE_NAME[mode] as SeqSettings['mode'] }) },
      { myCall: me.call || 'NOCALL', myGrid: me.locator.slice(0, 4), txFreq: isFst4(mode) ? set.fst4Tx : set.txFreq, rxFreq: isFst4(mode) ? set.fst4Rx : set.rxFreq, txFirst: set.txFirst, ...st },
    );
    seq.myLocator = me.locator;
    seq.gridOf = grids.gridOf;
    seq.never = never.isNever;
    seq.randomHz = () => this.houndSpot();
    seq.genStdMsgs(String(seq.rpt));
    seq.onLog = (q) => this.logged(q.how);
    return seq;
  }

  /** The station changed: my call and grid in the messages. */
  private station(): void {
    const me = loadStation();
    const s = this.seq;
    const call = me.call || 'NOCALL';
    // (a new call of my own: Tx5 too, which is otherwise kept while it's the same station)
    const newCall = call !== s.myCall;
    s.myCall = call;
    s.myGrid = me.locator.slice(0, 4);
    s.baseCall = baseCallsign(s.myCall);
    s.genStdMsgs(String(s.rpt), newCall);
    this.changed();
  }

  private hook(): void {
    const inst = host.instance(this.rx);
    if (inst === this.inst) return;
    this.offInst?.();
    this.inst = inst;
    this.offInst = inst ? inst.onDecodes((d, p, more?: boolean) => this.heard(d, p, more)) : null;
    host.setNoSpots(this.rx, this.hound);
    this.followFox();
    this.aim();
  }

  private logged(how: 'dialog' | 'auto'): void {
    const me = loadStation();
    const s = this.seq;
    const now = serverNow();
    const q: qsolog.Qso = {
      call: s.dxCall,
      grid: s.dxGrid,
      mode: MODE_NAME[this.mode],
      freqHz: Math.round(this.env.dialHz() + s.txFreq),
      rptSent: s.rptSent,
      rptRcvd: s.rptRcvd,
      timeOn: this.qsoStart ?? now,
      timeOff: now,
      myCall: me.call,
      myGrid: me.locator,
      comment: '',
    };
    if (!q.call) return;
    // (the same QSO again, its last message repeated (my RR73 or theirs not copied): logged once)
    if (!this.mem.logged(this.band(), baseCallsign(q.call), MODE_NAME[this.mode])) return;
    cand.worked(q.call);
    {
      const band = this.band();
      const news = cand.newsOf(q.call, q.grid, cand.workedOn(band));
      this.run.qsos.push({ call: q.call, ms: Date.now(), band, news: [...news], hunted: this.hunted.has(baseCallsign(q.call)) });
      RS.said(this.run, `${how === 'auto' ? 'Logged' : 'QSO complete, the log dialog asks:'} ${q.call}${news.size ? ` (${[...news].map((n) => cand.NEW_TEXT[n]).join(', ')})` : ''}`, Date.now());
    }
    if (this.chased === baseCallsign(q.call)) this.chased = '';
    if (how === 'auto') qsolog.add(q);
    else this.logAsks = [...this.logAsks, q];
  }

  private async standard(message: string): Promise<boolean> {
    const k = this.std.get(message);
    if (k !== undefined) return k;
    let v: boolean;
    if (datatx.ready()) {
      // (WSJT-X's stdmsg: the packer gives anything but free text)
      const c = await datatx.check(this.mode, message);
      v = c.ok ? c.kind !== 'free text' : false;
      if (c.error === 'not connected') v = looksStandard(message);
      else if (this.std.size < 20000) this.std.set(message, v);
    } else v = looksStandard(message);
    return v;
  }

  private async decodeOf(d: FtDecode): Promise<Decode> {
    return { utc: hhmmss6(d.periodMs), snr: d.snr, dt: d.dt, freq: Math.round(d.freq), message: d.message, isStandard: await this.standard(d.message) };
  }

  /** A period's decodes: through the sequencer in order (after any still in hand). `more`: some of a period's (FT2's
   *  later windows), its own lot come already or yet to come. */
  private heard(ds: FtDecode[], periodMs: number, more = false): void {
    this.chain = this.chain.then(async () => {
      if (this.seq.freshCq && this.cqSlot !== null && this.cqSlot.press === this.seq.cqPresses && periodMs > this.cqSlot.ms) {
        this.seq.freshCq = false;
        this.cqSlot = null;
      }
      const mine = this.txPeriods.has(periodMs);
      if (!mine) {
        const P = PERIOD_MS[this.mode];
        this.heardHz.set(periodMs, [...((this.mode === 'ft2' && this.heardHz.get(periodMs)) || []), ...ds.map((d) => d.freq)]);
        this.heardSig.set(periodMs, [...((this.mode === 'ft2' && this.heardSig.get(periodMs)) || []), ...ds.map((d) => ({ hz: d.freq, snr: d.snr }))]);
        for (const k of this.heardSig.keys()) if (k < periodMs - 4 * P) this.heardSig.delete(k);
        for (const k of this.heardHz.keys()) if (k < periodMs - 12 * P) this.heardHz.delete(k);
        // (my cycle heard: the Tx frequency still clear in it, or moved to where it is; transmitting or not)
        if (inMyCycle(periodMs, P, this.seq.txFirst)) this.keepClear(myCycle(this.heardHz, periodMs + 2 * P, P));
      }
      const shown = ds.filter((d) => this.shows(d));
      if (!mine && shown.length) {
        const decs = await Promise.all(shown.map((d) => this.decodeOf(d)));
        const dxWas = this.seq.dxCall;
        for (const [i, d] of decs.entries()) {
          const out = this.seq.onDecode(d);
          if (this.seq.rxPane(d)) this.rxIds.add(shown[i]!.id);
          if (out.includes('cqFirst')) this.latchAt = serverNow();
          if (out.includes('waitReply')) this.wr = { until: serverNow() + 8 * PERIOD_MS[this.mode], calls: this.seq.autoCalls };
        }
        // (the run's own choices have no part in a hound's QSO)
        if (!this.hound) this.dropBlocked(dxWas);
        if (!this.hound && !more) this.answerAnother(decs, periodMs);
        this.remember(decs, periodMs);
        this.see(decs, periodMs);
        if (more) this.countCallers(decs);
        else if (!this.hound) {
          this.countMisses(decs, periodMs);
          this.hunt(decs, periodMs);
          this.maybeFlip(periodMs);
        }
      } else if (!mine && !this.hound && !more) {
        this.countMisses([], periodMs);
        this.maybeFlip(periodMs);
      }
      while (this.rxIds.size > 2000) this.rxIds.delete(this.rxIds.values().next().value!);
      if (!more) this.doneFor = Math.max(this.doneFor, periodMs);
      this.after();
      this.tick();
    });
  }

  /** A line as the sequencer reads it. (A SuperFox's free text is the Fox's too, though it doesn't say so.) */
  private async lineOf(d: FtDecode): Promise<Decode> {
    if (!('sfox' in d)) return this.decodeOf(d);
    const fox = d as FoxDecode;
    return fox.sfox === 'text' ? { ...this.foxLine(fox), message: `CQ ${fox.fox}`, isStandard: true } : this.foxLine(fox);
  }

  private foxLine(d: FoxDecode): Decode {
    return { utc: hhmmss6(d.periodMs), snr: d.snr, dt: d.dt, freq: d.freq, message: d.message, isStandard: d.sfox !== 'text', superFox: true };
  }

  /** A SuperFox's lines, to the hound as an ordinary Fox's are (its free text only to be read). */
  private heardFox(ds: FoxDecode[], periodMs: number): void {
    ftfiles.heardBeside(this.inst, periodMs);
    this.chain = this.chain.then(() => {
      if (!this.hound || this.txPeriods.has(periodMs)) return;
      const decs = ds.map((d) => this.foxLine(d));
      for (const [i, d] of decs.entries()) {
        if (d.isStandard) this.seq.onDecode(d);
        if (this.seq.rxPane(d)) this.rxIds.add(ds[i]!.id);
      }
      this.remember(decs.filter((d) => d.isStandard), periodMs);
      this.see(decs.filter((d) => d.isStandard), periodMs);
      this.after();
      this.tick();
    });
  }

  /** A station taken up by the sequencer as it called me, starting a QSO (not one going on, nor its last message
   *  again): not answered, if it's in the log on this band and mode already (no new contact), or given up on
   *  GIVE_UPS times lately (it can't hear me). Back to CQ's rules at once: the next caller, the queue, a CQ. */
  private dropBlocked(dxWas: string): void {
    const s = this.seq;
    if (!s.auto || !s.s.autoSeq || !s.dxCall || s.dxCall === dxWas || s.qsoProgress > 2) return;
    const dx = s.dxCall;
    const worked = this.workedHere(dx);
    if (!worked && !this.mem.blocked(this.band(), baseCallsign(dx), s.s.huntAgainMin * 60_000)) return;
    s.callCq();
    s.freshCq = false;
    this.note = worked ? `${dx} worked already on this band: not answered` : `${dx} given up on twice lately: not answered`;
  }

  /** The DX gone quiet before its roger (a period of theirs, nothing from them to me in it) and another station
   * calling me in it: that one answered instead, as a double-click on it would (the strongest of them). */
  private answerAnother(decs: Decode[], periodMs: number): void {
    const s = this.seq;
    if (!s.s.answerOthers || !s.auto || !s.dxCall || !s.s.autoSeq) return;
    // (only replying or sending my report: the DX hasn't given me a roger, nothing of the QSO is lost)
    if (s.qsoProgress !== 1 && s.qsoProgress !== 2) return;
    if (inMyCycle(periodMs, PERIOD_MS[this.mode], s.txFirst)) return;
    const me = [s.myCall, s.baseCall].filter(Boolean);
    const dx = baseCallsign(s.dxCall);
    const toMe = decs
      .map((d) => ({ d, w: d.message.trim().toUpperCase().replace(/[<>]/g, '').split(/\s+/) }))
      .filter((x) => x.w.length >= 2 && me.includes(x.w[0]!) && !me.includes(x.w[1]!) && baseCallsign(x.w[1]!) !== s.baseCall);
    if (toMe.some((x) => baseCallsign(x.w[1]!) === dx)) return;
    const others = toMe.filter((x) => !x.w.includes('73') && !x.w.includes('RR73') && !x.w.includes('RRR') && x.d.isStandard && /^[A-Z0-9/]{3,}$/.test(x.w[1]!) && !never.isNever(x.w[1]!));
    if (!others.length) return;
    const pick = others.reduce((a, b) => (b.d.snr > a.d.snr ? b : a));
    const was = s.dxCall;
    s.doubleClick(pick.d, []);
    if (s.dxCall !== was) {
      this.prio = ++turnedTo;
      this.note = `${was} gone quiet: answering ${s.dxCall}`;
    }
  }

  /** The last minute's decodes, by period (to see who is calling whom). */
  private recent: { periodMs: number; w: string[]; d: Decode }[] = [];
  /** The band (as the logbook names it). */
  private band(): string {
    return bandOf(this.env.dialHz());
  }

  private remember(decs: Decode[], periodMs: number): void {
    const P = PERIOD_MS[this.mode];
    this.recent = [...this.recent.filter((r) => r.periodMs >= periodMs - 4 * P), ...decs.map((d) => ({ periodMs, w: words(d.message), d }))];
  }

  /** In the logbook on this band and mode already (B4, or a dupe by its rule). */
  private workedHere(call: string): boolean {
    const m = LB.markNow(call, bandOf(this.env.dialHz()), MODE_NAME[this.mode]);
    return m === 'dupe' || m === 'b4';
  }

  /** DX: on another continent from mine, or further than DX_KM. */
  private isDx(call: string, grid: string): boolean {
    const me = cty.lookup(this.seq.myCall)?.continent;
    const them = cty.lookup(call)?.continent;
    if (me && them && me !== them) return true;
    const g = grid || grids.gridOf(call);
    const p = g ? gridPath(this.seq.myLocator || this.seq.myGrid, g) : null;
    return !!p && p.km > DX_KM;
  }

  /** Nobody calling me in a period of the other cycle, CQ next: rather than CQ into silence, the best station heard
   * calling CQ in it answered (or, with `huntWho` 'free', just finishing a QSO with another), as a double-click
   * would. Best by `huntBy` (candidates.ts: my report of it, or what PSK Reporter says of it hearing me; less 4 dB
   * for each station seen calling it lately: a pile-up is a poor bet), after the operator's priority (with 'hears me
   * first', one hearing me before any that doesn't say, then the priority). Not: one worked on this band and mode, one I
   * called lately that didn't answer, a CQ to somewhere else (CQ DX from my own continent too), below HUNT_SNR, outside
   * the chosen countries and continents, or not new enough by `huntNeed`, or ignored, or on the never-answer list. Not straight after the
   * operator's CQ. The station called gets `huntCalls`. (The operator timeout stops it all: see tick.) */
  private hunt(decs: Decode[], periodMs: number): void {
    const s = this.seq;
    const P = PERIOD_MS[this.mode];
    if (!s.auto || !s.s.autoSeq || s.ntx !== 6 || s.qsoProgress !== 0 || s.freshCq) return;
    if (inMyCycle(periodMs, P, s.txFirst)) return;
    const me = [s.myCall, s.baseCall].filter(Boolean);
    const toMe = (w: string[]) => w.length >= 2 && me.includes(w[0]!) && !/^(73|RR73|RRR)$/.test(w.at(-1)!);
    const band = this.band();
    const wait = s.s.huntAgainMin * 60_000;
    const home = cty.lookup(s.myCall)?.iso2 ?? '';
    const away = (call: string) => !s.s.skipHome || !home || (cty.lookup(call)?.iso2 ?? '') !== home;
    // first, a station calling me (this period: one the sequencer passed over, as worked already) or that called me
    // while I was busy and has stopped (the queue): the strongest of the last 2 minutes
    // (each station's latest message only: one that has since sent its 73, or turned to someone else, isn't queued)
    const latest = new Map<string, (typeof this.recent)[number]>();
    for (const r of this.recent) if (r.periodMs <= periodMs && r.periodMs >= periodMs - 4 * P && r.w[1]) latest.set(r.w[0] === 'CQ' ? (cqOf(r.w)?.call ?? '') : r.w[1], r);
    const worked = cand.workedOn(band);
    cand.expireIgnored(s.s.ignoreForMin * 60_000);
    const wanted = (call: string, grid: string) =>
      cand.placeOk(call, s.s.huntCountries, s.s.huntContinents) && (s.s.huntNeed === 'any' || cand.needPasses(cand.needOf(call, grid, worked), s.s.huntNeed));
    const priority = cand.priorityOf(s.s.huntPriority);
    const queued = s.s.answerOthers && s.s.respondCQ !== 'CQ: None' && [...latest.values()]
      .filter((r) => toMe(r.w) && r.d.isStandard && away(r.w[1]!) && wanted(r.w[1]!, ''))
      .filter((r) => !me.includes(r.w[1]!) && baseCallsign(r.w[1]!) !== s.baseCall && baseCallsign(r.w[1]!) !== baseCallsign(s.myCall) && baseCallsign(r.w[1]!) !== baseCallsign(s.dxCall) && this.mem.mayCall(band, baseCallsign(r.w[1]!), wait))
      .filter((r) => !this.workedHere(r.w[1]!) && !never.isNever(r.w[1]!))
      .sort((a, b) => b.d.snr - a.d.snr)[0];
    if (queued) {
      this.mem.initiated(band, baseCallsign(queued.w[1]!));
      s.doubleClick(queued.d, []);
      this.prio = ++turnedTo;
      this.note = `Answering ${queued.w[1]}, who called while I was busy`;
      return;
    }
    // (a CQ of mine first, after a QSO: stations wait to call me then; another's CQ answered only once mine went
    // unanswered)
    if (!s.s.hunt || this.cqMisses < 1) return;
    const myCont = cty.lookup(s.myCall)?.continent ?? '';
    const now = Date.now();
    let best: { d: Decode; call: string; score: number; ev: cand.Evidence; cq: boolean; group: number; tier: number; news: Set<cand.New> } | null = null;
    for (const d of decs) {
      const w = words(d.message);
      const c = cqOf(w) ?? (s.s.huntWho === 'free' ? finishing(w, me) : null);
      if (!c || !d.isStandard || d.snr < HUNT_SNR[this.mode]) continue;
      const call = baseCallsign(c.call);
      if (me.includes(c.call) || call === s.baseCall || !away(c.call)) continue;
      const cont = cty.lookup(c.call)?.continent ?? '';
      if (c.to && !(c.to === 'DX' ? cont !== myCont || !myCont : c.to === myCont)) continue;
      if (!this.mem.mayCall(band, call, wait)) continue;
      if (this.workedHere(c.call)) continue;
      if (!wanted(c.call, c.grid) || cand.isIgnored(c.call) || never.isNever(c.call)) continue;
      const pile = new Set(this.recent.filter((r) => r.w[0] === c.call && r.w[1] && !me.includes(r.w[1])).map((r) => r.w[1])).size;
      const ev = cand.evidence(c.call, band, MODE_NAME[this.mode], now);
      const score = cand.huntScore(d.snr, ev, pile, s.s.huntBy);
      if (score === null) continue;
      // (hearing me first with 'hears me first'; then the operator's priority (a new continent, country, square on this
      // band); then the score)
      const group = cand.huntGroup(ev, s.s.huntBy);
      const news = cand.newsOf(c.call, c.grid, worked);
      const tier = cand.tierOf(news, priority);
      if (!best || group < best.group || (group === best.group && (tier < best.tier || (tier === best.tier && score > best.score)))) best = { d, call, score, ev, cq: w[0] === 'CQ', group, tier, news };
    }
    // (the CQs heard without a locator: looked up, for the next period's choice)
    if (s.s.qrzGrids) gridfill.want(decs.map((d) => cqOf(words(d.message))).flatMap((c) => (c && !c.grid ? [c.call] : [])));
    if (!best) return;
    this.mem.initiated(band, best.call);
    this.chased = best.call;
    this.hunted.add(best.call);
    this.run.hunts += 1;
    const was = s.txFreq;
    s.doubleClick(best.d, []);
    // (not on the DX's own frequency, where everyone calling it piles up (it decodes the whole passband): at mine if
    // it's clean, else the least interference)
    const heard = [...this.heardSig.values()].flat();
    const W = SIGNAL_HZ[this.mode];
    s.txFreq = !this.settings.clearTx || s.s.holdTxFreq || interference(heard, W, was) < 0.1 ? was : quietestTxFreq(heard, W, was, 0, 10, ...this.clearIn());
    this.prio = ++turnedTo;
    const top = priority.find((p) => best.news.has(p));
    const hears = (top ? `, ${cand.NEW_TEXT[top]}` : '') + (best.ev.kind === 'hears' ? ` (hears me${best.ev.snr === null ? '' : ` ${best.ev.snr > 0 ? '+' : ''}${best.ev.snr} dB`})` : '');
    this.note = best.cq ? `Nobody calling: answering ${best.call}'s CQ${hears}` : `Nobody calling: calling ${best.call}, finishing its QSO${hears}`;
  }

  /** Where a clear Tx frequency is looked for, Hz. */
  private clearIn(): [number, number] {
    return isFst4(this.mode) ? FST4_HZ : [Math.max(LO_HZ, this.lowestTx), HI_HZ];
  }

  /** Nobody answering (2 CQs in a row, or a station given up on): the Tx moved, with Clear Tx for CQ on and Hold Tx
   *  Freq off, to where the last minute's signals would interfere least, at least 100 Hz from here. */
  private retune(why: string): void {
    const s = this.seq;
    if (!this.settings.clearTx || s.s.holdTxFreq) return;
    const f = quietestTxFreq([...this.heardSig.values()].flat(), SIGNAL_HZ[this.mode], s.txFreq, 100, 10, ...this.clearIn());
    this.cqMisses = 0;
    if (f === s.txFreq) return;
    this.note = `Tx ${s.txFreq} → ${f} Hz: ${why}, to the quietest spot`;
    s.txFreq = f;
    if (this.cur) s.restart = true;
  }

  /** Somewhere for a hound to call from: clear of who was heard in my cycle, up to 3 minutes back. */
  private houndSpot(): number {
    const P = PERIOD_MS[this.mode];
    const mine = [...this.heardHz].filter(([p]) => inMyCycle(p, P, this.seq.txFirst)).sort((a, b) => b[0] - a[0]);
    return clearSpot(mine.map(([, h]) => h), SIGNAL_HZ[this.mode], callingHz, CALLS_FROM_HZ) ?? callingHz();
  }

  /** Somebody calling me: my CQs are answered. */
  private countCallers(decs: Decode[]): boolean {
    const me = [this.seq.myCall, this.seq.baseCall].filter(Boolean);
    if (!decs.some((d) => me.includes(words(d.message)[0]!))) return false;
    this.cqMisses = 0;
    this.unanswered = 0;
    return true;
  }

  /** A period of the other cycle heard: nobody calling me after my CQ counted, 2 in a row a retune. */
  private countMisses(decs: Decode[], periodMs: number): void {
    const s = this.seq;
    const P = PERIOD_MS[this.mode];
    if (inMyCycle(periodMs, P, s.txFirst)) return;
    if (this.countCallers(decs)) return;
    if (s.auto && this.cqSlots.has(periodMs - P) && s.ntx === 6 && s.qsoProgress === 0) {
      this.unanswered += 1;
      if (++this.cqMisses >= 2) {
        this.retune('no answer to my CQ');
        this.cqMisses = 1;
      }
    } else if (!this.cqSlots.has(periodMs - P)) this.cqMisses = 0;
  }

  /** Clear Tx for CQ: with CQ the message selected (not answering anyone) and Hold Tx Freq off, the Tx frequency
   * moved when my cycle's newest period (`cycles`, newest first) has someone on it, if there's somewhere free. */
  private keepClear(cycles: number[][]): void {
    const s = this.seq;
    if (!this.settings.clearTx || s.s.holdTxFreq || s.ntx !== 6) return;
    const f = pickTxFreq(cycles, SIGNAL_HZ[this.mode], s.txFreq, ...this.clearIn());
    if (f === s.txFreq) return;
    this.note = `Tx ${s.txFreq} → ${f} Hz: clear in my cycle`;
    s.txFreq = f;
    // (a transmission asked for, not yet on the air: it goes at the new frequency)
    if (this.cur) s.restart = true;
  }

  /** The band at the last tick. */
  private bandWas = '';
  /** Changes waiting for my over to end. */
  private afterOvers: (() => void)[] = [];

  /** `f` once nothing of mine is on the air or asked for (at once if nothing is): a band change never under power,
   *  as an amplifier or filter board switching with RF present can fault (or worse). Enable Tx goes off first, so no
   *  next over is asked for meanwhile. */
  whenOff(f: () => void): void {
    if (!this.cur) return f();
    if (this.seq.auto) this.enableTx(false);
    this.afterOvers.push(f);
    this.note = 'Band change: after this over';
    this.changed();
  }

  /** After the sequencer moved: a halt, a new message for the transmission in hand, the window told. */
  private after(): void {
    const s = this.seq;
    if (s.auto && !this.wasAuto) {
      this.prio = ++turnedTo;
      // (a note that Enable Tx went off is stale once it's back on, however it came on: a double-click, a key...)
      if (/Enable Tx (is )?off/.test(this.note)) this.note = '';
    }
    if (!s.auto) this.running = false;
    // (Enable Tx gone off with nothing said why: said, so a run never stops in silence)
    if (!s.auto && this.wasAuto && !this.note) this.note = s.s.afterQso === 'stop' && s.ntx === 6 ? 'QSO over: Enable Tx is off (After a QSO: stop)' : 'Enable Tx is off';
    this.wasAuto = s.auto;
    if (s.halted) {
      s.halted = false;
      this.stop(true);
    }
    this.offTheFox();
    // (an FT2 over is changed only while nothing of its message has gone)
    const fixed = this.mode === 'ft2' && !!this.cur && serverNow() > this.cur.slotMs + LATE_MS.ft2;
    if (s.restart && this.cur && !fixed) {
      const text = s.txStart(false);
      if (!text) this.stop(true);
      else if (text !== this.cur.text || s.txFreq !== this.cur.audioHz) {
        datatx.update(this.cur.id, { text: text === this.cur.text ? undefined : text, audioHz: s.txFreq === this.cur.audioHz ? undefined : s.txFreq });
        this.cur.text = text;
        this.cur.sent = text;
        this.cur.audioHz = s.txFreq;
        // (on the air already: its Tx line is what it now sends)
        const c = this.cur;
        this.txLines = this.txLines.map((l) => (l.periodMs === c.slotMs ? { ...l, freq: c.audioHz, message: text } : l));
      }
    }
    s.restart = false;
    this.changed();
  }

  /** Stop the transmission in hand (`now`: on the air too). */
  private stop(now: boolean): void {
    if (!this.cur) return;
    datatx.cancel(this.cur.id, now);
  }

  /** The clock: the watchdog, the timers, and my slot's transmission. */
  private tick(): void {
    const now = serverNow();
    const s = this.seq;
    let moved = false;
    // (the band changed: a QSO going on there is over, its station not called on this one; CQ's rules here)
    const band = this.band();
    // (and Enable Tx off: a new band's antenna wants tuning, its amplifier band settling, before anything is sent)
    if (this.bandWas && band !== this.bandWas) {
      const dx = s.dxCall;
      if (dx) {
        s.callCq();
        s.freshCq = false;
      }
      if (s.auto) {
        s.autoTxMode(false);
        if (this.cur && this.cur.state === 'queued') this.stop(false);
      }
      this.note = `${band}: Enable Tx off, tune the antenna first${dx ? ` (${dx} dropped: that QSO was on ${this.bandWas})` : ''}`;
      moved = true;
    }
    this.bandWas = band;
    const m = Math.floor(now / 60000);
    if (m !== this.minute) {
      this.minute = m;
      s.minuteTick();
      moved = true;
    }
    if (this.running) s.idleMinutes = 0;
    else if (s.guiTick()) {
      this.note = `Tx watchdog: no operator action for ${s.watchdog} min, Enable Tx is off`;
      this.stop(true);
      s.watchdogTripped = false;
      this.doggedAt = Date.now();
      moved = true;
    }
    // (the operator timeout: nobody at the page for so long, Enable Tx off; a QSO in hand finished first, not for ever)
    if (s.auto) {
      const late = Date.now() - s.touchedAt - s.s.operatorMin * 60_000;
      if (late > 0 && (s.qsoProgress === 0 || !s.dxCall || late > graceMs(this.mode))) {
        s.autoTxMode(false);
        if (this.cur && this.cur.state === 'queued') this.stop(false);
        this.note = `No operator action for ${s.s.operatorMin} min: Enable Tx is off`;
        moved = true;
      }
    }
    // (a hound calling: only so long without the operator)
    const until = this.houndUntil;
    if (until !== null && Date.now() >= until) {
      s.autoTxMode(false);
      if (this.cur && this.cur.state === 'queued') this.stop(false);
      this.note = `Hound: called for ${CALL_LIMIT_MS / 60_000} min, Enable Tx is off. Press it to go on calling`;
      moved = true;
    }
    if (s.selected && now - this.latchAt > LATCH_MS) s.release();
    if (this.wr && now > this.wr.until) {
      if (this.wr.calls === s.autoCalls && s.auto) s.autoTxMode(false);
      this.wr = null;
      moved = true;
    }
    if (moved) this.after();

    const P = PERIOD_MS[this.mode];
    const S = this.slotFrom(now);
    // (just moved to the other cycle: a period's rest after my last over, never two back to back)
    if (!this.cur && S < this.restUntil) return;
    if (this.cur) {
      // (one asked for another slot, not started: the slot moved, it goes)
      if (this.cur.slotMs !== S && this.cur.state === 'queued' && now < this.cur.slotMs && !this.cur.keep) this.stop(false);
      return;
    }
    // (the log dialog waiting for an answer holds nothing up: it has the QSO it asks about, and the next goes on)
    if (!s.auto) {
      if (this.note.startsWith('Holding: ')) {
        this.note = '';
        this.changed();
      }
      return;
    }
    if (now < S - ASK_MS[this.mode]) return;
    if (!datatx.ready()) {
      this.note = 'Transmitting needs the Transmit panel connected (and an encoder on the server)';
      s.haltTx();
      this.after();
      return;
    }
    // (one transmitter: another of the page's decoders may have this slot, or want it more)
    let replace: number | undefined;
    const rival = this.rivalFor(S, now);
    if (rival) {
      const o = rival.cur;
      if (o && o.state === 'queued' && rival.prio < this.prio) replace = o.id;
      else {
        const why = `Holding: ${rival.env.source()} has this slot`;
        if (this.note !== why) {
          this.note = why;
          this.changed();
        }
        return;
      }
    }
    if (this.note.startsWith('Holding: ')) this.note = '';
    // (the same message to a station, unanswered, as many times as allowed, or HARD_CAP overs to it whatever they
    // said: stop, or back to CQ, as set)
    // (a hound calls for as long as it's let: a pile-up takes many calls. Its limit is houndUntil's.)
    const next = this.hound ? '' : (s.tx[s.ntx] ?? '');
    const lim = this.hound ? { n: 0, extended: false } : this.callLimit(S);
    const n = next && !/^CQ\b/.test(next) ? this.repeats(next) : 0;
    const capped = !!s.dxCall && !!next && !/^CQ\b/.test(next) && this.mem.oversTo(this.band(), baseCallsign(s.dxCall)) >= HARD_CAP;
    // (2 calls to a station unanswered, more to come: perhaps it can't hear me for what's on my frequency at its end:
    // the rest from the quietest spot, once a station (Clear Tx on))
    if (s.dxCall && n === MOVE_AFTER_CALLS && (lim.n === 0 || n < lim.n) && !capped && !this.movedFor.has(s.dxCall)) {
      this.movedFor.add(s.dxCall);
      this.retune(`no answer from ${s.dxCall} after ${n} calls`);
    }
    // (the DX still calling CQ at the last of my usual calls: it's free but hasn't heard me, perhaps for what's on my
    // frequency at its end: the rest of my calls from the quietest spot)
    if (s.dxCall && lim.extended && n === s.s.maxCalls && n < lim.n && !this.movedFor.has(s.dxCall)) {
      this.movedFor.add(s.dxCall);
      this.retune(`${s.dxCall} still calling CQ`);
    }
    if (s.dxCall && next && ((lim.n > 0 && n >= lim.n) || capped)) {
      const dx = s.dxCall;
      const why0 = capped ? `${HARD_CAP} overs to ${dx}` : `No answer from ${dx} after ${lim.n} calls`;
      this.mem.gaveUpOn(this.band(), baseCallsign(dx));
      this.run.giveUps += 1;
      // (one the hunt chose that hears me, as PSK Reporter says, and still didn't answer: counted, ignored at the
      // limit)
      let ignored = false;
      if (this.chased === baseCallsign(dx)) {
        this.chased = '';
        if (cand.evidence(dx, this.band(), MODE_NAME[this.mode], Date.now()).kind === 'hears') ignored = cand.attemptFailed(dx, this.band(), s.s.ignoreAfter, s.s.ignoreWithinMin * 60_000);
        if (ignored) this.run.ignored += 1;
      }
      this.retune(`no answer from ${dx}`);
      const why = ignored ? `${why0} (it hears me: ignored now)` : why0;
      if (s.s.afterMaxCalls === 'cq') {
        s.backToCq();
        s.freshCq = false;
        this.note = `${why}: calling CQ`;
      } else {
        s.haltTx();
        this.note = `${why}: Enable Tx is off`;
      }
      if (s.s.afterMaxCalls !== 'cq') {
        this.after();
        return;
      }
    }
    // (a SuperFox's call typed in, not double-clicked)
    if (this.hound && s.dxCall && s.superFox === undefined && this.superFoxHeard()) s.isSuperFox();
    const text = s.txStart(true);
    if (!text) {
      if (this.hound) this.note = 'Hound: double-click the Fox to call it';
      this.after();
      return;
    }
    if (this.qsoStart === null && s.dxCall) this.qsoStart = S;
    if (/^CQ\b/.test(text)) {
      // (a CQ starting, not one going on: a clear frequency in my cycle, from the last of it heard)
      if (this.lastCq !== S - 2 * P) this.keepClear(myCycle(this.heardHz, S, P));
      this.lastCq = S;
      this.cqSlots.add(S);
      for (const k of this.cqSlots) if (k < S - 8 * P) this.cqSlots.delete(k);
    }
    const audioHz = s.txFreq;
    const id = datatx.start(
      { encoder: this.mode, dialHz: this.env.dialHz(), receiverId: this.rx, audioHz, slotMs: S, text, levelDb: this.settings.levelDb, source: this.env.source(), replace },
      (st) => this.txState(st),
    );
    if (id === null) {
      s.transmitting = false;
      this.note = 'Not connected to the server';
      s.haltTx();
    } else this.cur = { id, slotMs: S, text, audioHz, state: 'queued', sent: '', ...(replace !== undefined && rival ? { replacing: rival } : {}) };
    this.after();
  }

  /** My CQs in a row with nobody calling (since the last caller, or moving cycle). */
  private unanswered = 0;
  /** The cycle my overs are counted for (txFirst), and how many since moving to it. */
  private side: boolean | null = null;
  private sideOvers = 0;
  /** My last over's slot, and no slot before this one (a period's rest after moving cycle). */
  private lastOver = 0;
  private restUntil = 0;
  /** Each station's cycle, as last heard (base call). */
  private seen = new Map<string, cand.Seen>();

  /** Who was heard in which cycle (a period of mine heard only when I wasn't sending in it). */
  private see(decs: Decode[], periodMs: number): void {
    const P = PERIOD_MS[this.mode];
    const parity = (Math.round(periodMs / P) % 2) as 0 | 1;
    const me = [this.seq.myCall, this.seq.baseCall].filter(Boolean);
    for (const d of decs) {
      const w = words(d.message);
      const c = cqOf(w);
      const call = c ? c.call : w.length >= 2 && /\d/.test(w[1]!) && /^[A-Z0-9/]{3,}$/.test(w[1]!) ? w[1]! : '';
      if (!call || me.includes(call)) continue;
      this.seen.set(baseCallsign(call), { parity, ms: Date.now(), cq: !!c });
    }
    if (this.seen.size > 3000) for (const [k, v] of this.seen) if (Date.now() - v.ms > cand.FLIP_SEEN_MS) this.seen.delete(k);
  }

  /** Nothing going on (CQ, nobody calling, between QSOs), by `flip`: Tx moved to the other cycle (candidates.ts).
   *  Not with Tx even/1st frozen or Enable Tx off; never two overs back to back (a CQ on the air
   *  as it moves goes on; the first in the new cycle is the one after the period following it). */
  private maybeFlip(periodMs: number): void {
    const s = this.seq;
    const P = PERIOD_MS[this.mode];
    if (s.s.flip === 'off' || !s.auto || !s.s.autoSeq || s.s.txFirstFrozen !== undefined) return;
    if (inMyCycle(periodMs, P, s.txFirst)) return;
    if (s.ntx !== 6 || s.qsoProgress !== 0 || s.freshCq) return;
    if (this.side !== s.txFirst) return;
    const band = this.band();
    const mode = MODE_NAME[this.mode];
    const now = Date.now();
    const wait = s.s.huntAgainMin * 60_000;
    const worked = s.s.huntNeed === 'any' ? null : cand.workedOn(band);
    const priority = cand.priorityOf(s.s.huntPriority);
    const allWorked = cand.workedOn(band);
    const worth = (call: string) => {
      if (!this.mem.mayCall(band, call, wait) || this.workedHere(call) || cand.isIgnored(call) || never.isNever(call)) return 0;
      if (!cand.placeOk(call, s.s.huntCountries, s.s.huntContinents)) return 0;
      if (s.s.huntNeed !== 'any' && !cand.needPasses(cand.needOf(call, '', worked), s.s.huntNeed)) return 0;
      // (one new by the priority: worth twice)
      const fresh = cand.tierOf(cand.newsOf(call, '', allWorked), priority) < priority.length;
      return cand.worthOf(cand.evidence(call, band, mode, now)) * (fresh ? 2 : 1);
    };
    const mine = (s.txFirst ? 0 : 1) as 0 | 1;
    const listening = (1 - mine) as 0 | 1;
    const scores = s.s.flip === 'smart' ? { mine: cand.sideScore(this.seen, mine, now, worth), listening: cand.sideScore(this.seen, listening, now, worth) } : { mine: 0, listening: 0 };
    const why = cand.flipWhy({ flip: s.s.flip, after: s.s.flipAfter, stay: s.s.flipStay, overs: this.sideOvers, unanswered: this.unanswered, ...scores });
    if (!why) return;
    s.txFirst = !s.txFirst;
    this.run.flips += 1;
    this.side = s.txFirst;
    this.sideOvers = 0;
    this.unanswered = 0;
    this.cqMisses = 0;
    // (an over in hand, keyed or only asked for, goes in the cycle being left (never cut: the server may have keyed it,
    // its word not here yet), and the new cycle's first is a period after it: never two back to back, no slot lost)
    if (this.cur) this.cur.keep = true;
    const going = this.cur ? this.cur.slotMs : 0;
    this.restUntil = Math.max(this.lastOver, going) + 2 * P;
    const to = s.txFirst ? 'even' : 'odd';
    this.note =
      why === 'every'
        ? `Tx → ${to}: ${s.s.flipAfter} overs on the other, to hear its half`
        : why === 'quiet'
          ? `Tx → ${to}: ${s.s.flipAfter} CQs unanswered, trying the other half`
          : `Tx → ${to}: more worth calling there (${Math.round(scores.mine)} to ${Math.round(scores.listening)})`;
    this.prio = ++turnedTo;
  }

  /** The station the hunt called last (its base call): it gets `huntCalls`. */
  private chased = '';
  /** Stations I've moved my Tx for (once each). */
  private movedFor = new Set<string>();

  /** How many calls the station I'm working gets before my slot `S`: maxCalls; while it's still calling CQ (in the
   * last periods: free, listening, not hearing me yet), up to dxCalls if that's more, as for a DX station
   * (another continent, or far). */
  private callLimit(S: number): { n: number; extended: boolean } {
    const s = this.seq;
    // (the hunt's station dropped for another: its mark goes, so it gets the usual calls if it calls me later)
    if (this.chased && (!s.dxCall || baseCallsign(s.dxCall) !== this.chased)) this.chased = '';
    if (s.dxCall && this.chased === baseCallsign(s.dxCall)) return { n: s.s.huntCalls, extended: false };
    const base = s.s.maxCalls;
    if (!s.dxCall || base === 0) return { n: base, extended: false };
    const more = Math.max(base, s.s.dxCalls);
    if (this.isDx(s.dxCall, s.dxGrid)) return { n: more, extended: more > base };
    // (its latest message a CQ, in one of its last 2 periods before this slot of mine: the one just before may not
    // be decoded yet, as the slot is asked for 1.5 s ahead)
    const last = [...this.recent].reverse().find((r) => (r.w[0] === 'CQ' ? cqOf(r.w)?.call : r.w[1]) === s.dxCall);
    const cq = !!last && last.w[0] === 'CQ' && last.periodMs >= S - 3 * PERIOD_MS[this.mode];
    return cq ? { n: more, extended: more > base } : { n: base, extended: false };
  }

  /** How many times in a row (the last transmissions, back to back in my cycle) this message went out. */
  private repeats(text: string): number {
    const P2 = 2 * PERIOD_MS[this.mode];
    let n = 0;
    let at: number | null = null;
    for (let i = this.txLines.length - 1; i >= 0; i--) {
      const t = this.txLines[i]!;
      if (t.message.trim().toUpperCase() !== text.trim().toUpperCase()) break;
      if (at !== null && at - t.periodMs > P2) break;
      at = t.periodMs;
      n += 1;
    }
    return n;
  }

  /** My slot: the one now (if early enough to start part way) or the next of my parity, its start (ms). */
  private slotFrom(now: number): number {
    const P = PERIOD_MS[this.mode];
    const n = Math.floor(now / P);
    const parity = this.seq.txFirst ? 0 : 1;
    let slot = ((n % 2) + 2) % 2 === parity ? n : n + 1;
    if (slot === n && now - n * P > LATE_MS[this.mode]) slot = n + 2;
    return slot * P;
  }

  /** Another of the page's decoders in the way of my slot at S: one with a transmission overlapping it, or (turned
   * to more lately) one wanting an overlapping slot of its own. */
  private rivalFor(S: number, now: number): FtQso | null {
    const end = S + PERIOD_MS[this.mode];
    const over = (a: number, p: number) => a < end && S < a + p;
    for (const o of live.values()) {
      if (o === this) continue;
      const p = PERIOD_MS[o.mode];
      if (o.cur && over(o.cur.slotMs, p)) return o;
      if (!o.cur && o.prio > this.prio && o.seq.auto && over(o.slotFrom(now), p)) return o;
    }
    return null;
  }

  /** My queued transmission replaced by another decoder's (the server drops it): I try again for a later slot. */
  private yieldTo(o: FtQso): void {
    this.cur = null;
    this.seq.transmitting = false;
    this.note = `Holding: ${o.env.source()} took this slot`;
    this.changed();
  }

  private txState(st: DataTxState): void {
    const c = this.cur;
    if (!c || c.id !== st.id) return;
    // (a change to an FT2 over the server has just gone past: it goes on as it was)
    if (this.mode === 'ft2' && st.state === DataState.REFUSED && /^too late to change/.test(st.reason)) return;
    if (st.sent) c.sent = st.sent;
    // (taken by the server: the one it replaced lets go)
    if (c.replacing && (st.state === DataState.QUEUED || st.state === DataState.ARMED || st.state === DataState.ON_AIR)) {
      if (c.replacing.cur?.state === 'queued') c.replacing.yieldTo(this);
      c.replacing = undefined;
    }
    switch (st.state) {
      case DataState.QUEUED:
        c.state = 'queued';
        break;
      case DataState.ARMED:
        c.state = 'armed';
        break;
      case DataState.ON_AIR:
        // (the operator's CQ on the air: callers heard after this slot are answering it)
        // (the first of them for that press: the next goes out before the period after this one is decoded)
        if (this.seq.freshCq && /^CQ\b/.test(c.sent || c.text) && (this.cqSlot === null || this.cqSlot.press !== this.seq.cqPresses)) this.cqSlot = { ms: c.slotMs, press: this.seq.cqPresses };
        if (c.state !== 'on') {
          c.state = 'on';
          this.txPeriods.add(c.slotMs);
          if (this.txPeriods.size > 64) this.txPeriods.delete(Math.min(...this.txPeriods));
          cand.sentOver(this.band(), MODE_NAME[this.mode], c.slotMs);
          this.run.overs += 1;
          if (/^CQ\b/.test(c.sent || c.text)) this.run.cqs += 1;
          this.lastOver = Math.max(this.lastOver, c.slotMs);
          // (counted for the cycle it went in: one keyed as the run moved is the old cycle's)
          const first = Math.round(c.slotMs / PERIOD_MS[this.mode]) % 2 === 0;
          if (this.side !== first) {
            this.side = first;
            this.sideOvers = 0;
          }
          this.sideOvers += 1;
          this.txLines = [...this.txLines.slice(-199), { periodMs: c.slotMs, freq: c.audioHz, message: c.sent || c.text }];
          const to = words(c.sent || c.text);
          if (to[0] !== 'CQ' && to.length >= 2) this.mem.over(this.band(), baseCallsign(to[0]!), c.slotMs);
        }
        break;
      default: {
        // (over: done, cancelled, refused, failed)
        this.cur = null;
        this.seq.transmitting = false;
        for (const f of this.afterOvers.splice(0)) f();
        if (c.replacing && st.state === DataState.REFUSED && /already has a data transmission/.test(st.reason)) {
          // (the one it was to replace started first: it keeps the slot, this waits for a later one)
          this.note = `Holding: ${c.replacing.env.source()} has this slot`;
        } else if (st.state === DataState.REFUSED || st.state === DataState.FAILED) {
          this.note = `${st.state === DataState.REFUSED ? 'Refused' : 'Cut short'}: ${st.reason || 'no reason given'}`;
          this.seq.haltTx();
          this.seq.halted = false;
        }
      }
    }
    this.changed();
  }
}

/** A message's words, as sent (upper case, no brackets). */
/** A station's last message of a QSO with another ("OTHER CALL RR73", "... 73"): it's free next. */
function finishing(w: string[], me: string[]): { call: string; to: string; grid: string } | null {
  if (w.length !== 3 || !/^(RR73|73)$/.test(w[2]!) || me.includes(w[0]!) || w[0] === 'CQ') return null;
  const call = w[1]!;
  return /^[A-Z0-9/]{3,}$/.test(call) && /\d/.test(call) ? { call, to: '', grid: '' } : null;
}

function words(m: string): string[] {
  return m.trim().toUpperCase().replace(/[<>]/g, '').split(/\s+/);
}

/** A CQ's caller and where it's to ('' anyone; DX, a continent): `CQ CALL [GRID]`, `CQ DX|EU|.. CALL [GRID]`; null
 * when it isn't one (a CQ for an activity, POTA, a contest...). */
export function cqOf(w: string[]): { call: string; to: string; grid: string } | null {
  if (w[0] !== 'CQ') return null;
  let i = 1;
  let to = '';
  if (w.length >= 3 && /^(DX|EU|NA|SA|AS|AF|OC|AN)$/.test(w[1]!)) {
    to = w[1]!;
    i = 2;
  }
  const call = w[i];
  const grid = w[i + 1];
  const core = call ? call.split('/').reduce((x, y) => (y.length > x.length ? y : x), '') : '';
  if (!call || !/^[A-Z0-9]{0,3}\d[A-Z0-9]*[A-Z]$/.test(core) || !/^[A-Z0-9/]+$/.test(call)) return null;
  if (grid !== undefined && !/^[A-R]{2}\d\d$/.test(grid)) return null;
  if (w.length > i + 2) return null;
  return { call, to, grid: grid ?? '' };
}

/** "hhmmss" of a period's start. */
function hhmmss6(ms: number): string {
  return String(hhmmss(ms)).padStart(6, '0');
}

// ---------------------------------------------------------------------------------------------------- one per decoder

const live = new Map<number, FtQso>();

/** A station coming into hand: to the lookup window (if open). Replaced by the tests. */
let lookUp = (call: string): void => Q.clicked(call);
export function setLookUp(f: (call: string) => void): void {
  lookUp = f;
}
/** The operator's turns to a decoder, counted (FtQso.prio). */
let turnedTo = 0;

/** The QSO driver of receiver `rx`'s decoder (made on first use). */
export function of(rx: number, mode: FtMode, env: Env): FtQso {
  let q = live.get(rx);
  if (!q) {
    q = new FtQso(rx, mode, env);
    live.set(rx, q);
  } else q.setMode(mode);
  return q;
}

/** The decoder went: its QSO with it. */
export function drop(rx: number): void {
  live.get(rx)?.dispose();
  live.delete(rx);
}

export function existing(rx: number): FtQso | undefined {
  return live.get(rx);
}

/** Every receiver's QSO driver made so far. */
export function all(): [number, FtQso][] {
  return [...live];
}
