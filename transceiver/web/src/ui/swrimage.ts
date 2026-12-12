// The SWR sweep's charts as a picture (PNG): those on screen, as they're drawn there, each with what it says written
// under it, and the radio, the antenna and the time (local and UTC) at the top. Made as one SVG and drawn at twice the size.

import { winOf } from './winof';

export interface Cell {
  title: string;
  verdict: string;
  /** The chart's own marks (the inside of its svg), and its size. */
  marks: string;
  w: number;
  h: number;
  lines: [string, string][];
}

const esc = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
const SANS = "'IBM Plex Sans', system-ui, sans-serif";
const MONO = "'IBM Plex Mono', ui-monospace, Menlo, Consolas, monospace";
const PAD = 16;
const LINE = 18;
export const TITLE = 'HL2TRX VSWR Sweep';

/** A time as a picture's heading has it: local, with its zone, and UTC, each with its date (they may differ). */
export function times(ms: number, zone?: string): string {
  const f = (timeZone?: string) => {
    const p = Object.fromEntries(new Intl.DateTimeFormat('en-GB', { timeZone, day: 'numeric', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit', hourCycle: 'h23', timeZoneName: 'short' }).formatToParts(ms).map((x) => [x.type, x.value]));
    return { text: `${p.day} ${p.month} ${p.year} ${p.hour}:${p.minute}`, zone: p.timeZoneName };
  };
  const l = f(zone);
  return `${l.text} local (${l.zone}) · ${f('UTC').text} UTC`;
}

/** One picture of them all: two to a row when there's more than one. */
export function compose(cells: Cell[], subs: string[], key: [string, string][], c: { bg: string; line: string; text: string; dim: string }): { svg: string; w: number; h: number } {
  const cols = cells.length > 1 ? 2 : 1;
  const cw = Math.max(...cells.map((x) => x.w)) + 2;
  const w = PAD + cols * (cw + PAD);
  const t = (x: number, y: number, s: string, o: { size?: number; weight?: number; fill?: string; mono?: boolean } = {}) =>
    `<text x="${x}" y="${y}" font-family="${o.mono ? MONO : SANS}" font-size="${o.size ?? 12}" font-weight="${o.weight ?? 400}" fill="${o.fill ?? c.text}">${esc(s)}</text>`;
  const out = [t(PAD, 34, TITLE, { size: 21, weight: 600 }), ...subs.map((s, i) => t(PAD, 57 + i * LINE, s, { size: 13, fill: c.dim }))];
  const ky = 57 + subs.length * LINE;
  let kx = PAD;
  for (const [name, colour] of key) {
    out.push(`<rect x="${kx}" y="${ky - 7}" width="12" height="5" rx="1" fill="${esc(colour)}"/>`, t(kx + 17, ky, name, { size: 11, fill: c.dim }));
    kx += 30 + name.length * 6.5;
  }
  let y = ky + 13;
  for (let i = 0; i < cells.length; i += cols) {
    const row = cells.slice(i, i + cols);
    const rh = Math.max(...row.map((x) => 34 + x.h + 14 + x.lines.length * LINE));
    row.forEach((x, n) => {
      const left = PAD + n * (cw + PAD);
      out.push(
        `<rect x="${left + 0.5}" y="${y + 0.5}" width="${cw - 1}" height="${rh - 1}" rx="3" fill="none" stroke="${c.line}"/>`,
        t(left + 12, y + 23, x.title, { size: 15, weight: 600 }),
        t(left + 12 + x.title.length * 9 + 10, y + 23, x.verdict, { fill: c.dim }),
        `<g transform="translate(${left + 1} ${y + 34})">${x.marks}</g>`,
        ...x.lines.flatMap(([k, v], j) => [t(left + 12, y + 34 + x.h + 16 + j * LINE, k, { fill: c.dim }), t(left + 80, y + 34 + x.h + 16 + j * LINE, v, { size: 11.5, mono: true })]),
      );
    });
    y += rh + PAD;
  }
  return { svg: `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${y}" viewBox="0 0 ${w} ${y}"><rect width="100%" height="100%" fill="${c.bg}"/>${out.join('')}</svg>`, w, h: y };
}

const STYLES = ['fill', 'fill-opacity', 'stroke', 'stroke-width', 'stroke-dasharray', 'stroke-linejoin', 'stroke-linecap', 'font-family', 'font-size', 'font-weight', 'paint-order'];

/** A chart's marks with the page's styles written into each (a picture has no style sheet). */
export function marksOf(svg: SVGSVGElement): string {
  const win = winOf(svg);
  const copy = svg.cloneNode(true) as SVGSVGElement;
  const to = copy.querySelectorAll<SVGElement>('*');
  svg.querySelectorAll('*').forEach((from, i) => {
    const s = win.getComputedStyle(from);
    to[i]!.setAttribute('style', STYLES.map((k) => `${k}:${s.getPropertyValue(k)}`).join(';'));
    to[i]!.removeAttribute('class');
  });
  return copy.innerHTML;
}

export async function save(near: Element, name: string, p: { svg: string; w: number; h: number }): Promise<void> {
  const doc = near.ownerDocument;
  const img = new (winOf(near).Image)();
  img.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(p.svg)}`;
  await img.decode();
  const c = doc.createElement('canvas');
  c.width = p.w * 2;
  c.height = p.h * 2;
  const g = c.getContext('2d')!;
  g.scale(2, 2);
  g.drawImage(img, 0, 0, p.w, p.h);
  const blob = await new Promise<Blob | null>((ok) => c.toBlob(ok, 'image/png'));
  if (!blob) throw new Error('the browser couldn’t make the picture');
  const a = doc.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = name;
  a.click();
  window.setTimeout(() => URL.revokeObjectURL(a.href), 10_000);
}
