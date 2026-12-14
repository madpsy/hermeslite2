// SSTV picture templates (as SSTV Next's, after MMSSTV's): objects drawn over the picture to send (text with
// variables, rectangles, ellipses, lines, pictures), on a background: the picture chosen to send, one kept on the server
// or a plain colour. Positions are fractions of the picture, so a template fits every mode. Templates and backgrounds
// are kept on the server (the session's blob stores 'sstvtpl' and 'sstvbg'). The picture is made here, at the mode's
// size, and sent as it is (the server's encoder doesn't resize what already fits).

import { cropOf } from './sstv';
import { sUnits } from '../calib';

export const TPL_STORE = 'sstvtpl';
export const BG_STORE = 'sstvbg';
export const MAX_OBJS = 48;

export type ObjKind = 'text' | 'rect' | 'ellipse' | 'line' | 'image';

/** The fonts offered: what the browser has everywhere (and the page's own). */
export const FONTS = [
  { id: 'sans', name: 'Sans', css: "'IBM Plex Sans', system-ui, sans-serif" },
  { id: 'cond', name: 'Condensed', css: "'IBM Plex Sans Condensed', 'Arial Narrow', sans-serif" },
  { id: 'serif', name: 'Serif', css: "Georgia, 'Times New Roman', serif" },
  { id: 'mono', name: 'Mono', css: "'IBM Plex Mono', ui-monospace, Menlo, monospace" },
  { id: 'impact', name: 'Impact', css: "Impact, 'Arial Black', sans-serif" },
] as const;
export type FontId = (typeof FONTS)[number]['id'];

export interface TObj {
  kind: ObjKind;
  /** Fractions of the picture; a line goes from (x, y) to (x + w, y + h); text: h is its height (w is measured). */
  x: number;
  y: number;
  w: number;
  h: number;
  /** Text colour, a shape's fill ('#rrggbb'). */
  fill: string;
  /** Outline, border, line colour. */
  line: string;
  /** Rectangle, ellipse: filled (else only the border). */
  filled: boolean;
  /** Border, line or outline width, in 1/256 of the picture's height. */
  lw: number;
  /** 0..100 %. */
  alpha: number;
  shadow: boolean;
  /** Text: outlined in `line`. */
  outline: boolean;
  font: FontId;
  bold: boolean;
  /** Text, with variables (`expand`). */
  text: string;
  /** Picture: a background kept on the server ('bg:<key>'), or the picture being answered ('their'). */
  src: string;
}

export type Background = { kind: 'picture' } | { kind: 'stored'; key: string } | { kind: 'color'; color: string };

export interface Template {
  name: string;
  bg: Background;
  objs: TObj[];
}

/** A background picture kept (its blob's meta). */
export interface BgInfo {
  key: string;
  name: string;
  w: number;
  h: number;
}

const BASE: TObj = { kind: 'text', x: 0, y: 0, w: 0, h: 0, fill: '#ffffff', line: '#000000', filled: false, lw: 0, alpha: 100, shadow: false, outline: false, font: 'sans', bold: true, text: '', src: '' };

/** A new object, as SSTV Next makes one (centred about where it puts it). */
export function newObj(kind: ObjKind): TObj {
  switch (kind) {
    case 'text':
      return { ...BASE, kind, x: 0.1, y: 0.4, h: 0.12, fill: '#ffe628', line: '#000000', outline: true, lw: 2.5, shadow: true, text: '%M' };
    case 'rect':
      return { ...BASE, kind, x: 0.3, y: 0.3, w: 0.4, h: 0.3, fill: '#142878', line: '#ffffff', filled: true, lw: 2, alpha: 70 };
    case 'ellipse':
      return { ...BASE, kind, x: 0.3, y: 0.3, w: 0.4, h: 0.3, fill: '#c81e1e', line: '#ffffff', filled: true, lw: 2 };
    case 'line':
      return { ...BASE, kind, x: 0.2, y: 0.5, w: 0.6, h: 0, fill: '#ffffff', line: '#ffffff', lw: 3 };
    case 'image':
      return { ...BASE, kind, x: 0.55, y: 0.05, w: 0.4, h: 0.4, line: '#ffffff', lw: 2, src: 'their' };
  }
}

const text = (o: Partial<TObj>): TObj => ({ ...newObj('text'), ...o });
const band = (y: number, h: number, alpha: number): TObj => ({ ...newObj('rect'), x: 0, y, w: 1, h, fill: '#000000', alpha, lw: 0 });

