// What a control can do: one catalogue for keyboard shortcuts, MIDI, the HID knobs, the E-Coder, the RC-28 and the
// TM-2. Each entry is data (its id, label, category, and the forms it takes); ui/ctltargets.ts carries each one out
// (a handler per id; ctltargets.test.ts fails while one has none). A binding is an entry and a mapping: how the
// control drives it, by its kind:
//   a knob (relative: encoders, jog wheels, the E-Coder's knobs) adjusts: a value by its step a detent (coarse, or
//     fine while a fine switch is held), tuning by Hz or the receiver's step, a list one entry a detent;
//   a fader (absolute: sliders, pots, crossfaders, 14-bit controls, pitch bend) sets a value across a range
//     (min/max, linear or log), with soft takeover: it does nothing until it crosses the value;
//   a button presses once, toggles, holds while down, steps by N, sets a fixed value, or cycles a list.
// A new entry: one line here and its handler there. Pure: nothing here knows the page.

export type Kind = 'knob' | 'fader' | 'button';

export const CATEGORIES = [
  'Tuning',
  'Receive',
  'Audio & mix',
  'Transmit',
  'CW & voice keyer',
  'Display',
  'Digital',
  'Logging & spots',
  'Station',
  'Memories & band stacks',
  'Windows & panels',
  'Controllers',
] as const;
export type Category = (typeof CATEGORIES)[number];

/** A continuous value. */
export interface Param {
  min: number;
  max: number;
  /** A detent's change (coarse), and the fine one (default a fifth). 0: the handler's own (the receiver's step). */
  step: number;
  fine?: number;
  unit: string;
  /** Decimals shown. */
  dp?: number;
  /** Shown as this times the value (0..1 as %). */
  scale?: number;
  /** Discrete values in place of a range (the tuning steps): a detent or a step of 1 is the next one. */
  list?: number[];
  /** A fader's usual curve. */
  log?: boolean;
}

export interface Choice {
  v: string;
  label: string;
}

export interface Fn {
  id: string;
  label: string;
  cat: Category;
  param?: Param;
  /** On or off: toggled, held on, set on or off. */
  toggle?: true;
  /** Done once. */
  press?: true;
  /** One of several: set to one, cycled, a knob stepping through them. 'dynamic': the page's (bands, memories). */
  choices?: Choice[] | 'dynamic';
  /** Held only (PTT): down on, up off; or toggled. */
  momentary?: true;
  /** Only a fader (the shuttle: its place is a speed). */
  faderOnly?: true;
  /** It transmits, or can (signed-in pages only; the transmitter's own guards apply). */
  tx?: true;
  /** It acts on a receiver: the selected one, or a deck's (A, B, ...). */
  rx?: true;
  /** More words to find it by. */
  words?: string;
}

const MODES: Choice[] = ['LSB', 'USB', 'CWL', 'CWU', 'AM', 'SAM', 'FM', 'RADE', 'IQ'].map((m) => ({ v: m, label: m }));
const AGCS: Choice[] = [
  { v: 'off', label: 'Off' },
  { v: 'fast', label: 'Fast' },
  { v: 'medium', label: 'Medium' },
  { v: 'slow', label: 'Slow' },
];
export const TUNING_STEPS = [1, 10, 50, 100, 500, 1000, 2500, 5000, 9000, 10000, 12500, 25000];
/** The bands a 'band' entry offers before the page's plan is known (the page's own plan replaces them). */
export const LAYERS = 4;
export const DECODERS: Choice[] = ['FT8', 'FT4', 'FT2', 'FST4', 'WSPR', 'FST4W', 'CW', 'RTTY', 'PSK', 'JTTY', 'JS8', 'SSTV', 'Packet'].map((m) => ({ v: m.toLowerCase(), label: m === 'PSK' ? 'PSK31' : m }));
export const CW_MEMORIES = 8;
export const VOICE_SLOTS = 6;

const P = (min: number, max: number, step: number, unit: string, o: Partial<Param> = {}): Param => ({ min, max, step, unit, ...o });

