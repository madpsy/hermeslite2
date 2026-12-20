// The OTH radar canceller's control: its words for what the server says it is doing (OthrState). The canceller runs
// on the server, ahead of the demodulator (or on the audio, for a receiver demodulated elsewhere): this page only
// turns it on and shows what it takes out.

export interface OthrRadarView {
  rateHz: number;
  centreMhz: bigint;
  widthHz: number;
  score: number;
  lockedS: number;
}

export interface OthrView {
  on: boolean;
  delayS: number;
  sliceHz: number;
  removedDb: number;
  radars: OthrRadarView[];
}

/** A rate as the readout shows it: 40/s, 37.3/s. */
export function rate(hz: number): string {
  const r = Math.round(hz * 10) / 10;
  return `${Number.isInteger(r) ? r.toFixed(0) : r.toFixed(1)}/s`;
}

/** The short readout beside the button: the radars' rates; "—" while it listens and finds none; empty while off. */
export function readout(on: boolean, st: OthrView | undefined): string {
  if (!on || !st?.on) return '';
  if (!st.radars.length) return '—';
  return st.radars.map((r) => rate(r.rateHz)).join(' · ');
}

/** One radar in words: its rate, where it is and how wide (when the stream shows it), for how long. */
export function radarWords(r: OthrRadarView): string {
  const at = Number(r.centreMhz) / 1e9;
  const where = r.widthHz > 0 ? `, ${(r.widthHz / 1000).toFixed(1)} kHz wide at ${at.toFixed(3)} MHz` : '';
  return `${rate(r.rateHz)}${where}, held ${Math.floor(r.lockedS)} s`;
}

/** The button's tooltip. `diversity`: the receiver combines two radios (the canceller doesn't run with it). */
export function title(on: boolean, fast: boolean, st: OthrView | undefined, diversity: boolean): string {
  const what =
    'OTH radar canceller: over-the-horizon radar (the 10–30 kHz buzz at 15–100 sweeps a second) found, predicted from the sweeps either side and subtracted';
  if (!on) return `${what}. The audio comes about ${fast ? '0.3' : '0.6'} s later while it is on (click to turn on)`;
  if (diversity) return 'OTH radar canceller: on, but not running: it doesn’t run with diversity (click to turn off)';
  if (!st?.on) return 'OTH radar canceller: starting (click to turn off)';
  const delay = `the audio ${st.delayS.toFixed(2)} s later`;
  const seen = st.sliceHz > 0 ? ` over ${Math.round(st.sliceHz / 1000)} kHz round the receiver` : ' on the audio';
  if (!st.radars.length) return `OTH radar canceller: on${seen}, listening: no radar found (${delay}; click to turn off)`;
  const list = st.radars.map(radarWords).join('; ');
  const out = st.removedDb >= 0.1 ? `, ${st.removedDb.toFixed(1)} dB taken out` : '';
  return `OTH radar canceller: taking out ${st.radars.length === 1 ? 'a radar' : `${st.radars.length} radars`}: ${list}${out} (${delay}; click to turn off)`;
}

/** What the button sends: the switch turned, the quality kept. */
export const toggled = (on: boolean, fast: boolean) => ({ othr: { on: !on, fast } });

/** What the quality sends: the switch kept. */
export const withQuality = (on: boolean, choice: string) => ({ othr: { on, fast: choice === 'fast' } });