/** The templates there are to begin with (SSTV Next's four). */
export function defaults(): Template[] {
  const pic: Background = { kind: 'picture' };
  return [
    { name: 'Call', bg: pic, objs: [text({ x: 0.025, y: 0.02, h: 0.13, lw: 3 })] },
    {
      name: 'CQ',
      bg: pic,
      objs: [band(0, 0.21, 55), text({ x: 0.035, y: 0.035, h: 0.14, text: 'CQ CQ de %M' }), text({ x: 0.035, y: 0.89, h: 0.075, fill: '#ffffff', lw: 2, text: '%D  %T UTC' })],
    },
    {
      name: 'QSO reply',
      bg: pic,
      objs: [
        band(0.73, 0.27, 60),
        text({ x: 0.035, y: 0.75, h: 0.12, text: '%C de %M' }),
        text({ x: 0.035, y: 0.885, h: 0.085, fill: '#ffffff', lw: 2, text: 'UR %R   TNX 73!' }),
        text({ x: 0.7, y: 0.025, h: 0.065, fill: '#ffffff', lw: 2, text: '%T UTC' }),
      ],
    },
    {
      name: 'Report',
      bg: pic,
      objs: [
        band(0.66, 0.34, 60),
        text({ x: 0.035, y: 0.68, h: 0.11, text: '%C de %M' }),
        text({ x: 0.035, y: 0.805, h: 0.068, fill: '#78e6ff', lw: 2, text: '%Q' }),
        text({ x: 0.035, y: 0.895, h: 0.075, fill: '#ffffff', lw: 2, text: 'UR %R   TNX 73!' }),
        text({ x: 0.7, y: 0.025, h: 0.065, fill: '#ffffff', lw: 2, text: '%T UTC' }),
      ],
    },
  ];
}

// ---- variables ----

/** What the variables are filled in with. */
export interface Vars {
  /** Our callsign. */
  my: string;
  /** Our locator. */
  grid: string;
  /** The other station. */
  their: string;
  /** The report sent (RSV, or RST). */
  rst: string;
  /** The dial, Hz (0: unknown). */
  hz: number;
  /** Now (UTC ms). */
  nowMs: number;
  /** The picture being answered: its signal to noise (dB), tuning offset (Hz) and the sender's clock error (ppm). */
  snr: number | null;
  offset: number | null;
  ppm: number | null;
}

/** The variables, for the designer's list. */
export const VARIABLES: [string, string][] = [
  ['%M', 'my callsign'],
  ['%C', 'their callsign'],
  ['%R', 'the report (RSV: from their picture’s S/N and the S-meter)'],
  ['%G', 'my locator'],
  ['%T', 'UTC time'],
  ['%D', 'date'],
  ['%F', 'frequency, MHz'],
  ['%S', 'their picture’s S/N'],
  ['%O', 'their tuning offset'],
  ['%K', 'their clock error'],
  ['%Q', 'S/N, offset and clock in one line'],
  ['%%', 'a %'],
];

const sgn = (v: number) => `${v >= 0 ? '+' : '−'}${Math.abs(Math.round(v))}`;

/** The report line of a picture received (SSTV Next's: compact, to fit one line; S/N at most 30). */
export function reportLine(snr: number | null, offset: number | null, ppm: number | null): string {
  const p: string[] = [];
  if (snr !== null && Number.isFinite(snr)) p.push(`SNR ${Math.round(Math.min(30, snr))}dB`);
  if (offset !== null && Number.isFinite(offset)) p.push(`QRG ${sgn(offset)}Hz`);
  if (ppm !== null && Number.isFinite(ppm)) p.push(`CLK ${sgn(ppm)}ppm`);
  return p.join('  ');
}

/** A text's variables filled in (SSTV Next's tpl_expand, and %G; either case; an unknown one stays as it is). */
export function expand(src: string, v: Vars): string {
  const d = new Date(v.nowMs);
  const two = (n: number) => String(n).padStart(2, '0');
  const fin = (x: number | null): x is number => x !== null && Number.isFinite(x);
  return src.replace(/%(.)/g, (all, c: string) => {
    switch (c.toUpperCase()) {
      case 'M':
        return v.my;
      case 'C':
        return v.their;
      case 'R':
        return v.rst;
      case 'G':
        return v.grid;
      case 'T':
        return `${two(d.getUTCHours())}:${two(d.getUTCMinutes())}`;
      case 'D':
        return `${d.getUTCFullYear()}-${two(d.getUTCMonth() + 1)}-${two(d.getUTCDate())}`;
      case 'F':
        return v.hz > 0 ? (v.hz / 1e6).toFixed(3) : '';
      case 'S':
        return fin(v.snr) ? `${Math.round(Math.min(30, v.snr))} dB` : '';
      case 'O':
        return fin(v.offset) ? `${sgn(v.offset)} Hz` : '';
      case 'K':
        return fin(v.ppm) ? `${sgn(v.ppm)} ppm` : '';
      case 'Q':
        return reportLine(v.snr, v.offset, v.ppm);
      case '%':
        return '%';
      default:
        return all;
    }
  });
}

