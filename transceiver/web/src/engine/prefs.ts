// The page's settings that are single values, kept in this browser: every one is here, with its storage key, its
// default, how a stored value is checked, and (for the tests) a value other than the default. prefs.test.ts
// round-trips every entry, so one added here is tested without anything else changing; persist.test.ts fails
// when a setting is kept anywhere else.
//
// (Settings that are larger structures keep their own module and tests: see persist.test.ts's list.)

import { FT_LISTS, isMode, type FtList } from './digi';
import { FST4_PERIODS, FST4W_PERIODS, type AnyMode, type Fst4Period, type Fst4wPeriod } from './decoders/spec';
import { cleanPacket, PACKET_DEFAULT, type PacketOpts } from './decoders/packetopts';
import { CLOCKS, type ClockShown } from './clock';
import { clampOffset } from './vfo';
import { cleanVox, VOX_DEFAULTS, voxKept, type VoxKept } from './vox';
import { cleanWin, type WinGeom } from './panes';
import { cleanOpts, METER_DEFAULTS, TX_SHOWS, type MeterOpts, type TxShow } from './smeter';
import type { View } from './transcribe/frames';
import type { MapLook } from './coverage';
import * as N from './notify';
import { cleanRaised, cleanWatchCfg, DEFAULT_WATCH, newWanted, type Raised, type WatchCfg } from './watch';
import { cleanKept, cleanSort, type Kept as UberKept, type Sort as UberSort } from './ubersdr';
import { cleanChoices as cleanKiwiChoices, cleanKept as cleanKiwiKept, type Choices as KiwiChoices, type Kept as KiwiKept } from './kiwi';
import { cleanKept as cleanHl2Kept, type Kept as Hl2Kept } from './hl2rx';
import { cleanKept as cleanUsbKept, type Kept as UsbKept } from './usbsdr';
import { cleanMemories as cleanJs8Memories, MEMORIES as JS8_MEMORIES, type Memory as Js8Memory } from './js8';
import { cleanMacroSets, defaultMacroSets, type MacroSet, type Profile as JttyProfile } from './jtty';
import { cleanCfg, DEFAULT_CFG, type NeededCfg } from './needed';
import { WORKED_MODES, type WorkedModes } from './worked';
import { THEME_IDS, type ThemeName } from './theme';
import { PALETTE_IDS, type PaletteName } from './palette';
import { cleanPanel, PAD } from './phone';
import { ANTENNAS, type AntennaId, type OpMode } from './openings';
import { cleanLayers, type LayerId } from './propmap';
import { cleanSaved, type Saved } from './logfilter';
import { cleanKept as cleanSgKept, KEPT_DEFAULT as SG_KEPT_DEFAULT, type Kept as SgKept } from './spectrogram';

/** Transcriptions: the language last chosen (a new one's), the model, and how they're shown and read out. */
interface SttKept {
  lang: string;
  model: 'base' | 'tiny';
  view: View;
  /** Settled lines drawn (0: all). */
  limit: number;
  timestamps: boolean;
  autoScroll: boolean;
  /** The text's size, px. */
  font: number;
  speak: boolean;
  /** The voice, by name ('': chosen for the language). */
  voice: string;
  rate: number;
  /** The receiver silenced while a line is read out. */
  duck: boolean;
  /** The operator's own transmissions written down too. */
  tx: boolean;
}

/** Where a new receiver listens, as last chosen in the new receiver window. */
export type AddRxKind = 'radio' | 'hl2' | 'ubersdr' | 'kiwi' | 'usb';

/** What packet's list shows: every frame, only those with text (I and UI), or only those from and to us. */
export type PacketList = 'all' | 'text' | 'me';
/** (every field away from its default, for the tests) */
const PACKET_SAMPLE: PacketOpts = { modem: 'bpsk300', hz: 2150, pairs: 2, pairHz: 50, emphasis: 'all', bitRecovery: true, fx25: 'both', il2p: 'only', il2pCrc: true, il2pKeep: true, dcd: 60, txdelay: 400, txtail: 20, slottime: 200, persist: 63, ardopMode: 4, hiTone: 3, level: -6 };

/** Where a QSO can be sent (engine/uploads.ts). */
const UPLOAD_SERVICES = ['qrz', 'clublog', 'eqsl', 'lotw', 'cloudlog', 'wavelog', 'hrdlog', 'n1mm', 'n3fjp', 'dxkeeper', 'adif'];

type Clean<T> = (v: unknown) => T | undefined;

interface Pref<T> {
  key: string;
  def: T;
  clean: Clean<T>;
  /** A valid value other than `def` (the tests). */
  sample: T;
}

const num =
  (lo: number, hi: number): Clean<number> =>
  (v) => {
    const n = typeof v === 'number' ? v : typeof v === 'string' && v.trim() !== '' ? Number(v) : NaN;
    return Number.isFinite(n) ? Math.max(lo, Math.min(hi, n)) : undefined;
  };
