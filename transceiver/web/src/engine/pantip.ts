// The tooltip at the pointer over a spectrum or waterfall: what it says and where it goes.

/** A frequency, to the digits the view's pixels tell apart (never coarser than 1 kHz). */
export function tipHz(hz: number, hzPerPx: number): string {
  const digits = Math.min(6, Math.max(3, 6 - Math.floor(Math.log10(Math.max(1, hzPerPx)))));
  return `${(hz / 1e6).toFixed(digits)} MHz`;
}

/** The level there (in the view's resolution bandwidth); a dash where no line has come for it yet. */
export function tipLevel(db: number | null): string {
  return db !== null && Number.isFinite(db) ? `${db.toFixed(1)} dBm` : '\u2014 dBm';
}

/** Its top left corner, for the pointer at (x, y) and its size (w, h), in a box (W, H): below and right of a pointer,
 * above a finger, on the other side where it wouldn't fit, and always inside. */
export function tipPlace(x: number, y: number, w: number, h: number, W: number, H: number, touch = false): [number, number] {
  const gap = touch ? 28 : 14;
  const right = x + 14 + w <= W;
  const below = touch ? y - gap - h < 0 : y + gap + h <= H;
  const tx = right ? x + 14 : x - 14 - w;
  const ty = below ? y + gap : y - gap - h;
  return [Math.round(Math.max(0, Math.min(tx, W - w))), Math.round(Math.max(0, Math.min(ty, H - h)))];
}
