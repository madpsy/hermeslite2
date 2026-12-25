// The page's colour themes: each one the values it gives style.css's colour variables (what it doesn't name stays as
// the default's). Put into every window's page as one style sheet (`dress`), so the windows of our own follow too, and
// the canvases with them (they read the same variables as they draw).
//
// In every theme the four colours that say something stay apart from each other and from the text: the accent (what's
// selected), transmit, warning and OK (theme.test.ts measures it, and that the text can be read). A theme whose accent
// is one of theirs moves the other: Amber's warnings are yellow, Night's accent is orange, away from transmit's red.
//
// The light theme leaves the spectrum, the waterfalls and the maps dark (`DARK_PARTS`): their colours are made for it.

/** The theme in use. */
let current: ThemeName = 'default';

/** style.css's colour variables, and their values there (the default theme: theme.test.ts holds them equal). */
export const DEFAULT_VARS = {
  '--bg-0': '#0b0d0f',
  '--bg-1': '#121518',
  '--bg-2': '#1a1e22',
  '--bg-3': '#22272c',
  '--line-1': '#2a3036',
  '--line-2': '#3a4148',
  '--text-1': '#e6e9ec',
  '--text-2': '#a7afb7',
  '--text-3': '#7d868f',
  '--accent': '#5cc8e0',
  '--tx': '#f2555a',
  '--warn': '#e8a317',
  '--fault-text': '#14110a',
  '--ok': '#4cb860',
  '--ok-ink': '#0b2a12',
  '--grid-1': 'rgba(255, 255, 255, 0.08)',
  '--grid-2': 'rgba(255, 255, 255, 0.25)',
  '--grid-text': 'rgba(255, 255, 255, 0.45)',
  '--ps-trace': '#7fd4ff',
  '--ps-tones': 'rgba(255, 190, 80, 0.35)',
  '--seg-cw': '#4f8fd6',
  '--seg-digi': '#a66fd6',
  '--seg-beacon': '#e8a317',
  '--seg-phone': '#4cb860',
  '--spot-cluster': '#e6c84c',
  '--spot-pota': '#5fd17a',
  '--spot-sota': '#e88fb0',
  '--spot-wwff': '#a8c94a',
  '--spot-psk': '#c58af0',
  '--spot-tci': '#5cc8e0',
  '--spot-rbn': '#4488ff',
  '--spot-eibi': '#ff9a5c',
  '--spot-freedv': '#4dd6b8',
  '--tci': '#b07ce8',
  '--kiss': '#7fa2ff',
  '--hpsdr': '#e86fb0',
  '--pane': '#8bd450',
  '--skim': '#f0853e',
} as const;

export type ThemeVar = keyof typeof DEFAULT_VARS;
export type ThemeVars = Partial<Record<ThemeVar, string>>;

export interface Theme {
  id: string;
  name: string;
  note: string;
  light?: boolean;
  vars: ThemeVars;
}

/** [bg-0..3], [line-1, line-2], [text-1..3], accent: what every theme but the default sets. */
const base = (bg: [string, string, string, string], line: [string, string], text: [string, string, string], accent: string): ThemeVars => ({
  '--bg-0': bg[0],
  '--bg-1': bg[1],
  '--bg-2': bg[2],
  '--bg-3': bg[3],
  '--line-1': line[0],
  '--line-2': line[1],
  '--text-1': text[0],
  '--text-2': text[1],
  '--text-3': text[2],
  '--accent': accent,
});

