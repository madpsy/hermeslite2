// A receiver's packet decoder: its audio read by the packet receiver (packetpool.ts, WebAssembly in a worker); the frames
// heard, and those sent by its modem (this page's and the KISS programs'), in one list, and the stations heard. One of
// the page's packet decoders transmits (`PacketEnv.tx`): for the server (engine/packet.ts) that one keeps its modem as
// it stands, what it hears (which goes to the KISS programs), and whether the channel is in use: that, a frame waits
// for. The others say nothing to it. It's said to be in use whenever this decoder can't vouch that it's clear: nothing heard
// yet at this frequency, transmitting (the receiver is muted, or hears ourselves), no audio, or a mode packet can't
// be sent in.

import * as pool from './packetpool';
import type { HeardFrame, Parts } from './packetpool';
import * as link from '../packet';
import { PacketTxState as Tx } from '../packet';
import type { PacketTx } from '../../wire/gen/control_pb';
import { Decimate4, mono } from './decimate';
import { onPacketDial, PACKET_FX25, PACKET_IL2P, packetFm, packetMid, packetRate, type PacketOpts } from './packetopts';
import type { PacketSpec } from './spec';

export interface PacketLine {
  id: number;
  atMs: number;
  /** The receiver's dial, Hz. */
  freqHz: number;
  hex: string;
  /** Null: no header that makes sense, or not yet read. */
  parts: Parts | null;
  /** The monitor's line. */
  text: string;
  /** Heard: how. */
  how: string;
  /** Sent: how far it has got, why it wasn't, and the program that sent it ('': this page). */
  tx?: { state: 'queued' | 'on' | 'sent' | 'dropped'; reason: string; program: string };
}

export interface Station {
  call: string;
  count: number;
  lastMs: number;
  /** Heard itself, not only through a digipeater. */
  direct: boolean;
}

export interface PacketState {
  status: 'loading' | 'ready' | 'error';
  error?: string;
  lines: PacketLine[];
  /** The latest first. */
  stations: Station[];
  /** The receiver hears the channel in use. */
  busy: boolean;
  /** Why the channel is taken as in use though nothing is heard ('': it isn't). */
  held: '' | 'listening' | 'transmitting' | 'silent' | 'mode' | 'audio';
  /** Frames waiting to go. */
  waiting: number;
  onAir: boolean;
  /** A PSK modem's symbols: phase and size, two numbers a point. */
  points: Float32Array;
}

/** What it's on: the page's (decwin.ts). */
export interface PacketEnv {
  source: () => string;
  /** The receiver's sideband, or FM (the server's PacketModem.Emission); null: a mode packet isn't sent in. */
  emission: () => number | null;
  /** The radio transmits: whatever it is. */
  keyed: () => boolean;
  /** The audio as it comes from the server: its rate, and whether it's uncompressed; null: not known. */
  audio: () => { rate: number; pcm: boolean } | null;
  /** The station's callsign, as a frame has it. */
  call: () => string;
  /** This is the packet decoder that transmits. */
  tx: () => boolean;
  /** The drive for a dial, Hz, on a band the transmitter isn't set for (null: as it's set). */
  drive: (hz: number) => { drive4: number; driveDb: number } | null;
}
export const FM = 2;

export const MAX_LINES = 500;
export const MAX_STATIONS = 200;
/** A retune by more than this begins afresh, Hz. */
const SAME_HZ = 20;
/** The channel is taken as in use till this much has been listened to, ms. */
export const LISTEN_MS = 500;
/** No audio for this long: nothing is known of the channel. */
const SILENT_MS = 1000;
/** The server is told of the channel at least this often, ms (it takes three seconds' silence as in use). */
const TELL_MS = 950;
/** The modem is told as it changes, but no more often than this, ms (a dial being turned). */
const MODEM_MS = 250;
/** A frame of ours heard (on a receiver that hears our own signal) within this of its going out is ours, ms. */
const ECHO_MS = 30_000;

const NO_POINTS = new Float32Array(0);
let keys = 0;
let lineIds = 0;

/** What of the settings changes what's received. */
const rxKey = (o: PacketOpts) => [o.modem, o.hz, o.pairs, o.pairHz, o.emphasis, o.bitRecovery, o.fx25, o.il2p, o.il2pCrc, o.il2pKeep, o.dcd].join();

