// RTTY's figures shift lost: Baudot's figures and letters share codes, so a hit on the shift reads 599 as TOO.

const TOP = 'PQWERTYUIO';

/** The figures a word of the top row's letters was (TOO: 599); null if it can't have been figures. */
export function unshifted(w: string): string | null {
  let out = '';
  for (const c of w) {
    const d = TOP.indexOf(c);
    if (d < 0) return null;
    out += d;
  }
  return out || null;
}
