// The ATU button: which tuner the radio has (Radios → Antenna tuner), and how a tune's end shows on the button (green
// for a match, red for a failure, with the SWR it ended at, for FLASH_MS).

/** The radio's tuner, as RadioInfo's limits give it ("" from a server before the choice: the I/O board's, as then). */
export type AtuKind = 'none' | 'ioboard' | 'generic';

export const KINDS: [AtuKind, string, string][] = [
  ['generic', 'Generic', 'One that tunes when it senses RF: the tune carrier until the SWR holds steady at the maximum or under'],
  ['ioboard', 'I/O board', 'The I/O board’s tuner; with no I/O board fitted, an AH-4 on the radio’s ATU port'],
  ['none', 'None', 'No antenna tuner: no ATU button'],
];

export function kindOf(s: string | undefined): AtuKind {
  return s === 'none' || s === 'generic' ? s : 'ioboard';
}

/** Tuning by itself when the transmit band changes. */
export type AtuAuto = 'none' | 'instant' | 'preptt';

export const AUTOS: [AtuAuto, string, string][] = [
  ['none', 'None', 'Only when the ATU button is pressed'],
  ['instant', 'Instant', 'A tune of its own a second after the band changes'],
  ['preptt', 'Pre-PTT', 'A tune before the first transmission on a new band'],
];

export function autoOf(s: string | undefined): AtuAuto {
  return s === 'instant' || s === 'preptt' ? s : 'none';
}

/** What the setting says about its choice (shown when it's chosen). */
export function autoNote(a: AtuAuto): string {
  return a === 'instant'
    ? 'Instant transmits by itself: a tune carrier a second after the transmit band changes (clicking through bands tunes only the last), while a page of this server is open.'
    : a === 'preptt'
      ? 'The first transmission on a new band waits for a tune first: PTT, VOX, CAT, TCI, the key, the test signal, a program’s, and a decoder’s too. FT8, FT4, WSPR and other timed transmissions then go out late (part of the slot lost) or not at all.'
      : '';
}

/** What the ATU button's tooltip says it does. */
export function title(kind: AtuKind, maxSwr: number): string {
  return kind === 'generic'
    ? `Tune the antenna tuner: the carrier at the tune level until the SWR holds steady for 2 s at ${maxSwr.toFixed(1)}:1 or under (Radios → Antenna tuner)`
    : "Tune the antenna tuner: the I/O board's if one is fitted, else an AH-4 on the ATU port; the carrier at the tune level while the tuner asks for it";
}

/** How long the button shows a tune's end. */
export const FLASH_MS = 3000;

/** An SWR as the button shows it. */
export function swrText(s: number): string {
  return s >= 100 ? '∞:1' : `${s.toFixed(1)}:1`;
}

export interface Flash {
  ok: boolean;
  text: string;
}

/** A tune that just ended (busy, then not): how the button shows it; none for one stopped, or one whose result
 * isn't known (an AH-4 that doesn't say). */
export function flashOf(wasBusy: boolean, st: { atuBusy: boolean; atu: string; atuFailed: boolean; atuSwr: number }): Flash | null {
  if (!wasBusy || st.atuBusy) return null;
  const ok = st.atu.startsWith('tuned');
  if (!ok && !st.atuFailed) return null;
  return { ok, text: st.atuSwr > 0 ? swrText(st.atuSwr) : ok ? 'Tuned' : 'Failed' };
}