/** The catalogue, in its categories' order. The ids of the keyboard's actions (engine/keys.ts) are entries too. */
export const FUNCTIONS: Fn[] = [
  // Tuning
  { id: 'tune.vfo', label: 'Tune (the VFO)', cat: 'Tuning', param: P(0, 38.4e6, 0, 'Hz', { fine: 1 }), rx: true, words: 'dial frequency jog wheel knob' },
  { id: 'tune.shuttle', label: 'Shuttle (tunes on, faster further from the middle)', cat: 'Tuning', faderOnly: true, rx: true },
  { id: 'tune.up', label: 'Tune up a step', cat: 'Tuning', press: true, rx: true },
  { id: 'tune.down', label: 'Tune down a step', cat: 'Tuning', press: true, rx: true },
  { id: 'tune.up10', label: 'Tune up ten steps', cat: 'Tuning', press: true, rx: true },
  { id: 'tune.down10', label: 'Tune down ten steps', cat: 'Tuning', press: true, rx: true },
  { id: 'tune.step', label: 'Tuning step size', cat: 'Tuning', param: P(1, 25000, 1, 'Hz', { list: TUNING_STEPS }), rx: true },
  { id: 'step.up', label: 'Larger tuning step', cat: 'Tuning', press: true, rx: true },
  { id: 'step.down', label: 'Smaller tuning step', cat: 'Tuning', press: true, rx: true },
  { id: 'band', label: 'Band', cat: 'Tuning', choices: 'dynamic', rx: true, words: 'band stack register' },
  { id: 'band.up', label: 'Next band up', cat: 'Tuning', press: true },
  { id: 'band.down', label: 'Next band down', cat: 'Tuning', press: true },
  { id: 'bm.add', label: 'Bookmark the receiver as it is', cat: 'Tuning', press: true, words: 'memory favourite' },
  { id: 'bm.next', label: 'Next bookmark up', cat: 'Tuning', press: true, words: 'memory' },
  { id: 'bm.prev', label: 'Next bookmark down', cat: 'Tuning', press: true, words: 'memory' },
  { id: 'bm.open', label: 'All the bookmarks (the table)', cat: 'Tuning', press: true, words: 'memory manage' },
  { id: 'rx.rit', label: 'RIT offset (turns RIT on)', cat: 'Tuning', param: P(-9990, 9990, 10, 'Hz', { fine: 1 }), rx: true, words: 'clarifier' },
  { id: 'rit.toggle', label: 'RIT on/off', cat: 'Tuning', toggle: true, rx: true },
  { id: 'rit.clear', label: 'Clear RIT', cat: 'Tuning', press: true, rx: true },
  { id: 'tx.xit', label: 'XIT offset', cat: 'Tuning', param: P(-9990, 9990, 10, 'Hz', { fine: 1 }) },
  { id: 'xit.toggle', label: 'XIT on/off', cat: 'Tuning', toggle: true },
  { id: 'xit.clear', label: 'Clear XIT', cat: 'Tuning', press: true },
  { id: 'rx.lock', label: "Lock the receiver's dial", cat: 'Tuning', toggle: true, rx: true, words: 'tune lock' },
  { id: 'cw.zero', label: 'Zero beat: tune onto the CW signal', cat: 'Tuning', press: true, rx: true },
  { id: 'split', label: 'Split on/off', cat: 'Tuning', toggle: true },
  { id: 'tx.pin', label: 'Lock TX to the receiver on/off', cat: 'Tuning', toggle: true, rx: true, words: 'transmit lock pin split' },
  { id: 'tx.splitup', label: 'Split offset (up)', cat: 'Tuning', param: P(-20, 20, 1, 'kHz', { fine: 0.5, dp: 1 }) },
  { id: 'vfo.new', label: 'Make VFO B', cat: 'Tuning', press: true },
  { id: 'vfo.swap', label: 'Swap A and B', cat: 'Tuning', press: true },
  { id: 'vfo.copy', label: 'Copy the selected VFO to the other', cat: 'Tuning', press: true },
  { id: 'vfo.track', label: 'B follows A (dual watch) on/off', cat: 'Tuning', toggle: true },
  // Receive
  ...[1, 2, 3, 4, 5, 6, 7, 8, 9].map((n): Fn => ({ id: `rx.${n}`, label: `Select receiver ${String.fromCharCode(64 + n)}`, cat: 'Receive', press: true })),
  { id: 'rx.select', label: 'Selected receiver', cat: 'Receive', choices: 'dynamic', words: 'vfo a b' },
  { id: 'rx.mode', label: 'Mode', cat: 'Receive', choices: MODES, rx: true, words: 'usb lsb cw am fm' },
  { id: 'mode.next', label: 'Next mode', cat: 'Receive', press: true, rx: true },
  { id: 'mode.prev', label: 'Previous mode', cat: 'Receive', press: true, rx: true },
  { id: 'rx.width', label: 'Filter width', cat: 'Receive', param: P(50, 40000, 1, 'Hz'), rx: true, words: 'bandwidth passband' },
  { id: 'filter.wider', label: 'Wider filter', cat: 'Receive', press: true, rx: true },
  { id: 'filter.narrower', label: 'Narrower filter', cat: 'Receive', press: true, rx: true },
  { id: 'rx.shift', label: 'Filter shift', cat: 'Receive', param: P(-3000, 3000, 50, 'Hz', { fine: 10 }), rx: true, words: 'passband tuning pbt if shift' },
  { id: 'rx.low', label: "Filter's low edge", cat: 'Receive', param: P(-20000, 20000, 50, 'Hz', { fine: 10 }), rx: true },
  { id: 'rx.high', label: "Filter's high edge", cat: 'Receive', param: P(-20000, 20000, 50, 'Hz', { fine: 10 }), rx: true },
  { id: 'rx.agc', label: 'AGC speed', cat: 'Receive', choices: AGCS, rx: true },
  { id: 'agc.next', label: 'Next AGC speed', cat: 'Receive', press: true, rx: true },
  { id: 'rx.rfgain', label: 'RF gain (manual)', cat: 'Receive', param: P(-12, 48, 1, 'dB') },
  { id: 'rx.gainauto', label: 'RF gain automatic (AGC) on/off', cat: 'Receive', toggle: true },
  { id: 'rx.squelch', label: 'Squelch threshold', cat: 'Receive', param: P(-10, 60, 1, 'dB'), rx: true },
  { id: 'sql', label: 'Squelch on/off', cat: 'Receive', toggle: true, rx: true },
  { id: 'nr', label: 'Noise reduction on/off', cat: 'Receive', toggle: true, rx: true },
  { id: 'rx.nrlevel', label: 'Noise reduction strength', cat: 'Receive', param: P(0, 1, 0.05, '%', { scale: 100, fine: 0.01 }), rx: true },
  { id: 'nb', label: 'Noise blanker: off, NB, NB2', cat: 'Receive', choices: [{ v: 'off', label: 'Off' }, { v: 'nb', label: 'NB' }, { v: 'nb2', label: 'NB2' }], rx: true },
  { id: 'rx.nblevel', label: 'Noise blanker level', cat: 'Receive', param: P(0, 100, 5, '', { fine: 1 }), rx: true },
  { id: 'anf', label: 'Automatic notch on/off', cat: 'Receive', toggle: true, rx: true },
  { id: 'notch.carrier', label: 'Notch the strongest carrier', cat: 'Receive', press: true, rx: true },
  { id: 'notch.clear', label: 'Clear the manual notches', cat: 'Receive', press: true, rx: true },
  { id: 'rx.cwpitch', label: 'CW pitch', cat: 'Receive', param: P(200, 1200, 10, 'Hz', { fine: 1 }), rx: true },
  { id: 'rx.apf', label: 'CW peak filter on/off', cat: 'Receive', toggle: true, rx: true, words: 'apf' },
  { id: 'rx.apfwidth', label: 'CW peak filter width', cat: 'Receive', param: P(10, 1000, 10, 'Hz'), rx: true },
  { id: 'rx.binaural', label: 'Binaural on/off', cat: 'Receive', toggle: true, rx: true },
  // Audio & mix
  { id: 'audio.volume', label: 'Volume', cat: 'Audio & mix', param: P(0, 1, 0.02, '%', { scale: 100, fine: 0.005 }), words: 'master af' },
  { id: 'rx.level', label: "The receiver's level (AF gain)", cat: 'Audio & mix', param: P(0, 1.5, 0.05, '%', { scale: 100, fine: 0.01 }), rx: true },
  { id: 'rx.pan', label: "The receiver's pan", cat: 'Audio & mix', param: P(-1, 1, 0.05, '', { dp: 2, fine: 0.01 }), rx: true, words: 'balance left right' },
  { id: 'mute', label: 'Mute the receiver', cat: 'Audio & mix', toggle: true, rx: true },
  { id: 'rx.solo', label: 'Solo the receiver', cat: 'Audio & mix', toggle: true, rx: true },
  { id: 'mix.ab', label: 'A ↔ B balance (crossfader)', cat: 'Audio & mix', param: P(-1, 1, 0.05, '', { dp: 2 }), words: 'crossfade receivers' },
  { id: 'stereo', label: 'A left, B right (stereo) on/off', cat: 'Audio & mix', toggle: true },
  { id: 'audio.hear', label: 'Hear the selected receiver or all', cat: 'Audio & mix', choices: [{ v: 'sel', label: 'Selected' }, { v: 'all', label: 'All' }] },
  { id: 'rec.toggle', label: 'Recording on/off', cat: 'Audio & mix', toggle: true, words: 'record' },
  // Transmit
  { id: 'tx.ptt', label: 'PTT (held; CW: the key) or MOX (toggled)', cat: 'Transmit', momentary: true, tx: true, words: 'push to talk mox transmit' },
  { id: 'tx.tune', label: 'Tune carrier', cat: 'Transmit', toggle: true, tx: true },
  { id: 'tx.atu', label: 'Antenna tuner: tune', cat: 'Transmit', press: true, tx: true, words: 'atu' },
  { id: 'tx.tone', label: 'Test tone', cat: 'Transmit', toggle: true, tx: true, words: 'two-tone' },
  { id: 'tx.stop', label: 'Stop transmitting (everything that keys)', cat: 'Transmit', press: true, words: 'panic' },
  { id: 'tx.vox', label: 'VOX on/off', cat: 'Transmit', toggle: true, tx: true },
  { id: 'tx.voxthr', label: 'VOX threshold', cat: 'Transmit', param: P(-70, 0, 1, 'dBFS') },
  { id: 'tx.mic', label: 'Microphone on/off', cat: 'Transmit', toggle: true },
  { id: 'tx.lock', label: 'PTT lock (a tap latches) on/off', cat: 'Transmit', toggle: true },
  { id: 'tx.drive', label: 'Drive level', cat: 'Transmit', param: P(-40, 0, 0.5, 'dB', { fine: 0.1, dp: 1 }), words: 'power' },
  { id: 'tx.tunelevel', label: 'Tune carrier level', cat: 'Transmit', param: P(-30, 0, 0.5, 'dB', { dp: 1 }) },
  { id: 'tx.micgain', label: 'Mic gain', cat: 'Transmit', param: P(-20, 40, 0.5, 'dB', { dp: 1 }) },
  { id: 'tx.comp', label: 'Compressor on/off', cat: 'Transmit', toggle: true, words: 'processor' },
  { id: 'tx.compthr', label: 'Compressor threshold', cat: 'Transmit', param: P(-50, 0, 0.5, 'dBFS', { dp: 1 }), words: 'processor' },
  { id: 'tx.monitor', label: 'Monitor on/off', cat: 'Transmit', toggle: true },
  { id: 'tx.monlevel', label: 'Monitor level', cat: 'Transmit', param: P(-60, 0, 1, 'dB') },
  { id: 'tx.data', label: 'Data profile (flat chain) on/off', cat: 'Transmit', toggle: true },
  { id: 'tx.ps', label: 'PureSignal on/off', cat: 'Transmit', toggle: true, words: 'predistortion' },
  { id: 'tx.rehearse', label: 'Rehearse (off air) on/off', cat: 'Transmit', toggle: true },
  // CW & voice keyer
  { id: 'cw.wpm', label: 'CW speed', cat: 'CW & voice keyer', param: P(5, 60, 1, 'WPM') },
  { id: 'tx.sidetone', label: 'Sidetone level', cat: 'CW & voice keyer', param: P(-60, 0, 1, 'dB') },
  ...Array.from({ length: CW_MEMORIES }, (_, i): Fn => ({ id: `cw.mem.${i + 1}`, label: `Send CW memory ${i + 1}`, cat: 'CW & voice keyer', press: true, tx: true })),
  { id: 'cw.stop', label: 'Stop sending CW', cat: 'CW & voice keyer', press: true },
  ...Array.from({ length: VOICE_SLOTS }, (_, i): Fn => ({ id: `vk.play.${i + 1}`, label: `Play voice message ${i + 1}`, cat: 'CW & voice keyer', press: true, tx: true })),
  { id: 'vk.stop', label: 'Stop the voice keyer', cat: 'CW & voice keyer', press: true },
  // Display
  { id: 'view.zoom', label: 'Zoom (the focused pane)', cat: 'Display', param: P(1e3, 38.4e6, 0.25, 'Hz', { log: true }), words: 'span' },
  { id: 'view.pan', label: 'Pan (the focused pane)', cat: 'Display', param: P(0, 38.4e6, 0, 'Hz'), words: 'scroll centre' },
  { id: 'view.centre', label: 'Centre the pane on the receiver', cat: 'Display', press: true, rx: true },
  { id: 'view.show', label: 'Spectrum, waterfall or both', cat: 'Display', choices: [{ v: 'both', label: 'Both' }, { v: 'spectrum', label: 'Spectrum' }, { v: 'waterfall', label: 'Waterfall' }] },
  { id: 'view.wf', label: 'Waterfall 2D, 3D or both', cat: 'Display', choices: [{ v: '2d', label: '2D' }, { v: '3d', label: '3D' }, { v: '2d3d', label: '2D+3D' }] },
  { id: 'view.peak', label: 'Peak hold', cat: 'Display', choices: [{ v: 'off', label: 'Off' }, { v: 'hold', label: 'Hold' }, { v: 'decay', label: 'Decay' }] },
  { id: 'view.times', label: 'Time marks on the waterfall', cat: 'Display', toggle: true },
  { id: 'view.smooth', label: 'Smooth waterfall and spectrum', cat: 'Display', toggle: true },
  { id: 'meter.style', label: 'Meters as needles (or bars)', cat: 'Display', toggle: true },
  { id: 'view.wheel', label: 'The mouse wheel tunes (or zooms)', cat: 'Display', toggle: true },
  // Digital
  ...DECODERS.map((d): Fn => ({ id: `dec.${d.v}`, label: `Decode ${d.label} (or show its window)`, cat: 'Digital', press: true, rx: true })),
  { id: 'dec.show', label: "The decoder's window", cat: 'Digital', press: true, rx: true },
  { id: 'dec.stop', label: 'Stop the decoder', cat: 'Digital', press: true, rx: true },
  { id: 'ft.enable', label: 'FT8, FT4, FT2, FST4: Enable Tx on/off', cat: 'Digital', toggle: true, tx: true, rx: true },
  { id: 'ft.run', label: 'FT8, FT4, FT2, FST4: start the run', cat: 'Digital', press: true, tx: true, rx: true },
  { id: 'ft.stop', label: 'FT8, FT4, FT2, FST4: stop the run (the over finishes)', cat: 'Digital', press: true, rx: true },
  { id: 'ft.halt', label: 'FT8, FT4, FT2, FST4: halt Tx now', cat: 'Digital', press: true, rx: true },
  // Logging & spots
  { id: 'log.open', label: 'The logbook', cat: 'Logging & spots', press: true },
  { id: 'spot.next', label: 'Tune to the next spot up', cat: 'Logging & spots', press: true, rx: true },
  { id: 'spot.prev', label: 'Tune to the next spot down', cat: 'Logging & spots', press: true, rx: true },
  // Station
  { id: 'amp.operate', label: 'Amplifier operate (or standby)', cat: 'Station', toggle: true, tx: true },
  { id: 'amp.antenna', label: "Amplifier's next antenna", cat: 'Station', press: true },
  { id: 'cat.on', label: 'CAT served by this browser on/off', cat: 'Station', toggle: true },
  // Memories & band stacks
  { id: 'mem.recall', label: 'Memory', cat: 'Memories & band stacks', choices: 'dynamic', rx: true },
  { id: 'mem.next', label: 'Next memory up', cat: 'Memories & band stacks', press: true, rx: true },
  { id: 'mem.prev', label: 'Next memory down', cat: 'Memories & band stacks', press: true, rx: true },
  // Windows & panels
  { id: 'help', label: 'The keyboard shortcuts', cat: 'Windows & panels', press: true },
  { id: 'side.left', label: 'The left side panel folded', cat: 'Windows & panels', toggle: true, words: 'collapse expand rail widgets close' },
  { id: 'side.right', label: 'The right side panel folded', cat: 'Windows & panels', toggle: true, words: 'collapse expand rail widgets close' },
  { id: 'win.controllers', label: 'The Controllers window', cat: 'Windows & panels', toggle: true },
  { id: 'win.spots', label: 'The spots window', cat: 'Windows & panels', toggle: true },
  { id: 'win.prop', label: 'The propagation window', cat: 'Windows & panels', toggle: true },
  { id: 'win.openings', label: 'The openings window (which bands are open, and when)', cat: 'Windows & panels', toggle: true },
  { id: 'win.rec', label: 'The recordings window', cat: 'Windows & panels', toggle: true },
  { id: 'win.station', label: 'The station window', cat: 'Windows & panels', toggle: true },
  { id: 'win.bandplan', label: 'The band plan', cat: 'Windows & panels', toggle: true },
  { id: 'win.radios', label: 'The radios', cat: 'Windows & panels', toggle: true },
  { id: 'win.transcripts', label: 'The saved transcripts', cat: 'Windows & panels', toggle: true },
  // Controllers
  { id: 'ctl.layer', label: 'Layer (a second set of bindings)', cat: 'Controllers', choices: Array.from({ length: LAYERS }, (_, i) => ({ v: String(i), label: i ? `Layer ${i + 1}` : 'Base' })), words: 'shift bank' },
  { id: 'ctl.fine', label: 'Fine adjustment (knobs)', cat: 'Controllers', toggle: true, words: 'coarse' },
];