export class PacketInstance {
  private spec: PacketSpec;
  private readonly key = `packet${++keys}`;
  private dec = new Decimate4();
  private dial: number;
  private side: number | null;
  private gen = 0;
  private st: PacketState;
  private stopped = false;
  private subs = new Set<() => void>();
  private audio = new Set<(x: Float32Array, utcMs: number) => void>();
  private offs: (() => void)[] = [];
  /** Listened to since the last fresh start, ms of audio; the last audio; the receiver's own word on the channel. */
  private listened = 0;
  private audioAt = -Infinity;
  private dcd = false;
  /** What the server was told, and when. */
  private toldBusy: boolean | null = null;
  private toldAt = -Infinity;
  private toldModem = '';
  private modemAt = -Infinity;
  /** The server has our modem, or has been given it; chosen just now, and it's to be taken from another page's. */
  private told = false;
  private taking = false;
  /** The frames on their way (by the server's number): their lines; what they were, to know our own by. */
  private going = new Map<number, number>();
  private ours = new Map<string, number>();
  private onAir = new Set<number>();
  private stations = new Map<string, Station>();

  constructor(
    readonly rx: number,
    spec: PacketSpec,
    private readonly dialNow: () => number,
    private readonly env: PacketEnv,
    private readonly now: () => number = () => Date.now(),
  ) {
    this.spec = spec;
    this.dial = dialNow();
    this.side = env.emission();
    this.st = { status: 'loading', lines: [], stations: [], busy: false, held: 'listening', waiting: 0, onAir: false, points: NO_POINTS };
    pool.open(this.key, spec.opts, (m) => this.take(m));
    const poolChanged = () => {
      const s = pool.poolState();
      if (s.state === 'error') this.put({ status: 'error', error: s.error });
      else if (s.state === 'ready' && this.st.status === 'loading') {
        // (settings since it was opened)
        pool.set(this.key, this.spec.opts, this.gen);
        this.put({ status: 'ready' });
      }
    };
    this.offs.push(pool.onPoolState(poolChanged), link.listen(rx, (t) => this.sent(t)));
    this.offs.push(
      link.onLink(() => {
        this.forgotten();
        this.modemAt = -Infinity;
        if (link.linked()) return this.tell();
        // (what the server had of ours went with the connection)
        for (const seq of [...this.going.keys()]) this.over(seq, 'dropped', 'the radio, or the connection to the server, went');
        this.put({ waiting: 0, onAir: false });
      }),
    );
    // (forgotten by the server, or another page's till now: told again)
    this.offs.push(
      link.onHolder(() => {
        if (link.heldBy().receiverId !== rx) this.forgotten();
      }),
    );
    // (while no audio comes, too)
    const timer = setInterval(() => this.tell(), 1000);
    this.offs.push(() => clearInterval(timer));
    poolChanged();
    this.tell();
  }

  // ---- hearing ----

  feed(data: Float32Array, channels: number, utcMs: number, discontinuity: boolean): void {
    if (this.stopped) return;
    const d = this.dialNow();
    const e = this.env.emission();
    // (the other sideband is another place, too)
    if (Math.abs(d - this.dial) > SAME_HZ || e !== this.side) this.afresh();
    this.dial = d;
    this.side = e;
    if (discontinuity) this.dec.reset();
    const x = mono(data, channels);
    const at = Number.isFinite(utcMs) ? utcMs : this.now() - x.length / 48;
    const low = this.dec.process(x);
    this.audioAt = this.now();
    if (!this.problem()) pool.audio(this.key, this.gen, packetRate(this.spec.opts.modem) === 48000 ? x : low, at);
    this.listened += x.length / 48;
    for (const f of this.audio) f(low, at);
    this.tell();
  }

  private afresh(): void {
    this.gen++;
    this.listened = 0;
    this.dcd = false;
    if (this.st.points.length) this.put({ points: NO_POINTS });
  }

  /** Why this audio can't be read ('': it can): the G3RUH modems need the whole of it, 48 kHz and uncompressed. */
  problem(): string {
    const a = this.env.audio();
    const want = packetRate(this.spec.opts.modem);
    if (!a || want === 12000) return a && a.rate < want ? `the audio comes at ${a.rate / 1000} kHz: this modem needs ${want / 1000} kHz` : '';
    if (a.rate < want) return `the audio comes at ${a.rate / 1000} kHz: this modem needs ${want / 1000} kHz`;
    return a.pcm ? '' : 'the audio comes compressed: this modem needs it as it is';
  }

