// A phone's controls, under the spectrum: the pad (what's used while listening), and every panel of the dock's, one
// at a time, found through a row of groups. The row never changes or scrolls: a group lists its panels, so any is two
// taps away. A panel is the same one a larger screen has; only what it's shown in differs (ui/Phone.tsx).

import { PANELS } from './dock';

/** A phone: a narrow page, or a touch screen on its side (too short for the dock). The styles' phone rules say the same. */
export const PHONE = '(max-width: 720px), (max-height: 500px) and (pointer: coarse)';

export const PAD = 'pad';
/** The digital modes: over the whole page, but for the row of groups (ui/Digital.tsx). */
export const DIGITAL = 'digital';
/** The radio's status: a bar on a larger screen, a panel here. */
export const STATUS = 'status';

export interface Group {
  id: string;
  title: string;
  /** Its panels, in the order they're listed. */
  panels: string[];
}

/** By what the operator is doing, not by what a panel is made of. Every panel is in one of them (phone.test.ts). */
export const GROUPS: Group[] = [
  { id: 'receive', title: 'Receive', panels: ['rxdsp', 'rxaudio', 'mode', 'vfo', 'tuning', 'bookmarks', 'rxtone', 'rxfilter', 'meter', 'diversity'] },
  {
    id: 'transmit',
    title: 'Transmit',
    panels: ['drive', 'key', 'profile', 'txaudio', 'cw', 'vk', 'vox', 'txfreq', 'txopts', 'ps', 'txmeters', 'txstatus', 'txspec', 'txlog'],
  },
  { id: 'activity', title: 'Activity', panels: ['skimmer', 'voicescan', 'spectrogram', 'prop', 'openings', 'dxped', 'needed', 'rade'] },
  { id: 'station', title: 'Station', panels: [STATUS, 'acom', 'rotator', 'kiwi', 'usb'] },
];

export const groupOf = (panel: string): Group | undefined => GROUPS.find((g) => g.panels.includes(panel));

export function titleOf(panel: string): string {
  return panel === DIGITAL ? 'Digital modes' : panel === STATUS ? 'Radio and link' : PANELS.find((p) => p.id === panel)?.title ?? panel;
}

/** A kept panel, if there's (still) one of that name. */
export const cleanPanel = (v: unknown): string | undefined => (typeof v === 'string' && (v === PAD || v === DIGITAL || groupOf(v)) ? v : undefined);

/** What a window's screen is headed on a phone (ui/PhoneScreens.tsx), by the window's id. */
const SCREENS: Record<string, string> = { log: 'Log', qrz: 'Lookup', ftqsos: 'QSOs and map', ftrun: 'Run', skimmap: 'Skimmer map', wsprmap: 'WSPR map' };
export const screenTitle = (id: string): string => SCREENS[id] ?? (/^s\d+$/.test(id) ? 'Transcription' : id);