const BY_ID = new Map(FUNCTIONS.map((f) => [f.id, f]));

export function fnOf(id: string): Fn | undefined {
  return BY_ID.get(id);
}

// ---------------------------------------------------------------------------------------------------------------
// Mappings

export type Accel = 'off' | 'low' | 'high';
export type Curve = 'lin' | 'log';

export type Mapping =
  /** A knob: `step` a detent (absent: the entry's; tuning: the receiver's step, or Hz), `fine` while fine is on. */
  | { m: 'adjust'; step?: number; fine?: number; accel?: Accel }
  /** A fader across min..max (absent: the entry's), linear or log; takeover: nothing until it crosses the value. */
  | { m: 'set'; min?: number; max?: number; curve?: Curve; takeover?: boolean }
  | { m: 'press' }
  | { m: 'toggle' }
  /** On while held (PTT, mute while held, tune while held). */
  | { m: 'hold' }
  /** By `by` (the entry's unit; a list's entries); with velocity, scaled by how hard a pad was hit. */
  | { m: 'step'; by: number; velocity?: boolean }
  /** To a value: a number, a choice's v, or on/off ('on'/'off'); with hold, only while held (back after). */
  | { m: 'setTo'; v: number | string; hold?: boolean }
  /** The next in `list` (empty: every choice). */
  | { m: 'cycle'; list?: string[] };