  take(m: pool.FromPacket): void {
    if (this.stopped || m.type === 'found' || m.gen !== this.gen) return;
    if (m.type === 'status') {
      this.dcd = m.busy;
      if (m.points.length || this.st.points.length) this.put({ points: m.points });
      this.tell();
      return;
    }
    const now = this.now();
    for (const [hex, at] of this.ours) if (now - at > ECHO_MS) this.ours.delete(hex);
    // (our own, heard by a receiver that isn't muted while we send: a digipeater's copy of it isn't the same frame)
    const frames = m.frames.filter((f) => !this.ours.has(f.hex));
    if (!frames.length) return;
    if (this.told) link.heard(this.rx, frames);
    for (const f of frames) this.station(f);
    this.add(frames.map((f) => ({ id: ++lineIds, atMs: f.utcMs, freqHz: this.dial, hex: f.hex, parts: f.parts, text: f.text, how: f.how })));
    this.put({ stations: [...this.stations.values()].sort((a, b) => b.lastMs - a.lastMs) });
  }

  private station(f: HeardFrame): void {
    if (!f.parts) return;
    // (the sender; and the digipeater it was heard from: the last to have repeated it)
    const by = f.parts.via.filter((v) => v.endsWith('*')).at(-1)?.slice(0, -1);
    const heard = (call: string, direct: boolean) => {
      const s = this.stations.get(call);
      this.stations.set(call, { call, count: (s?.count ?? 0) + 1, lastMs: Math.max(f.utcMs, s?.lastMs ?? 0), direct: direct || !!s?.direct });
    };
    heard(f.parts.from, !by);
    // (WIDE1 and its like: what was asked for, not who did it)
    if (by && !/^(WIDE|TRACE|RELAY|ECHO|GATE)\d?(-\d+)?$/.test(by)) heard(by, true);
    while (this.stations.size > MAX_STATIONS) this.stations.delete([...this.stations.values()].reduce((a, b) => (a.lastMs <= b.lastMs ? a : b)).call);
  }

  private add(l: PacketLine[]): void {
    this.put({ lines: [...this.st.lines, ...l].slice(-MAX_LINES) });
  }

  // ---- what the server is told ----

  private held(): PacketState['held'] {
    if (this.env.keyed() || this.onAir.size > 0) return 'transmitting';
    if (this.problem()) return 'audio';
    const e = this.env.emission();
    if (e === null || (packetFm(this.spec.opts.modem) && e !== FM)) return 'mode';
    if (this.now() - this.audioAt > SILENT_MS) return 'silent';
    return this.listened < LISTEN_MS || this.st.status !== 'ready' ? 'listening' : '';
  }

  private tell(): void {
    if (this.stopped) return;
    const now = this.now();
    // (muted while we transmit: nothing is learnt of the channel)
    if (this.env.keyed()) this.listened = 0;
    const held = this.held();
    if (held !== this.st.held || this.dcd !== this.st.busy) this.put({ held, busy: this.dcd });
    if (!link.linked()) return;
    if (!this.env.tx()) {
      if (this.told) link.modem(this.rx, null);
      this.forgotten();
      return;
    }
    // (another page's transmits: it does till that one lets go, or this one is chosen)
    if (link.elsewhere(link.heldBy()) !== null && !this.taking) return;
    if (now - this.modemAt >= MODEM_MS) {
      const m = this.modem();
      const s = JSON.stringify(m, (_, v: unknown) => (typeof v === 'bigint' ? String(v) : v));
      if (s !== this.toldModem) {
        this.toldModem = s;
        this.modemAt = now;
        link.modem(this.rx, m, this.taking);
        this.told = true;
        this.taking = false;
      }
    }
    const busy = held !== '' || this.dcd;
    if (busy !== this.toldBusy || now - this.toldAt >= TELL_MS) {
      this.toldBusy = busy;
      this.toldAt = now;
      link.busy(this.rx, busy);
    }
  }

  private forgotten(): void {
    this.toldModem = '';
    this.toldBusy = null;
    this.told = false;
  }

  /** Chosen to transmit, by a hand on the page: from another page's decoder too. */
  chosen(): void {
    this.taking = true;
    this.forgotten();
    this.modemAt = -Infinity;
    this.tell();
  }

  private modem(): link.Modem {
    const o = this.spec.opts;
    return {
      modem: o.modem,
      audioHz: packetMid(o),
      dialMhz: BigInt(Math.round(this.dialNow() * 1000)),
      emission: this.env.emission() ?? (packetFm(o.modem) ? FM : 0),
      levelDb: o.level,
      txdelayMs: o.txdelay,
      txtailMs: o.txtail,
      slottimeMs: o.slottime,
      persist: o.persist,
      fx25: PACKET_FX25.indexOf(o.fx25),
      il2p: PACKET_IL2P.indexOf(o.il2p),
      il2pCrc: o.il2pCrc,
      ardopMode: o.ardopMode,
      hiToneDb: o.hiTone,
      source: this.env.source(),
      ...this.env.drive(this.dialNow()),
    };
  }

  // ---- sending ----