/** An RSV report for a picture received: readability and video from its signal to noise (SSTV Next's steps), strength
 * from the S-meter while it came in (`dbm`, at `hz`: S1 to S9), or without one from the signal to noise (SSTV Next's).
 * Nothing known: 595. */
export function rsv(snr: number | null, dbm: number | null = null, hz = 0): string {
  const k = snr !== null && Number.isFinite(snr);
  const n = k ? snr : 99;
  const r = n >= 10 ? 5 : n >= 3 ? 4 : n >= -2 ? 3 : 2;
  const v = n >= 20 ? 5 : n >= 12 ? 4 : n >= 6 ? 3 : n >= 1 ? 2 : 1;
  let s: number;
  if (dbm !== null && Number.isFinite(dbm)) s = Math.max(1, sUnits(dbm, hz).s);
  else if (k) s = n >= 25 ? 9 : n >= 18 ? 8 : n >= 12 ? 7 : n >= 7 ? 6 : n >= 3 ? 5 : n >= 0 ? 4 : 3;
  else s = 9;
  return `${r}${s}${v}`;
}

// ---- editing ----

/** The top-most object under a point (fractions; `aspect` = height / width), or -1 (SSTV Next's tpl_hit). */
export function hit(objs: TObj[], fx: number, fy: number, aspect: number): number {
  const tol = 0.015;
  for (let i = objs.length - 1; i >= 0; i--) {
    const o = objs[i]!;
    if (o.kind === 'line') {
      const [x0, y0, dx, dy, px, py] = [o.x, o.y * aspect, o.w, o.h * aspect, fx, fy * aspect];
      const L2 = dx * dx + dy * dy;
      const s = Math.max(0, Math.min(1, L2 > 0 ? ((px - x0) * dx + (py - y0) * dy) / L2 : 0));
      if (Math.hypot(px - (x0 + s * dx), py - (y0 + s * dy)) < tol + o.lw / 512) return i;
      continue;
    }
    const [x0, x1] = [Math.min(o.x, o.x + o.w), Math.max(o.x, o.x + o.w)];
    const [y0, y1] = [Math.min(o.y, o.y + o.h), Math.max(o.y, o.y + o.h)];
    if (fx >= x0 - tol && fx <= x1 + tol && fy >= y0 - tol && fy <= y1 + tol) return i;
  }
  return -1;
}

/** An object one layer up (+1, drawn later) or down. */
export function moveLayer(objs: TObj[], i: number, d: number): TObj[] {
  const j = i + d;
  if (i < 0 || i >= objs.length || j < 0 || j >= objs.length) return objs;
  const out = [...objs];
  [out[i], out[j]] = [out[j]!, out[i]!];
  return out;
}