const LIST = [
  { id: 'default', name: 'Default', note: 'Cyan on dark grey', vars: {} },
  {
    id: 'contrast',
    name: 'High contrast',
    note: 'White on black, the quieter text not faded, stronger lines',
    vars: {
      ...base(['#000000', '#0a0b0c', '#141618', '#202326'], ['#5a6168', '#8a929a'], ['#ffffff', '#eef1f5', '#c9ced6'], '#ff9a00'),
      '--tx': '#ff5257',
      '--warn': '#ffe95c',
      '--ok': '#5fe07a',
    },
  },
  {
    id: 'blue',
    name: 'Blue',
    note: 'Bright blue on a blue-black page',
    vars: base(['#090c12', '#0e131b', '#151b26', '#1d2532'], ['#263040', '#37445a'], ['#dfe5ee', '#a3afc2', '#7f8ba0'], '#08a2fb'),
  },
  {
    id: 'amber',
    name: 'Amber',
    note: 'An amber monitor',
    vars: {
      ...base(['#0c0a07', '#14110c', '#1d1912', '#27211a'], ['#342c21', '#4a3f2f'], ['#f3d9a8', '#c2ab80', '#9a8763'], '#ffb000'),
      '--tx': '#ff4d4d',
      '--warn': '#fff27a',
    },
  },
  {
    id: 'phosphor',
    name: 'Phosphor',
    note: 'A green screen',
    vars: {
      ...base(['#070c09', '#0d140f', '#141d17', '#1b271f'], ['#22322a', '#33493c'], ['#c8f5d8', '#93bca2', '#6d917b'], '#35e07a'),
      '--ok': '#b4dc3c',
      '--ok-ink': '#1a2205',
      // (a pane's green beside the accent's: blue)
      '--pane': '#5ab4ff',
    },
  },
  {
    id: 'night',
    name: 'Night',
    note: 'Reds and orange on near-black, for a dark room',
    vars: {
      ...base(['#080505', '#100909', '#190e0d', '#231413'], ['#331d1b', '#4a2a26'], ['#ff9b84', '#cf7361', '#a86050'], '#ff8a1f'),
      '--tx': '#ff2b3d',
      '--warn': '#ffcf5a',
      '--ok': '#8fa04a',
      '--ok-ink': '#12160a',
      '--grid-1': 'rgba(255, 155, 132, 0.1)',
      '--grid-2': 'rgba(255, 155, 132, 0.28)',
      '--grid-text': 'rgba(255, 155, 132, 0.6)',
    },
  },
  {
    id: 'violet',
    name: 'Violet',
    note: 'Violet on a violet-black page',
    vars: {
      ...base(['#0c0a12', '#13101b', '#1b1726', '#241f33'], ['#2f2842', '#443a5e'], ['#e4dff7', '#aca5c6', '#89819f'], '#a58bff'),
      // (TCI's own violet is the accent here: cyan)
      '--tci': '#5cc8e0',
    },
  },
  {
    id: 'mono',
    name: 'Mono',
    note: 'White and greys: colour only where it says something',
    vars: base(['#0b0c0d', '#131415', '#1b1d1e', '#242628'], ['#2e3133', '#414548'], ['#d3d7da', '#9ba1a6', '#81878c'], '#ffffff'),
  },
  {
    id: 'paper',
    name: 'Paper',
    note: 'Dark on light, for a bright room (the spectrum and the maps stay dark)',
    light: true,
    vars: {
      ...base(['#e4e9f0', '#f4f6f9', '#ffffff', '#dce4ee'], ['#cdd5df', '#a3afbe'], ['#16202e', '#465365', '#5c6878'], '#0a5ea8'),
      '--tx': '#c62828',
      '--warn': '#8a5a00',
      '--fault-text': '#ffffff',
      '--ok': '#1a7331',
      '--ok-ink': '#ffffff',
      '--grid-1': 'rgba(0, 0, 0, 0.1)',
      '--grid-2': 'rgba(0, 0, 0, 0.3)',
      '--grid-text': 'rgba(0, 0, 0, 0.6)',
      '--ps-trace': '#0a6f9c',
      '--ps-tones': 'rgba(138, 90, 0, 0.6)',
      '--seg-cw': '#2468b0',
      '--seg-digi': '#7a3fb5',
      '--seg-beacon': '#8a5a00',
      '--seg-phone': '#1a7331',
      '--spot-cluster': '#7a6200',
      '--spot-pota': '#1a7331',
      '--spot-sota': '#a33a66',
      '--spot-wwff': '#566b00',
      '--spot-psk': '#7a3fb5',
      '--spot-tci': '#0a6f88',
      '--spot-rbn': '#1f5fd0',
      '--spot-eibi': '#a84a0c',
      '--spot-freedv': '#0b7560',
      '--tci': '#7a3fb5',
      '--kiss': '#2f55c0',
      '--hpsdr': '#b02a78',
      '--pane': '#4a7a10',
      '--skim': '#a84a0c',
    },
  },
] as const satisfies readonly Theme[];

export type ThemeName = (typeof LIST)[number]['id'];
export const THEMES: readonly (Theme & { id: ThemeName })[] = LIST;
export const THEME_IDS: readonly ThemeName[] = LIST.map((t) => t.id);

export const themeOf = (id: ThemeName): Theme => THEMES.find((t) => t.id === id) ?? THEMES[0]!;

/** Every variable's value in a theme. */
export const varsOf = (id: ThemeName): Record<ThemeVar, string> => ({ ...DEFAULT_VARS, ...themeOf(id).vars });

/** What stays dark in the light theme: the spectrum and its waterfall, the decoders' waterfalls, the spectrogram, the
 * maps with the boards over them, and the MQTT values shown over the spectrum. */
export const DARK_PARTS = ['.pan', '.sg-grid', '.ftwf', '.leaflet-container', '.wk-board', '.div-pad', '.div-chart', '.mqtt-display'];

/** A colour as the dark parts have it, in the theme in use (for what's drawn, or saved as a picture, outside the page). */
export const darkVar = (name: string): string => {
  const t = themeOf(current);
  return ({ ...DEFAULT_VARS, ...(t.light ? {} : t.vars) } as Record<string, string>)[name] ?? '';
};

const block = (vars: ThemeVars) =>
  Object.entries(vars)
    .map(([k, v]) => `${k}: ${v};`)
    .join(' ');

/** The style sheet for a theme ('' for the default: style.css as it is). */
export function sheetOf(id: ThemeName): string {
  const t = themeOf(id);
  if (!Object.keys(t.vars).length) return '';
  // (:root:root: over style.css's own :root, whichever comes last)
  const root = `:root:root { ${block(t.vars)} color-scheme: ${t.light ? 'light' : 'dark'}; accent-color: var(--accent); }`;
  return t.light ? `${root}\n:root ${DARK_PARTS.join(', :root ')} { ${block(DEFAULT_VARS)} color: var(--text-1); color-scheme: dark; }` : root;
}

const STYLE_ID = 'hl2trx-theme';

/** The theme in use, put into a window's page (each of our windows as it loads). */
export function dress(doc: Document): void {
  if (!doc?.head) return;
  let el = doc.getElementById(STYLE_ID);
  if (!el) {
    el = doc.createElement('style');
    el.id = STYLE_ID;
    doc.head.append(el);
  }
  const css = sheetOf(current);
  if (el.textContent !== css) el.textContent = css;
  // (style.css's few colours of its own for the light theme)
  doc.documentElement?.toggleAttribute('data-light', !!themeOf(current).light);
  // (the browser's own bar round the page, on a phone or installed)
  doc.querySelector('meta[name="theme-color"]')?.setAttribute('content', varsOf(current)['--bg-1']);
}

/** The theme in use (for a drawing that's made again only when something in it changes). */
export const themeNow = (): ThemeName => current;

/** Change the theme, in the pages given (every window open). */
export function show(id: ThemeName, docs: Iterable<Document>): void {
  current = id;
  for (const d of docs) dress(d);
}