const bool: Clean<boolean> = (v) => (v === true || v === '1' || v === 1 ? true : v === false || v === '0' || v === 0 ? false : undefined);
const oneOf =
  <T extends string>(...vs: T[]): Clean<T> =>
  (v) =>
    vs.find((x) => x === v);
const str: Clean<string> = (v) => (typeof v === 'string' ? v : undefined);

const p = <T>(key: string, def: T, clean: Clean<T>, sample: T): Pref<T> => ({ key, def, clean, sample });

/** FT decodes kept in files on the server (engine/ftfiles.ts; the server reads it as it's kept here): ALL.TXT, the
 *  periods' audio, and how much of that at most, MB. */
export interface FtFilesKept {
  all: boolean;
  wav: 'off' | 'decodes' | 'all';
  mb: number;
}

export const PREFS = {
  // The page
  lineRate: p('hl2trx.lineRate', 10, num(1, 30), 25),
  volume: p('hl2trx.volume', 0.8, num(0, 1.5), 0.35),
  /** The volume unmuting brings back (engine/volume.ts). */
  volumeLoud: p('hl2trx.volumeLoud', 0.8, num(0.01, 1.5), 0.5),
  hear: p('hl2trx.hear', 'sel' as 'sel' | 'all', oneOf('sel', 'all'), 'all'),
  codec: p('hl2trx.codec', 'opus' as 'opus' | 'pcm48' | 'pcm24' | 'pcm12', oneOf('opus', 'pcm48', 'pcm24', 'pcm12'), 'pcm24'),
  wheel: p('hl2trx.wheel', 'zoom' as 'zoom' | 'tune', oneOf('zoom', 'tune'), 'tune'),
  // What the VFO's bar meter reads (a click on it steps on): S-units, dBFS at the ADC, or SNR
  rxFilterView: p('hl2trx.rxFilterView', 'wide' as 'wide' | 'band', oneOf('wide', 'band'), 'band'),
  // The bookmarks' markers over the spectrum: shown, and the groups left out ('': those in none); the panel's order
  bmShow: p('hl2trx.bmShow', true, bool, false),
  bmHidden: p('hl2trx.bmHidden', [] as string[], (v) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string').slice(0, 200) : undefined), ['Nets', '']),
  bmSort: p('hl2trx.bmSort', 'freq' as 'freq' | 'name' | 'recent', oneOf('freq', 'name', 'recent'), 'recent'),
  barMeter: p('hl2trx.barMeter', 's' as 's' | 'dbfs' | 'snr', oneOf('s', 'dbfs', 'snr'), 'snr'),
  // ...and while transmitting (its own, not the meter panel's): power, SWR, ALC, compression or the mic
  barTxMeter: p<TxShow>('hl2trx.barTxMeter', 'pwr', oneOf(...TX_SHOWS), 'alc'),
  // The top bar's clock: UTC, the server's time, the browser's, or two of them (a click on it steps on)
  clock: p<ClockShown>('hl2trx.clock', 'utc', oneOf(...CLOCKS), 'server+browser'),
  /** The page's colours (engine/theme.ts), and the waterfalls' (engine/palette.ts). */
  theme: p<ThemeName>('hl2trx.theme', 'default', oneOf(...THEME_IDS), 'amber'),
  palette: p<PaletteName>('hl2trx.palette', 'inferno', oneOf(...PALETTE_IDS), 'turbo'),
  meterStyle: p('hl2trx.meters', 'bar' as 'bar' | 'analog', oneOf('bar', 'analog'), 'analog'),
  // The meter panel's needle meter: peak hold, speed, face, what it reads on transmit, the VFO's bar kept
  smeter: p<MeterOpts>('hl2trx.smeter', METER_DEFAULTS, cleanOpts, { peak: false, speed: 'slow', face: 'lamp', tx: 'swr', vfoBar: false }),
  // The SWR sweep: the SWR that counts as usable, and more points a band
  swrMax: p('hl2trx.swrMax', 3, num(1.1, 10), 2.2),
  swrFine: p('hl2trx.swrFine', false, bool, true),
  catOn: p('hl2trx.cat', false, bool, true),
  xvtr: p('hl2trx.xvtr', '', str, '2m'),
  lastRadio: p('hl2trx.lastRadio', '', str, '00:1c:c0:a2:3f:15'),
  // UberSDR: the instance list's order and tab, and the receivers on instances (back after a reload)
  ubersdrSort: p<UberSort>('hl2trx.ubersdrSort', { key: 'dist', desc: false }, cleanSort, { key: 'snr', desc: true }),
  ubersdrPublicView: p('hl2trx.ubersdrPublicView', 'table' as 'table' | 'map', oneOf('table', 'map'), 'map'),
  ubersdrTab: p('hl2trx.ubersdrTab', 'saved' as 'saved' | 'local' | 'public' | 'add', oneOf('saved', 'local', 'public', 'add'), 'public'),
  ubersdrRxs: p<UberKept[]>('hl2trx.ubersdrRxs', [], cleanKept, [
    { instanceId: 2, url: '', label: 'Test', hz: 7074000, mode: 1, lowHz: 100, highHz: 2800, keep: false, opus: true, margin: 15 },
  ]),
  // KiwiSDR (Offload): the receivers on boxes, each with every setting (back after a reload)
  kiwiRxs: p<KiwiKept[]>('hl2trx.kiwiRxs', [], cleanKiwiKept, [{ boxId: 3, address: '', label: 'Shack', params: 'CICAoKcE', demod: 'box' }]),
  // ...and who last demodulated a new receiver on each box (saved ones by id, others by address): the box, or this server
  kiwiDemod: p<KiwiChoices>('hl2trx.kiwiDemod', {}, cleanKiwiChoices, { '#3': 'box', '@192.168.9.41:9073': 'box' }),
  // USB SDRs (on the server's own USB): the receivers on them, each with every setting (back after a reload)
  usbRxs: p<UsbKept[]>('hl2trx.usbRxs', [], cleanUsbKept, [{ key: 'airspyhf:3b52ab5dada12535', label: 'HF+', params: 'CICAoKcE' }]),
  // The new receiver window: the kind last chosen
  addRxKind: p<AddRxKind>('hl2trx.addRxKind', 'radio', oneOf('radio', 'hl2', 'ubersdr', 'kiwi', 'usb'), 'kiwi'),
  // Other HL2s: the receivers on them beside each radio taken (by MACs), each with every setting (back when that
  // radio is taken again)
  hl2Rxs: p<Hl2Kept[]>('hl2trx.hl2Rxs', [], cleanHl2Kept, [{ beside: '00:1c:c0:a2:3f:15', mac: '00:1c:c0:a2:3f:16', name: 'Garden', params: 'CICAoKcE' }]),
  /** A phone's panel under the spectrum (the pad, or one of the dock's). */
  phonePanel: p('hl2trx.phonePanel', PAD, cleanPanel, 'rxdsp'),
  /** ...the Digital view: the mode its list of bands is for, and what its FT8 list shows. */
  digiMode: p<AnyMode>('hl2trx.digiMode', 'ft8', (v) => (isMode(v) ? v : undefined), 'wspr'),
  /** FST4's and FST4W's periods, s, as last chosen (a new decoder's). */
  fst4Period: p<Fst4Period>('hl2trx.fst4Period', 60, (v) => FST4_PERIODS.find((x) => x === v), 120),
  fst4wPeriod: p<Fst4wPeriod>('hl2trx.fst4wPeriod', 120, (v) => FST4W_PERIODS.find((x) => x === v), 900),
  digiList: p<FtList>('hl2trx.digiList', 'all', oneOf(...FT_LISTS), 'cq'),
  /** ...the page of the pad's buttons it's swiped to (0 to 2). */
  padPage: p('hl2trx.padPage', 0, (v) => (v === 0 || v === 1 || v === 2 ? v : undefined), 1),
  /** ...and whether a panel there is tall (most of the page, for a long one). */
  phoneTall: p('hl2trx.phoneTall', false, bool, true),
  spotScope: p('hl2trx.spotScope', 'band' as 'band' | 'all', oneOf('band', 'all'), 'all'),
  recTx: p('hl2trx.recTx', true, bool, false),
  /** Recording on its own: started as the transmitter is keyed, stopped after `recIdleS` with nothing keyed. */
  recAuto: p('hl2trx.recAuto', false, bool, true),
  /** Of the recordings started on their own, only those a QSO was logged in are kept. */
  recQsoOnly: p('hl2trx.recQsoOnly', false, bool, true),
  recIdleS: p('hl2trx.recIdleS', 120, num(10, 3600), 300),
  /** The Spectrogram panel: its statistic, colours, the preview's band and height. */
  spectrogram: p<SgKept>('hl2trx.spectrogram', SG_KEPT_DEFAULT, cleanSgKept, { stat: 2, levels: [-130, -70], band: true, h: 420 }),
  /** The Voice scan panel's Scan: how long it stays on each station (s). */
  voiceScanDwell: p('hl2trx.voiceScanDwell', 8, (v) => { const n = num(5, 30)(v); return n === undefined ? undefined : Math.round(n); }, 15),
  // The QRZ.com lookup window's place (null: near the main window, the first time)
  // Its map (off: no internet for the map's tiles)
  qrzMap: p('hl2trx.qrzMap', true, bool, false),
  /** The maps: the night side shaded (the day/night terminator). */
  mapNight: p('hl2trx.mapNight', true, bool, false),
  // The openings window: its tab, the mode asked about ('': the receiver's), the power (W; 0: this radio's), the
  // antenna, and what's laid over its map
  openTab: p('hl2trx.openTab', 'path' as 'path' | 'reach' | 'beacons', oneOf('path', 'reach', 'beacons'), 'beacons'),
  openMode: p('hl2trx.openMode', '' as OpMode | '', oneOf('', 'ft8', 'cw', 'ssb'), 'cw'),
  openWatts: p('hl2trx.openWatts', 0, num(0, 5000), 400),
  openAntenna: p('hl2trx.openAntenna', 'wire10' as AntennaId, oneOf(...ANTENNAS.map((a) => a[0])), 'beam20'),
  openLayers: p<LayerId[]>('hl2trx.openLayers', [], cleanLayers, ['muf']),
  qrzWin: p('hl2trx.qrzWin', null as WinGeom | null, (v) => (v === null ? null : cleanWin(v)), { x: 100, y: 80, w: 560, h: 760 }),
  logEsm: p('hl2trx.logEsm', false, bool, true),
  /** The log entry filled in from what CW, RTTY and PSK read (engine/autofill.ts), and which side of a QSO we're on:
   *  calling CQ, or answering those who do (ESM's too). */
  logFill: p('hl2trx.logFill', false, bool, true),
  logSide: p('hl2trx.logSide', 'run' as 'run' | 'answer', oneOf('run', 'answer'), 'answer'),
  /** The log entry: a park's, summit's or area's name and locator into QTH and Grid as its reference is entered. */
  logRefFill: p('hl2trx.logRefFill', false, bool, true),
  dxpedAll: p('hl2trx.dxpedAll', false, bool, true),
  /** The log window: the entry and its QSOs, or the logbook's analytics. */
  logView: p('hl2trx.logView', 'entry' as 'entry' | 'stats', oneOf('entry', 'stats'), 'stats'),
  /** The analytics: the page shown, the period, the time step, what the activity's columns are split by. */
  statsTab: p('hl2trx.statsTab', 'summary', str, 'where'),
  /** The page a contest's logbook opens on. */
  statsTabContest: p('hl2trx.statsTabContest', 'contest', str, 'summary'),
  statsPeriod: p('hl2trx.statsPeriod', 'all', str, '30d'),
  statsStep: p('hl2trx.statsStep', 'auto', str, 'month'),
  statsSplit: p('hl2trx.statsSplit', 'group' as 'group' | 'band' | 'new' | 'none', oneOf('group', 'band', 'new', 'none'), 'band'),
  keyerLogDirect: p('hl2trx.keyerLogDirect', false, bool, true),
  /** The log list's filters kept by name (engine/logfilter.ts). */
  logFilters: p<Saved[]>('hl2trx.logFilters', [], cleanSaved, [{ name: 'Europe on 20 m', conds: [{ field: 'cont', op: 'is', value: 'EU' }, { field: 'band', op: 'is', value: '20m' }] }]),
  /** How many minutes apart two QSOs with one call, band and mode may be duplicates. */
  logDupeMin: p('hl2trx.logDupeMin', 5, (v) => (typeof v === 'number' && [1, 2, 5, 10, 30, 60].includes(v) ? v : undefined), 10),
  /** The analytics' What to confirm next: for one award ('' every one). */
  awardNext: p('hl2trx.awardNext', '', str, 'dxcc'),
  logUploadsOff: p(
    'hl2trx.logUploadsOff',
    [] as string[],
    (v) => (Array.isArray(v) ? v.filter((s): s is string => typeof s === 'string' && UPLOAD_SERVICES.includes(s)) : undefined),
    ['qrz'],
  ),
  logBook: p('hl2trx.logBook', null as number | null, (v) => (typeof v === 'number' && Number.isInteger(v) && v > 0 ? v : null), 3),
  logWin: p('hl2trx.logWin', null as WinGeom | null, (v) => (v === null ? null : cleanWin(v)), { x: 120, y: 60, w: 980, h: 780 }),
  // Transmit
  /** The microphone opened with the page, where it can transmit (on unless it was turned off). */
  micOn: p('hl2trx.micOn', true, bool, false),
  micCodec: p('hl2trx.micCodec', 'opus' as 'opus' | 'pcm', oneOf('opus', 'pcm'), 'pcm'),
  pttLock: p('hl2trx.pttLock', false, bool, true),
  pttLockS: p('hl2trx.pttLockS', 60, num(5, 3600), 120),
  splitUpKhz: p('hl2trx.splitUpKhz', 5, num(-1000, 1000), 2),
  sidetoneDb: p('hl2trx.sidetoneDb', -12, num(-60, 0), -20),
  /** CW: hear what's sent (the sidetone: the page's keying, the text sender's, the server's keyer's for the radio's
   * key jack and the E-Coder's paddle). */
  sidetoneOn: p('hl2trx.sidetoneOn', true, bool, false),
  monitorDb: p('hl2trx.monitorDb', -12, num(-60, 0), -30),
  monitorOn: p('hl2trx.monitorOn', false, bool, true),
  // PureSignal: on (measuring and correcting) unless turned off. (New keys: the old ones, off by default, held off.)
  psOn: p('hl2trx.ps', true, bool, false),
  psCorrect: p('hl2trx.psCorrect2', true, bool, false),
  psAuto: p('hl2trx.psAuto', true, bool, false),
  /** CW: text sent at the speed heard (the decoder's), not the set speed. */
  cwMatch: p('hl2trx.cwMatch', false, bool, true),
  /** CW: the lamp that says whose turn it is, from what the decoder reads. */
  cwTurn: p('hl2trx.cwTurn', true, bool, false),
  /** The FT QSO window: its place, what it shows (the QSOs as a table or a map, or the stations heard on a map), over
   * how many minutes, whether finished QSOs show, whether the calls are labelled on the map, and whose QSOs (everyone's
   * heard, or one's own: the one in hand, those logged earlier, or both). */
  ftRunWin: p('hl2trx.ftRunWin', null as WinGeom | null, (v) => (v === null ? null : cleanWin(v)), { x: 160, y: 100, w: 1040, h: 720 }),
  /** The Needed panel: what's looked for (engine/needed.ts). */
  needed: p<NeededCfg>('hl2trx.needed', DEFAULT_CFG, cleanCfg, { what: 'state', per: 'slot', until: 'confirmed', modes: ['CW'] }),
  ftFiles: p<FtFilesKept>(
    'hl2trx.ftFiles',
    { all: false, wav: 'off', mb: 1000 },
    (v) => {
      if (!v || typeof v !== 'object') return undefined;
      const o = v as Record<string, unknown>;
      return { all: o.all === true, wav: oneOf('off', 'decodes', 'all')(o.wav) ?? 'off', mb: num(50, 100_000)(o.mb) ?? 1000 };
    },
    { all: true, wav: 'decodes', mb: 5000 },
  ),
  ftQsoWin: p('hl2trx.ftQsoWin', null as WinGeom | null, (v) => (v === null ? null : cleanWin(v)), { x: 140, y: 90, w: 900, h: 640 }),
  ftQsoView: p('hl2trx.ftQsoView', 'table' as 'table' | 'map' | 'heard' | 'worked' | 'hearing', oneOf('table', 'map', 'heard', 'worked', 'hearing'), 'heard'),
  /** The Hearing map's band: the one I'm on ('now'), every band ('all'), or one ("20m"). */
  hearBand: p('hl2trx.hearBand', 'now', str, 'all'),
  hearColour: p('hl2trx.hearColour', 'snr' as 'snr' | 'age' | 'band', oneOf('snr', 'age', 'band'), 'age'),
  hearPaths: p('hl2trx.hearPaths', true, bool, false),
  hearSort: p('hl2trx.hearSort', 'new' as 'new' | 'snr' | 'km' | 'n', oneOf('new', 'snr', 'km', 'n'), 'km'),
  /** The Hearing board's panels shown (HearingMap.tsx PANELS), and the board itself. */
  hearPanels: p('hl2trx.hearPanels', 'summary,continents,countries,directions,distance,signals,bands,list', str, 'summary,list'),
  hearBoard: p('hl2trx.hearBoard', true, bool, false),
  /** The Worked map's board shown; and on a phone, any map's. */
  workedBoard: p('hl2trx.workedBoard', true, bool, false),
  phoneBoard: p('hl2trx.phoneBoard', false, bool, true),
  /** The Heard map's board shown. */
  heardBoard: p('hl2trx.heardBoard', true, bool, false),
  /** The Worked map: which of the logbook's QSOs count (worked.ts). */
  ftWorkedModes: p('hl2trx.ftWorkedModes', 'ft' as WorkedModes, oneOf(...WORKED_MODES), 'any'),
  /** The Worked map: only the stations calling CQ. */
  ftWorkedCq: p('hl2trx.ftWorkedCq', false, bool, true),
  /** The Worked and Hearing maps: their markers animated (rings pulsing, needed squares blinking, paths marching), or still. */
  ftMapAnim: p('hl2trx.ftMapAnim', true, bool, false),
  ftMapLook: p('hl2trx.ftMapLook', 'markers' as MapLook, oneOf('markers', 'squares', 'heat'), 'heat'),
  ftQsoSpan: p('hl2trx.ftQsoSpan', 5, num(1, 10080), 15),
  ftQsoDone: p('hl2trx.ftQsoDone', true, bool, false),
  ftQsoLabels: p('hl2trx.ftQsoLabels', false, bool, true),
  /** The server computer's own audio devices chosen: each receiver's (by its letter; none: it plays here), and the
   * microphone's ('': this browser's). */
  hostOut: p('hl2trx.hostOut', {} as Record<string, string>, (v) => (v && typeof v === 'object' && !Array.isArray(v) ? Object.fromEntries(Object.entries(v as Record<string, unknown>).filter(([k, x]) => /^[A-Z]$/.test(k) && typeof x === 'string' && x)) as Record<string, string> : undefined), { A: 'coreaudio:x' }),
  hostIn: p('hl2trx.hostIn', '', str, 'wasapi:y'),
  ftQsoWhose: p('hl2trx.ftQsoWhose', 'all' as 'all' | 'now' | 'before' | 'both', oneOf('all', 'now', 'before', 'both'), 'both'),
  /** The WSPR map window: its place, what it shows (the stations heard as a table or on a map), over how many minutes,
   * whether the calls are labelled. */
  wsprMapWin: p('hl2trx.wsprMapWin', null as WinGeom | null, (v) => (v === null ? null : cleanWin(v)), { x: 160, y: 100, w: 900, h: 640 }),
  wsprMapView: p('hl2trx.wsprMapView', 'heard' as 'table' | 'heard', oneOf('table', 'heard'), 'table'),
  wsprMapSpan: p('hl2trx.wsprMapSpan', 30, num(2, 1440), 120),
  wsprMapLabels: p('hl2trx.wsprMapLabels', false, bool, true),
  wsprMapFrom: p('hl2trx.wsprMapFrom', 'decoders' as 'decoders' | 'skimmer', oneOf('decoders', 'skimmer'), 'skimmer'),
  // The skimmer's map: its window, what it shows, over how long (minutes), and the bands and modes left out.
  /** The server computer's graphs: how far back, seconds. */
  hostSpan: p('hl2trx.hostSpan', 300, num(60, 86400), 3600),
  skimMapWin: p('hl2trx.skimMapWin', null as WinGeom | null, (v) => (v === null ? null : cleanWin(v)), { x: 180, y: 120, w: 900, h: 640 }),
  /** The Diversity panel's sections open while it's narrow (charts, slice, profile, advanced, log). */
  divOpen: p('hl2trx.divOpen', ['charts'] as string[], (v) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : undefined), ['slice', 'log']),
  /** The Diversity window's slice: all 48 kHz of it, or the passband and a little either side. */
  divSliceWide: p('hl2trx.divSliceWide', false, bool, true),
  skimMapView: p('hl2trx.skimMapView', 'map' as 'map' | 'table', oneOf('map', 'table'), 'table'),
  skimMapSpan: p('hl2trx.skimMapSpan', 60, num(5, 1440), 240),
  skimMapNot: p('hl2trx.skimMapNot', [] as string[], (v) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : undefined), ['20', 'wspr']),
  /** FT decodes' calls on the decoder window's waterfall, and on the main waterfall. */
  ftCallsWf: p('hl2trx.ftCallsWf', true, bool, false),
  ftCallsPan: p('hl2trx.ftCallsPan', true, bool, false),
  /** RTTY's level, dB from the drive (−30..0). */
  rttyLevel: p('hl2trx.rttyLevel', 0, num(-30, 0), -6),
  /** SSTV's level, dB from the drive (−30..0). */
  sstvLevel: p('hl2trx.sstvLevel', 0, num(-30, 0), -6),
  /** RTTY: keep transmitting (diddles) when what was typed has gone, until End. */
  /** RTTY, a QSO worked by itself: CQ again after each one. */
  rttyKeepOn: p('hl2trx.rttyKeepOn', true, bool, false),
  rttyHold: p('hl2trx.rttyHold', false, bool, true),
  pskLevel: p('hl2trx.pskLevel', -3, num(-30, 0), -9),
  pskHold: p('hl2trx.pskHold', false, bool, true),
  // JTTY's window (WSJT-X's settings, with its defaults): the level; the macro sets and the one in use; Enter Sends
  // Message; the Chat set's MyCall: prefix; the exchange profile (WSJT-X's special operating activity) and its
  // exchanges; the serial number; the text's size (Ctrl +/−/0)
  jttyLevel: p('hl2trx.jttyLevel', 0, num(-30, 0), -6),
  jttyMacroSets: p<MacroSet[]>('hl2trx.jttyMacroSets', defaultMacroSets(), (v) => (Array.isArray(v) ? cleanMacroSets(v) : undefined), [
    // (each built-in edited, and one of the operator's)
    ...defaultMacroSets().map((s) => ({ ...s, enter: s.enter === 'off' ? ('sp' as const) : ('off' as const), macros: s.macros.map((m, i) => (i ? m : { label: `${m.label}!`, text: `${m.text} !` })) })),
    { name: 'Mine', builtIn: '', enter: 'sp', macros: Array.from({ length: 16 }, (_, i) => ({ label: i ? '' : 'Hi', text: i ? '' : '%[HI %H%]' })) },
  ]),
  jttyMacroSet: p('hl2trx.jttyMacroSet', 'Run', str, 'Chat'),
  jttyEnterSends: p('hl2trx.jttyEnterSends', true, bool, false),
  jttyMyCallPrefix: p('hl2trx.jttyMyCallPrefix', true, bool, false),
  jttyProfile: p<JttyProfile>('hl2trx.jttyProfile', 'none', oneOf<JttyProfile>('none', 'fd', 'rtty'), 'rtty'),
  jttyFdExch: p('hl2trx.jttyFdExch', '', str, '1A EMA'),
  jttyRttyExch: p('hl2trx.jttyRttyExch', '', str, 'MA'),
  jttySerial: p('hl2trx.jttySerial', 1, num(1, 9999), 42),
  jttyZoom: p('hl2trx.jttyZoom', 0, num(-6, 20), 2),
  // JS8's window: the level, dB from the drive; what INFO? and STATUS? are answered with; the messages kept
  js8Level: p('hl2trx.js8Level', 0, num(-30, 0), -6),
  js8Info: p('hl2trx.js8Info', '', str, 'HL2 5W DIPOLE'),
  js8Status: p('hl2trx.js8Status', '', str, 'IN THE SHACK'),
  // Packet's window: its settings, for the next one; our SSID; where frames go ('': CQ, or APRS on its dial) and via
  // what; the list's filter
  packet: p<PacketOpts>('hl2trx.packet', PACKET_DEFAULT, (v) => (v && typeof v === 'object' && !Array.isArray(v) ? cleanPacket(v) : undefined), PACKET_SAMPLE),
  packetSsid: p('hl2trx.packetSsid', 0, num(0, 15), 7),
  packetTo: p('hl2trx.packetTo', '', str, 'BEACON'),
  packetVia: p('hl2trx.packetVia', '', str, 'WIDE1-1'),
  packetList: p<PacketList>('hl2trx.packetList', 'all', oneOf<PacketList>('all', 'text', 'me'), 'text'),
  js8Memories: p<Js8Memory[]>('hl2trx.js8Memories', JS8_MEMORIES, cleanJs8Memories, [{ label: 'Hi', text: 'HI {CALL}' }]),
  // (structures: the sample sets every field away from its default, so each one is tested)
  // (VOX's settings are kept, never that it's on: it's turned on by hand each time)
  vox: p<VoxKept>('hl2trx.vox', voxKept(VOX_DEFAULTS), (v) => (v && typeof v === 'object' ? voxKept(cleanVox(v)) : undefined), {
    thresholdDb: -40,
    hangMs: 1200,
    antiVox: false,
    antiVoxDb: -30,
    leadMs: 150,
  }),
  voiceKeyer: p<{ repeat: boolean; gapS: number }>(
    'hl2trx.voiceKeyer',
    { repeat: false, gapS: 10 },
    (v) => {
      const o = v as { repeat?: unknown; gapS?: unknown } | null;
      return o && typeof o === 'object' && typeof o.gapS === 'number' ? { repeat: o.repeat === true, gapS: Math.max(1, Math.min(120, o.gapS)) } : undefined;
    },
    { repeat: true, gapS: 25 },
  ),
  /** Which RADE the station sends and its receivers in RADE decode: V1 or V2 (they don't receive each other). */
  radeVersion: p('hl2trx.rade.version', 1 as 1 | 2, (v) => (v === 1 || v === 2 ? v : undefined), 2),
  /** RADE's sideband: auto (the version's rule, or the side a station gone to says it's on), or always USB or LSB. */
  radeSide: p('hl2trx.rade.side', 'auto' as 'auto' | 'usb' | 'lsb', oneOf('auto', 'usb', 'lsb'), 'lsb'),
  /** Each receiver in RADE decoding V1 and V2 at once (twice the work: off to begin with on a phone or tablet). */
  radeBoth: p('hl2trx.rade.both', !(typeof navigator !== 'undefined' && /Mobi|Android|iPad|iPhone/i.test(navigator.userAgent)), bool, false),
  /** RADE's speech with FreeDV's bandwidth extension (48 kHz; off: the decoder's own 16 kHz). */
  radeBwe: p('hl2trx.rade.bwe', true, bool, false),
  /** This station on FreeDV Reporter's list as on air while a receiver is in RADE (FreeDV's "hide" unticked). */
  radeShowUs: p('hl2trx.rade.showUs', true, bool, false),
  /** A receiver's squelch (SQL) when it goes into RADE: silence until the decoder finds a signal (as last left in RADE). */
  radeSql: p('hl2trx.rade.sql', true, bool, false),
  /** The RADE panel's on-air list: only stations in RADE, only those the radio reaches. */
  radeOnly: p('hl2trx.rade.onlyRade', true, bool, false),
  radeReach: p('hl2trx.rade.reachable', true, bool, false),
  /** ...only those on these bands ("40m"; none chosen: any). */
  radeBands: p<string[]>('hl2trx.rade.bands', [], (v) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string').slice(0, 40) : undefined), ['40m', '20m']),
  /** ...only those whose last transmission was in these modes ("RADEV1", "RADEV2"; none chosen: any). */
  radeModes: p<string[]>('hl2trx.rade.modes', [], (v) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string').slice(0, 10) : undefined), ['RADEV2']),
  /** ...and only those in these continents and countries (none chosen: anywhere). */
  radePlace: p<{ countries: string[]; continents: string[] }>(
    'hl2trx.rade.place',
    { countries: [], continents: [] },
    (v) => {
      const o = v as { countries?: unknown; continents?: unknown } | null;
      const strs = (x: unknown) => (Array.isArray(x) ? x.filter((y): y is string => typeof y === 'string').slice(0, 400) : null);
      const countries = strs(o?.countries);
      const continents = strs(o?.continents);
      return o && typeof o === 'object' && countries && continents ? { countries, continents } : undefined;
    },
    { countries: ['Japan'], continents: ['AS'] },
  ),
  /** What FreeDV Reporter's list shows beside this station. */
  radeMessage: p('hl2trx.rade.message', '', (v) => (typeof v === 'string' ? v.slice(0, 100) : undefined), 'Listening on an HL2'),
  stt: p<SttKept>(
    'hl2trx.stt',
    { lang: '', model: 'base', view: 'all', limit: 100, timestamps: false, autoScroll: true, font: 14, speak: false, voice: '', rate: 1, duck: true, tx: false },
    (v) => {
      const o = v as Partial<Record<keyof SttKept, unknown>> | null;
      if (!o || typeof o !== 'object' || typeof o.view !== 'string') return undefined;
      return {
        lang: typeof o.lang === 'string' && /^[a-z]{2,3}$/.test(o.lang) ? o.lang : '',
        model: o.model === 'tiny' ? 'tiny' : 'base',
        view: o.view === 'done' || o.view === 'live' ? o.view : 'all',
        limit: num(0, 5000)(o.limit) ?? 100,
        timestamps: o.timestamps === true,
        autoScroll: o.autoScroll !== false,
        font: num(8, 32)(o.font) ?? 14,
        speak: o.speak === true,
        voice: str(o.voice) ?? '',
        rate: num(0.5, 2)(o.rate) ?? 1,
        duck: o.duck !== false,
        tx: o.tx === true,
      };
    },
    { lang: 'de', model: 'tiny', view: 'live', limit: 20, timestamps: true, autoScroll: false, font: 20, speak: true, voice: 'Daniel', rate: 1.3, duck: false, tx: true },
  ),
  /** Notifications: the master switch, quiet hours, where toasts go and for how long, sound, each category's
   *  delivery (engine/notify.ts). */
  notify: p<N.Settings>('hl2trx.notify', N.DEFAULT_SETTINGS, N.cleanSettings, { on: false, quiet: { on: true, from: '23:00', to: '06:30' }, position: 'top-left', phone: 'bottom', durationS: 10, sound: false, cats: { test: { delivery: 'system', sound: false } } }),
  /** What notifications watch for: the wanted list, the watchlist, whether spots count (engine/watch.ts). */
  watch: p<WatchCfg>('hl2trx.watch', DEFAULT_WATCH, cleanWatchCfg, { wanted: [{ ...newWanted('w1'), entities: ['Fiji', 'Bouvet'], bands: ['20m'], heardMe: 'strict', note: 'n' }], wantedSpots: true, words: ['G4ABC', 'VK9*', 'JO01'], wordSpots: false }),
  /** The notifications raised once only (ui/watchctl.ts: a DXpedition's last day) and when. */
  watchRaised: p<Raised>('hl2trx.watchRaised', {}, cleanRaised, { 'dxped|last:5R8IC:20807': 1_797_760_800_000 }),
  xit: p<{ on: boolean; hz: number }>(
    'hl2trx.xit',
    { on: false, hz: 0 },
    (v) => {
      const o = v as { on?: unknown; hz?: unknown } | null;
      return o && typeof o === 'object' && typeof o.hz === 'number' ? { on: o.on === true, hz: clampOffset(o.hz) } : undefined;
    },
    { on: true, hz: 150 },
  ),
} satisfies Record<string, Pref<unknown>>;

export type PrefName = keyof typeof PREFS;
type ValueOf<N extends PrefName> = (typeof PREFS)[N]['def'];

interface Store {
  getItem(k: string): string | null;
  setItem(k: string, v: string): void;
}
const ls = (): Store | null => (typeof localStorage === 'undefined' ? null : localStorage);

/** A setting as kept (its default when missing or not valid). Values kept before this module (plain strings,
 * "1"/"0") read the same. */
export function get<N extends PrefName>(n: N, st: Store | null = ls()): ValueOf<N> {
  const pref = PREFS[n] as Pref<ValueOf<N>>;
  const raw = st?.getItem(pref.key);
  if (raw === null || raw === undefined) return pref.def;
  let v: unknown;
  try {
    v = JSON.parse(raw);
  } catch {
    // (not JSON: a plain string, as kept before this module, unless it's the start of something broken)
    return /^[[{"]/.test(raw.trim()) ? pref.def : (pref.clean(raw) ?? pref.def);
  }
  return pref.clean(v) ?? pref.def;
}

export function put<N extends PrefName>(n: N, v: ValueOf<N>, st: Store | null = ls()): void {
  try {
    st?.setItem(PREFS[n].key, JSON.stringify(v));
  } catch {
    /* (storage blocked: kept for the page) */
  }
}
