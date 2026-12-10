// Decoded CW as the client keeps it: appended as it arrives, the newest kept.

export const KEEP = 400;

/** `prev` with `add` after it: runs of spaces made one, nothing before the first character, at most `keep` kept
 * (cut at a word where it can be). */
export function append(prev: string, add: string, keep = KEEP): string {
  let s = (prev + add).replace(/ {2,}/g, ' ').replace(/^ +/, '');
  if (s.length > keep) {
    s = s.slice(s.length - keep);
    const sp = s.indexOf(' ');
    if (sp >= 0 && sp < 20) s = s.slice(sp + 1);
  }
  return s;
}