export type MapKind = Mapping['m'];

export interface Bound {
  fn: string;
  map: Mapping;
}

/** The mapping types an entry offers for a kind of control, the usual first. */
export function mappingsFor(f: Fn, kind: Kind): MapKind[] {
  if (kind === 'knob') return f.param || f.choices ? ['adjust'] : [];
  if (kind === 'fader') return f.param || f.choices || f.faderOnly ? ['set'] : [];
  if (f.faderOnly) return [];
  const out: MapKind[] = [];
  if (f.momentary) out.push('hold', 'toggle');
  if (f.toggle) out.push('toggle', 'hold', 'setTo');
  if (f.press) out.push('press');
  if (f.param) out.push('step', 'setTo');
  if (f.choices) out.push('cycle', 'setTo', 'step');
  return out;
}

/** What each kind of control can be bound to, in catalogue order. */
export function fnsFor(kind: Kind): Fn[] {
  return FUNCTIONS.filter((f) => mappingsFor(f, kind).length > 0);
}

/** An entry's usual mapping for a kind (null: it doesn't take that kind). */
export function defaultMapping(f: Fn, kind: Kind): Mapping | null {
  const m = mappingsFor(f, kind)[0];
  if (!m) return null;
  switch (m) {
    case 'adjust':
      return { m: 'adjust' };
    case 'set':
      return f.id === 'tune.vfo' ? { m: 'set', min: 14.0e6, max: 14.35e6, takeover: false } : { m: 'set', takeover: !f.faderOnly };
    case 'step':
      return { m: 'step', by: f.param?.list ? 1 : f.param?.step || 1000 };
    case 'setTo':
      return { m: 'setTo', v: f.param ? f.param.min : 'on' };
    case 'cycle':
      return { m: 'cycle' };
    default:
      return { m };
  }
}