  /** Text as a UI frame of ours, to go when the channel is clear: null, or why not. */
  async send(to: string, via: string, text: string): Promise<string | null> {
    const from = this.env.call();
    if (!from) return 'set your callsign first (Station)';
    if (!this.env.tx()) return 'another decoder transmits';
    const f = await pool.ui(this.key, from, to, via, text);
    if ('error' in f) return f.error;
    if (this.stopped) return 'the decoder was stopped';
    // (settings just changed are in force for it)
    this.modemAt = -Infinity;
    this.tell();
    return link.transmit(this.rx, f.hex) === null ? 'not connected to a radio' : null;
  }

  /** What waits is dropped, what's on the air stopped. */
  halt(): void {
    link.cancel(this.rx);
  }

  private sent(t: PacketTx): void {
    if (this.stopped) return;
    // (its first word has the frame in it: waiting, or refused at once)
    const refused = t.state === Tx.DROPPED && t.frame.length > 0;
    if ((t.state === Tx.QUEUED || refused) && !this.going.has(t.seq)) {
      const hex = link.toHex(t.frame);
      const id = ++lineIds;
      if (!refused) {
        this.going.set(t.seq, id);
        this.ours.set(hex, this.now());
      }
      this.add([{ id, atMs: Number(t.utcNs / 1_000_000n) || this.now(), freqHz: this.dial, hex, parts: null, text: '', how: '', tx: { state: refused ? 'dropped' : 'queued', reason: t.reason, program: t.program } }]);
      void pool.describe(this.key, hex).then((w) => {
        if (w && !this.stopped) this.change(id, { parts: w.parts, text: w.text });
      });
    } else if (t.state === Tx.ON_AIR) {
      this.onAir.add(t.seq);
      this.line(t.seq, { state: 'on', reason: '' }, Number(t.utcNs / 1_000_000n));
    } else if (t.state === Tx.SENT || t.state === Tx.DROPPED) this.over(t.seq, t.state === Tx.SENT ? 'sent' : 'dropped', t.reason);
    this.put({ waiting: t.waiting, onAir: this.onAir.size > 0 });
    this.tell();
  }

  private over(seq: number, state: 'sent' | 'dropped', reason: string): void {
    this.line(seq, { state, reason });
    this.going.delete(seq);
    if (this.onAir.delete(seq)) this.listened = 0;
  }

  /** A sent frame's line, as it is now (`atMs`: when it went out). */
  private line(seq: number, tx: { state: 'on' | 'sent' | 'dropped'; reason: string }, atMs = 0): void {
    const id = this.going.get(seq);
    const l = this.st.lines.find((x) => x.id === id);
    if (!l?.tx) return;
    this.ours.set(l.hex, this.now());
    this.change(l.id, { tx: { ...l.tx, ...tx }, ...(atMs ? { atMs } : {}) });
  }

  private change(id: number, ch: Partial<PacketLine>): void {
    this.put({ lines: this.st.lines.map((l) => (l.id === id ? { ...l, ...ch } : l)) });
  }

  // ---- the rest ----

  get opts(): PacketOpts {
    return this.spec.opts;
  }

  setSpec(spec: PacketSpec): void {
    const was = this.spec.opts;
    this.spec = spec;
    if (rxKey(was) !== rxKey(spec.opts)) this.afresh();
    if (packetRate(was.modem) !== packetRate(spec.opts.modem)) this.dec.reset();
    pool.set(this.key, spec.opts, this.gen);
    this.tell();
  }

  /** The list emptied (what's still on its way stays), and the stations. */
  clear(): void {
    this.stations.clear();
    const on = new Set(this.going.values());
    this.put({ lines: this.st.lines.filter((l) => on.has(l.id)), stations: [] });
  }

  stop(): void {
    if (this.stopped) return;
    // (what it had waiting is dropped)
    if (this.told) link.modem(this.rx, null);
    this.stopped = true;
    for (const f of this.offs) f();
    this.subs.clear();
    this.audio.clear();
    pool.close(this.key);
  }

  /** The audio at 12 kHz, for the waterfall. */
  onAudio(fn: (x: Float32Array, utcMs: number) => void): () => void {
    this.audio.add(fn);
    return () => this.audio.delete(fn);
  }

  subscribe = (fn: () => void): (() => void) => {
    this.subs.add(fn);
    return () => this.subs.delete(fn);
  };

  get = (): PacketState => this.st;

  private put(p: Partial<PacketState>): void {
    this.st = { ...this.st, ...p };
    for (const f of this.subs) f();
  }
}

/** Where a frame goes unless told: everyone, or APRS on its dial. */
export const defaultTo = (dialHz: number): string => (onPacketDial(dialHz)?.name.includes('APRS') ? 'APRS' : 'CQ');