const num = (v: unknown, lo: number, hi: number, d: number) => (typeof v === 'number' && Number.isFinite(v) ? Math.max(lo, Math.min(hi, v)) : d);
const color = (v: unknown, d: string) => (typeof v === 'string' && /^#[0-9a-f]{6}$/i.test(v) ? v.toLowerCase() : d);
const KINDS: ObjKind[] = ['text', 'rect', 'ellipse', 'line', 'image'];

/** A template read from the server, made sound (anything missing or out of range: as a new one has it). */
export function cleanTemplate(t: unknown, name = 'Template'): Template {
  const r = (t && typeof t === 'object' ? t : {}) as Record<string, unknown>;
  const b = (r.bg && typeof r.bg === 'object' ? r.bg : {}) as Record<string, unknown>;
  const bg: Background =
    b.kind === 'stored' && typeof b.key === 'string' && b.key ? { kind: 'stored', key: b.key.slice(0, 64) } : b.kind === 'color' ? { kind: 'color', color: color(b.color, '#000000') } : { kind: 'picture' };
  const objs = (Array.isArray(r.objs) ? r.objs : []).slice(0, MAX_OBJS).flatMap((x): TObj[] => {
    const o = (x && typeof x === 'object' ? x : {}) as Record<string, unknown>;
    const kind = KINDS.includes(o.kind as ObjKind) ? (o.kind as ObjKind) : null;
    if (!kind) return [];
    const d = newObj(kind);
    return [
      {
        kind,
        x: num(o.x, -1, 2, d.x),
        y: num(o.y, -1, 2, d.y),
        w: num(o.w, -2, 2, d.w),
        h: num(o.h, -2, 2, d.h),
        fill: color(o.fill, d.fill),
        line: color(o.line, d.line),
        filled: typeof o.filled === 'boolean' ? o.filled : d.filled,
        lw: num(o.lw, 0, 40, d.lw),
        alpha: num(o.alpha, 0, 100, d.alpha),
        shadow: typeof o.shadow === 'boolean' ? o.shadow : d.shadow,
        outline: typeof o.outline === 'boolean' ? o.outline : d.outline,
        font: FONTS.some((f) => f.id === o.font) ? (o.font as FontId) : d.font,
        bold: typeof o.bold === 'boolean' ? o.bold : d.bold,
        text: typeof o.text === 'string' ? o.text.slice(0, 160) : d.text,
        src: typeof o.src === 'string' && (o.src === 'their' || /^bg:.{1,64}$/.test(o.src)) ? o.src : d.src,
      },
    ];
  });
  const nm = typeof r.name === 'string' && r.name.trim() ? r.name.trim().slice(0, 48) : name;
  return { name: nm, bg, objs };
}

// ---- drawing ----

type Ctx = CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D;
/** The pictures a template draws: its background and picture objects (by src), each loaded, or null (missing). */
export type Pictures = Map<string, ImageBitmap | HTMLImageElement | null>;

export const fontCss = (o: TObj, px: number) => `${o.bold ? 700 : 400} ${px}px ${FONTS.find((f) => f.id === o.font)?.css ?? FONTS[0].css}`;

/** A picture drawn to fill `w` × `h` at (x, y): its middle at that shape (as the mode's picture is cropped). */
export function drawFitted(g: Ctx, img: ImageBitmap | HTMLImageElement, x: number, y: number, w: number, h: number): void {
  const sw = 'naturalWidth' in img ? img.naturalWidth : img.width;
  const sh = 'naturalHeight' in img ? img.naturalHeight : img.height;
  if (sw < 1 || sh < 1 || w < 1 || h < 1) return;
  const r = cropOf(sw, sh, Math.round(w), Math.round(h));
  g.drawImage(img, r.x, r.y, r.cw, r.ch, x, y, w, h);
}

/** A template's objects drawn over a picture of `W` × `H` (in order: later ones on top). Text widths are measured and
 * kept (`w`), for the editor's selection. */
export function drawObjs(g: Ctx, objs: TObj[], W: number, H: number, v: Vars, pics: Pictures): void {
  const unit = H / 256;
  const shadowOf = () => Math.max(1, Math.floor(H / 80));
  for (const o of objs) {
    const a = o.alpha / 100;
    g.save();
    g.globalAlpha = a;
    if (o.kind === 'text') {
      const s = expand(o.text, v);
      const px = Math.max(2, Math.round(o.h * H));
      g.font = fontCss(o, px);
      g.textBaseline = 'top';
      const x = Math.round(o.x * W);
      const y = Math.round(o.y * H);
      o.w = g.measureText(s).width / W;
      const r = o.outline ? Math.max(1, Math.round(o.lw * unit)) : 0;
      g.lineJoin = 'round';
      g.miterLimit = 2;
      if (o.shadow) {
        const sh = Math.max(1, Math.floor(px / 14));
        g.globalAlpha = 0.6 * a;
        g.fillStyle = g.strokeStyle = '#000000';
        if (r) {
          g.lineWidth = 2 * r;
          g.strokeText(s, x + sh, y + sh);
        }
        g.fillText(s, x + sh, y + sh);
        g.globalAlpha = a;
      }
      if (r) {
        g.strokeStyle = o.line;
        g.lineWidth = 2 * r;
        g.strokeText(s, x, y);
      }
      g.fillStyle = o.fill;
      g.fillText(s, x, y);
    } else if (o.kind === 'rect' || o.kind === 'image') {
      const x0 = Math.round(Math.min(o.x, o.x + o.w) * W);
      const y0 = Math.round(Math.min(o.y, o.y + o.h) * H);
      const w = Math.round(Math.abs(o.w) * W);
      const h = Math.round(Math.abs(o.h) * H);
      const b = Math.round(o.lw * unit);
      if (o.shadow) {
        const s = shadowOf();
        g.globalAlpha = 0.5 * a;
        g.fillStyle = '#000000';
        g.fillRect(x0 + w, y0 + s, s, h);
        g.fillRect(x0 + s, y0 + h, w - s, s);
        g.globalAlpha = a;
      }
      if (o.kind === 'image') {
        const img = pics.get(o.src);
        if (img) drawFitted(g, img, x0, y0, w, h);
        else {
          g.globalAlpha = 0.6 * a;
          g.fillStyle = '#5a5a5a';
          g.fillRect(x0, y0, w, h);
          g.globalAlpha = a;
        }
      } else if (o.filled) {
        g.fillStyle = o.fill;
        g.fillRect(x0 + b, y0 + b, w - 2 * b, h - 2 * b);
      }
      if (b > 0) {
        g.fillStyle = o.line;
        g.fillRect(x0, y0, w, b);
        g.fillRect(x0, y0 + h - b, w, b);
        g.fillRect(x0, y0 + b, b, h - 2 * b);
        g.fillRect(x0 + w - b, y0 + b, b, h - 2 * b);
      }
    } else if (o.kind === 'ellipse') {
      const cx = (o.x + o.w / 2) * W;
      const cy = (o.y + o.h / 2) * H;
      const rx = (Math.abs(o.w) / 2) * W;
      const ry = (Math.abs(o.h) / 2) * H;
      if (rx >= 1 && ry >= 1) {
        const b = o.lw * unit;
        const path = (dx: number, inset: number) => {
          g.beginPath();
          g.ellipse(cx + dx, cy + dx, Math.max(0.5, rx - inset), Math.max(0.5, ry - inset), 0, 0, 2 * Math.PI);
        };
        if (o.shadow) {
          g.globalAlpha = 0.5 * a;
          g.fillStyle = '#000000';
          path(shadowOf(), 0);
          g.fill();
          g.globalAlpha = a;
        }
        if (o.filled) {
          g.fillStyle = o.fill;
          path(0, b > 0 ? b : 0);
          g.fill();
        }
        if (b > 0) {
          g.strokeStyle = o.line;
          g.lineWidth = b;
          path(0, b / 2);
          g.stroke();
        }
      }
    } else if (o.kind === 'line') {
      const hw = Math.max(0.5, (o.lw * unit) / 2);
      const seg = (d: number) => {
        g.beginPath();
        g.moveTo(o.x * W + d, o.y * H + d);
        g.lineTo((o.x + o.w) * W + d, (o.y + o.h) * H + d);
      };
      g.lineWidth = 2 * hw;
      g.lineCap = 'round';
      if (o.shadow) {
        g.globalAlpha = 0.5 * a;
        g.strokeStyle = '#000000';
        seg(shadowOf());
        g.stroke();
        g.globalAlpha = a;
      }
      g.strokeStyle = o.line;
      seg(0);
      g.stroke();
    }
    g.restore();
  }
}

/** The background drawn over the whole picture: the picture chosen (or a stored one), its middle at the picture's shape;
 * a colour; black where there's none. */
export function drawBackground(g: Ctx, bg: Background, W: number, H: number, chosen: ImageBitmap | HTMLImageElement | null, pics: Pictures): void {
  g.fillStyle = bg.kind === 'color' ? bg.color : '#000000';
  g.fillRect(0, 0, W, H);
  const img = bg.kind === 'picture' ? chosen : bg.kind === 'stored' ? (pics.get(`bg:${bg.key}`) ?? null) : null;
  if (img) {
    g.imageSmoothingQuality = 'high';
    drawFitted(g, img, 0, 0, W, H);
  }
}

/** The picture to send: the background and the template's objects at the mode's size, as a PNG (drawn in `doc`, whose
 * fonts it uses). With no template: the picture chosen, cropped to the mode's shape. */
export async function compose(doc: Document, t: Template | null, W: number, H: number, chosen: ImageBitmap | HTMLImageElement | null, v: Vars, pics: Pictures): Promise<Blob> {
  const c = doc.createElement('canvas');
  c.width = W;
  c.height = H;
  const g = c.getContext('2d') as CanvasRenderingContext2D;
  if (t) await loadFonts(doc, t);
  drawBackground(g, t?.bg ?? { kind: 'picture' }, W, H, chosen, pics);
  if (t) drawObjs(g, t.objs, W, H, v, pics);
  return new Promise<Blob>((res, rej) => c.toBlob((b) => (b ? res(b) : rej(new Error('the picture could not be made'))), 'image/png'));
}

/** The pictures a template needs (its stored background and picture objects), by src. */
export function picturesOf(t: Template): string[] {
  const out = new Set<string>();
  if (t.bg.kind === 'stored') out.add(`bg:${t.bg.key}`);
  for (const o of t.objs) if (o.kind === 'image' && o.src) out.add(o.src);
  return [...out];
}

/** The fonts a template's text uses (to load before drawing: a canvas doesn't wait for a web font). */
export async function loadFonts(doc: Document, t: Template): Promise<void> {
  const fonts = doc.fonts;
  if (!fonts?.load) return;
  await Promise.all(t.objs.filter((o) => o.kind === 'text').map((o) => fonts.load(fontCss(o, 24)).catch(() => [])));
}

// ---- kept on the server ----

const blobs = () => import('../blobs');

export interface TplEntry {
  key: string;
  tpl: Template;
}

/** The session's templates (the four to begin with, kept on the server, when it has none yet). Sorted by name. */
export async function listTemplates(): Promise<TplEntry[]> {
  const B = await blobs();
  const list = await B.list<{ name?: string }>(TPL_STORE);
  if (list.length === 0) {
    const made: TplEntry[] = [];
    for (const t of defaults()) {
      const key = newKey();
      await saveTemplate(key, t);
      made.push({ key, tpl: t });
    }
    return sortByName(made);
  }
  const out: TplEntry[] = [];
  for (const b of list) {
    const bytes = await B.get(TPL_STORE, b.key).catch(() => null);
    if (!bytes) continue;
    try {
      out.push({ key: b.key, tpl: cleanTemplate(JSON.parse(new TextDecoder().decode(bytes)), b.meta?.name) });
    } catch {
      // (not a template: left out)
    }
  }
  return sortByName(out);
}

export const sortByName = (l: TplEntry[]) => [...l].sort((a, b) => a.tpl.name.localeCompare(b.tpl.name));

export async function saveTemplate(key: string, t: Template): Promise<void> {
  await (await blobs()).put(TPL_STORE, key, { name: t.name }, JSON.stringify(t));
}

export async function removeTemplate(key: string): Promise<void> {
  await (await blobs()).remove(TPL_STORE, key);
}

export function newKey(): string {
  return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
}

export async function listBackgrounds(): Promise<BgInfo[]> {
  const list = await (await blobs()).list<{ name?: string; w?: number; h?: number }>(BG_STORE);
  return list.map((b) => ({ key: b.key, name: b.meta?.name ?? b.key, w: b.meta?.w ?? 0, h: b.meta?.h ?? 0 })).sort((a, b) => a.name.localeCompare(b.name));
}

/** A background's bytes from the server (null: gone). */
export async function backgroundBytes(key: string): Promise<ArrayBuffer | null> {
  return (await blobs()).get(BG_STORE, key).catch(() => null);
}

/** The longest side a background is kept at (more than the largest mode, 800 × 616, needs). */
export const BG_SIDE = 1280;

/** A picture kept as a background: at most `BG_SIDE` a side, as a JPEG (a PNG if it has transparency... over black
 * anyway, so a JPEG). */
export async function addBackground(file: Blob, name: string): Promise<BgInfo> {
  const bmp = await createImageBitmap(file);
  const k = Math.min(1, BG_SIDE / Math.max(bmp.width, bmp.height));
  const [w, h] = [Math.max(1, Math.round(bmp.width * k)), Math.max(1, Math.round(bmp.height * k))];
  const c = document.createElement('canvas');
  c.width = w;
  c.height = h;
  const g = c.getContext('2d') as CanvasRenderingContext2D;
  g.fillStyle = '#000';
  g.fillRect(0, 0, w, h);
  g.imageSmoothingQuality = 'high';
  g.drawImage(bmp, 0, 0, w, h);
  bmp.close();
  const blob = await new Promise<Blob>((res, rej) => c.toBlob((b) => (b ? res(b) : rej(new Error('the picture could not be made'))), 'image/jpeg', 0.92));
  const key = newKey();
  const info = { name: name.slice(0, 64) || 'Background', w, h };
  await (await blobs()).put(BG_STORE, key, info, blob);
  return { key, ...info };
}

export async function removeBackground(key: string): Promise<void> {
  await (await blobs()).remove(BG_STORE, key);
}