export const bound = (fn: string, kind: Kind): Bound | null => {
  const f = fnOf(fn);
  const map = f && defaultMapping(f, kind);
  return map ? { fn, map } : null;
};

const isNum = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);

/** A saved mapping made sound for the entry and the kind (null: it can't be). */
export function cleanMapping(f: Fn, kind: Kind, m: unknown): Mapping | null {
  const o = (m && typeof m === 'object' ? m : {}) as Record<string, unknown>;
  const ok = mappingsFor(f, kind);
  const d = defaultMapping(f, kind);
  if (!d) return null;
  if (!ok.includes(o.m as MapKind)) return d;
  switch (o.m as MapKind) {
    case 'adjust':
      return { m: 'adjust', ...(isNum(o.step) && o.step >= 0 ? { step: o.step } : {}), ...(isNum(o.fine) && o.fine > 0 ? { fine: o.fine } : {}), ...(o.accel === 'low' || o.accel === 'high' || o.accel === 'off' ? { accel: o.accel } : {}) };
    case 'set':
      return {
        m: 'set',
        ...(isNum(o.min) ? { min: o.min } : d.m === 'set' && d.min !== undefined ? { min: d.min } : {}),
        ...(isNum(o.max) ? { max: o.max } : d.m === 'set' && d.max !== undefined ? { max: d.max } : {}),
        ...(o.curve === 'log' || o.curve === 'lin' ? { curve: o.curve } : {}),
        takeover: typeof o.takeover === 'boolean' ? o.takeover : d.m === 'set' && !!d.takeover,
      };
    case 'step':
      return { m: 'step', by: isNum(o.by) && o.by !== 0 ? o.by : d.m === 'step' ? d.by : 1, ...(o.velocity === true ? { velocity: true } : {}) };
    case 'setTo':
      return { m: 'setTo', v: isNum(o.v) || typeof o.v === 'string' ? o.v : d.m === 'setTo' ? d.v : 'on', ...(o.hold === true ? { hold: true } : {}) };
    case 'cycle':
      return { m: 'cycle', ...(Array.isArray(o.list) ? { list: o.list.filter((x): x is string => typeof x === 'string').slice(0, 32) } : {}) };
    default:
      return { m: o.m as 'press' | 'toggle' | 'hold' };
  }
}

// ---------------------------------------------------------------------------------------------------------------
// What was saved before the catalogue (a control's target, the keyboard's actions): read as a binding

/** A target as the bindings had them before: { t: 'vfo' }, { t: 'knob', id: 'rit' }, { t: 'action', id: 'split' }. */
export interface Legacy {
  t: string;
  id?: string;
}

const LEGACY_KNOB: Record<string, string> = {
  vfo: 'tune.vfo',
  volume: 'audio.volume',
  filter: 'rx.width',
  band: 'band',
  shuttle: 'tune.shuttle',
  step: 'tune.step',
  rit: 'rx.rit',
  afgain: 'rx.level',
  squelch: 'rx.squelch',
  nr: 'rx.nrlevel',
  rfgain: 'rx.rfgain',
  cwspeed: 'cw.wpm',
  drive: 'tx.drive',
};

/** A legacy target as a binding (null: nothing it means any more). Actions keep their ids: they are entries. */
export function migrate(t: unknown, kind: Kind): Bound | null {
  const o = t as Legacy | Bound | null;
  if (!o || typeof o !== 'object') return null;
  if (typeof (o as Bound).fn === 'string') {
    const f = fnOf((o as Bound).fn);
    const map = f && cleanMapping(f, kind, (o as Bound).map);
    return f && map ? { fn: f.id, map } : null;
  }
  const l = o as Legacy;
  if (typeof l.t !== 'string') return null;
  if (kind !== 'button') {
    const id = l.t === 'knob' ? LEGACY_KNOB[l.id ?? ''] : LEGACY_KNOB[l.t];
    // (a fader as it was: no takeover)
    if (id && kind === 'fader') return fnOf(id) && mappingsFor(fnOf(id)!, 'fader').length ? { fn: id, map: { m: 'set', takeover: false } } : null;
    return id ? bound(id, kind) : null;
  }
  switch (l.t) {
    case 'ptt':
      return { fn: 'tx.ptt', map: { m: 'hold' } };
    case 'pttToggle':
      return { fn: 'tx.ptt', map: { m: 'toggle' } };
    case 'tune':
      return { fn: 'tx.tune', map: { m: 'toggle' } };
    case 'lock':
      return { fn: 'rx.lock', map: { m: 'toggle' } };
    case 'action': {
      if (l.id === 'agc.next') return { fn: 'agc.next', map: { m: 'press' } };
      if (l.id === 'nb') return { fn: 'nb', map: { m: 'cycle' } };
      return l.id ? bound(l.id, 'button') : null;
    }
  }
  return null;
}

// ---------------------------------------------------------------------------------------------------------------
// Names

export function fnLabel(id: string): string {
  return fnOf(id)?.label ?? id;
}

const SHORT: Record<string, string> = {
  'tx.ptt': 'PTT', 'tx.tune': 'TUNE', 'rx.lock': 'LOCK', 'band.up': 'BAND ↑', 'band.down': 'BAND ↓', 'mode.next': 'MODE ↑', 'mode.prev': 'MODE ↓',
  'filter.wider': 'FILT ↑', 'filter.narrower': 'FILT ↓', anf: 'ANF', nb: 'NB', nr: 'NR', 'rit.toggle': 'RIT', 'rit.clear': 'RIT 0', split: 'SPLIT',
  'vfo.swap': 'A/B', 'vfo.copy': 'A→B', 'vfo.new': 'VFO B', mute: 'MUTE', 'step.up': 'STEP ↑', 'step.down': 'STEP ↓', 'tune.up': 'UP',
  'tune.down': 'DOWN', 'agc.next': 'AGC', sql: 'SQL', 'cw.zero': 'ZERO', 'notch.carrier': 'NOTCH', 'vfo.track': 'TRACK', stereo: 'STEREO',
  'tune.vfo': 'TUNE', 'audio.volume': 'VOL', 'rx.width': 'WIDTH', band: 'BAND', 'tune.step': 'STEP', 'rx.rit': 'RIT', 'rx.level': 'AF',
  'rx.squelch': 'SQL', 'rx.nrlevel': 'NR', 'rx.rfgain': 'RF', 'cw.wpm': 'WPM', 'tx.drive': 'DRIVE', 'tx.vox': 'VOX', 'tx.mic': 'MIC',
  'tx.micgain': 'MIC', 'tx.comp': 'COMP', 'tx.compthr': 'COMP', 'tx.monlevel': 'MON', 'tx.monitor': 'MON', 'tx.atu': 'ATU', 'tx.stop': 'STOP',
  'rx.shift': 'SHIFT', 'rx.cwpitch': 'PITCH', 'rx.agc': 'AGC', 'rx.mode': 'MODE', 'tx.xit': 'XIT', 'xit.toggle': 'XIT', 'view.zoom': 'ZOOM',
  'view.pan': 'PAN', 'rx.pan': 'PAN', 'mix.ab': 'A↔B', 'ctl.layer': 'LAYER', 'ctl.fine': 'FINE', 'cw.stop': 'CW ■', 'vk.stop': 'VK ■',
  'tx.tone': 'TONE', 'tx.sidetone': 'SIDE', 'amp.operate': 'OPER', 'ft.enable': 'TX EN', 'ft.halt': 'HALT', 'rec.toggle': 'REC',
};

/** A short name for a keycap or an LCD: "BAND ↑", "20 m", "+1 kHz". */
export function shortLabel(b: Bound | null | undefined): string {
  if (!b) return '';
  const m = b.map;
  if (m.m === 'setTo' && b.fn === 'band') return String(m.v).toUpperCase();
  if (m.m === 'setTo' && b.fn === 'rx.mode') return String(m.v);
  if (m.m === 'setTo' && b.fn === 'tune.vfo' && typeof m.v === 'number') return `${(m.v / 1e6).toFixed(3)}`;
  if (m.m === 'step' && b.fn === 'tune.vfo') return `${m.by > 0 ? '+' : '−'}${fmtHz(Math.abs(m.by))}`;
  if (b.fn.startsWith('rx.') && /^rx\.\d$/.test(b.fn)) return `RX ${String.fromCharCode(64 + Number(b.fn.slice(3)))}`;
  if (b.fn.startsWith('cw.mem.')) return `M${b.fn.slice(7)}`;
  if (b.fn.startsWith('vk.play.')) return `VK ${b.fn.slice(8)}`;
  if (b.fn.startsWith('dec.') && b.fn !== 'dec.show' && b.fn !== 'dec.stop') return b.fn.slice(4).toUpperCase();
  const s = SHORT[b.fn];
  if (s) return m.m === 'step' ? `${s} ${m.by > 0 ? '+' : '−'}` : s;
  return fnLabel(b.fn).replace(/ \(.*\)$/, '').split(' ').slice(0, 2).join(' ').toUpperCase();
}

/** "Tune +1 kHz", "Band: 20m", "PTT (held)": what a binding does, for lists. */
export function boundLabel(b: Bound | null | undefined): string {
  if (!b) return '';
  const f = fnOf(b.fn);
  const name = (f?.label ?? b.fn).replace(/ \(.*\)$/, '');
  const m = b.map;
  switch (m.m) {
    case 'hold':
      return f?.toggle || f?.momentary ? `${name.replace(/ on\/off$/, '')} (while held)` : name;
    case 'toggle':
      return f?.momentary ? `${name} (toggled)` : name;
    case 'step':
      return `${name} ${m.by > 0 ? '+' : '−'}${f?.param && !f.param.list ? fmtValue(f.param, Math.abs(m.by)) : Math.abs(m.by)}`;
    case 'setTo': {
      const c = Array.isArray(f?.choices) ? f.choices.find((x) => x.v === m.v)?.label : undefined;
      const v = typeof m.v === 'number' && f?.param ? fmtValue(f.param, m.v) : (c ?? String(m.v));
      return `${name.replace(/ on\/off$/, '')}: ${v}`;
    }
    case 'cycle':
      return m.list?.length ? `${name}: ${m.list.join(', ')}` : `${name} (next)`;
    default:
      return name;
  }
}

export function fmtHz(hz: number): string {
  const a = Math.abs(hz);
  if (a >= 1e6) return `${+(hz / 1e6).toFixed(6)} MHz`;
  if (a >= 1000) return `${+(hz / 1000).toFixed(3)} kHz`;
  return `${+hz.toFixed(1)} Hz`;
}

/** A value for the readout: "−3.5 dB", "45 %", "2.4 kHz". */
export function fmtValue(p: Param, v: number): string {
  if (p.unit === 'Hz') return fmtHz(v).replace('-', '−');
  const x = v * (p.scale ?? 1);
  const dp = p.dp ?? (p.scale ? 0 : Math.abs(p.step) < 1 && p.step > 0 ? 1 : 0);
  return `${x.toFixed(dp).replace('-', '−')}${p.unit ? (p.unit === '%' ? '%' : ` ${p.unit}`) : ''}`;
}

/** Entries matching what's typed (label, category, words; every word). */
export function search(list: Fn[], q: string): Fn[] {
  const words = q.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return list;
  return list.filter((f) => {
    const s = `${f.label} ${f.cat} ${f.id} ${f.words ?? ''}`.toLowerCase();
    return words.every((w) => s.includes(w));
  });
}

// ---------------------------------------------------------------------------------------------------------------
// The arithmetic of the mappings

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));
/** Rounded to the step's decimals (no 0.30000000000000004). */
const tidy = (v: number, step: number) => {
  const dp = Math.max(0, Math.min(6, -Math.floor(Math.log10(Math.abs(step) || 1)) + 1));
  return Number(v.toFixed(dp));
};

/** How much further a fast turn goes: 1 slow; low: from 8 detents a second up to 4×; high: from 4 up to 10×. */
export function accelFactor(perS: number, a: Accel | undefined): number {
  if (!a || a === 'off') return 1;
  const [from, max] = a === 'low' ? [8, 4] : [4, 10];
  return Math.min(max, 1 + Math.max(0, perS - from) / from);
}

/** How fast a control is turning (detents a second, smoothed; a pause of 300 ms starts slow again). */
export class Rate {
  private rate = 0;
  private at = -Infinity;
  feed(d: number, now: number): number {
    const dt = now - this.at;
    this.at = now;
    const inst = dt > 300 ? 0 : (Math.abs(d) * 1000) / Math.max(5, dt);
    this.rate = dt > 300 ? inst : 0.6 * this.rate + 0.4 * inst;
    return this.rate;
  }
}

/** A value `d` detents on (accelerated already): a list's next entries, or by the step, within the range. */
export function adjusted(p: Param, v: number, d: number, step: number): number {
  if (p.list) {
    const i = nearestIndex(p.list, v);
    return p.list[clamp(i + Math.round(d), 0, p.list.length - 1)]!;
  }
  if (p.log && p.unit === 'Hz') return clamp(v * 2 ** (-d * step), p.min, p.max);
  return clamp(tidy(v + d * step, step), p.min, p.max);
}

export function nearestIndex(list: number[], v: number): number {
  let best = 0;
  for (let i = 1; i < list.length; i++) if (Math.abs(list[i]! - v) < Math.abs(list[best]! - v)) best = i;
  return best;
}

/** A fader's place (0..1) as a value across its range. */
export function faderValue(p: Param, m: { min?: number; max?: number; curve?: Curve }, x: number): number {
  const lo = m.min ?? p.min;
  const hi = m.max ?? p.max;
  const t = clamp(x, 0, 1);
  if (p.list) return p.list[Math.round(t * (p.list.length - 1))]!;
  const log = (m.curve ?? (p.log ? 'log' : 'lin')) === 'log' && lo > 0 && hi > 0;
  const v = log ? lo * (hi / lo) ** t : lo + (hi - lo) * t;
  return p.step > 0 ? clamp(tidy(Math.round(v / (p.step / 4)) * (p.step / 4), p.step), Math.min(lo, hi), Math.max(lo, hi)) : v;
}

/** Where a value sits on a fader (0..1): for soft takeover, and a motor fader or an LED ring's feedback. */
export function faderPlace(p: Param, m: { min?: number; max?: number; curve?: Curve }, v: number): number {
  const lo = m.min ?? p.min;
  const hi = m.max ?? p.max;
  if (p.list) return p.list.length > 1 ? nearestIndex(p.list, v) / (p.list.length - 1) : 0;
  const log = (m.curve ?? (p.log ? 'log' : 'lin')) === 'log' && lo > 0 && hi > 0 && v > 0;
  const t = log ? Math.log(v / lo) / Math.log(hi / lo) : hi === lo ? 0 : (v - lo) / (hi - lo);
  return clamp(t, 0, 1);
}

/** Soft takeover (pickup): a fader does nothing until it reaches the value it would set, so moving it doesn't make
 * the value jump; then it follows. A change made elsewhere (a click, a knob) needs it picked up again. */
export class Takeover {
  private last: number | null = null;
  private held = false;
  private value: number | null = null;
  /** The fader at `x` (0..1), the value now at `at` (0..1): whether it sets the value. */
  offer(x: number, at: number, tol = 0.03): boolean {
    if (this.value !== null && Math.abs(this.value - at) > 1e-6) this.held = false;
    if (!this.held) {
      const crossed = this.last !== null && (this.last - at) * (x - at) <= 0;
      if (Math.abs(x - at) <= tol || crossed) this.held = true;
    }
    this.last = x;
    if (this.held) this.value = x;
    return this.held;
  }
  /** What it set, as a place (to tell a change made elsewhere). */
  set(at: number): void {
    this.value = at;
  }
  get picked(): boolean {
    return this.held;
  }
}

/** The choice after `cur` in `list` (every choice when it's empty; from the first when `cur` isn't in it), `n` on. */
export function cycled(all: Choice[], list: string[] | undefined, cur: string | undefined, n = 1): string | undefined {
  const vs = list?.length ? list.filter((v) => all.some((c) => c.v === v) || all.length === 0) : all.map((c) => c.v);
  if (!vs.length) return undefined;
  const i = cur === undefined ? -1 : vs.indexOf(cur);
  if (i < 0) return n >= 0 ? vs[0] : vs[vs.length - 1];
  return vs[(((i + n) % vs.length) + vs.length) % vs.length];
}

/** A choice `d` on, stopping at the ends (a knob through a list). */
export function stepped(all: Choice[], cur: string | undefined, d: number): string | undefined {
  if (!all.length) return undefined;
  const i = all.findIndex((c) => c.v === cur);
  return all[clamp((i < 0 ? 0 : i) + Math.sign(d) * Math.max(1, Math.abs(Math.round(d))), 0, all.length - 1)]!.v;
}

/** A pad's step scaled by how hard it was hit (velocity 1..127): at least a step's tenth. */
export const velocityScaled = (by: number, velocity: number) => by * Math.max(0.1, Math.min(1, velocity / 127));
