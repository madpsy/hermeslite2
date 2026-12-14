// Reset to defaults. The wipe happens at the next start (main.tsx, once the session is loaded and before anything has
// read a setting): done in the running page, a pending save could write an old value back after it.

/** Kept through a reset: what was made rather than set. */
export const KEEP: Record<string, string> = {
  'hl2trx.session': 'the server’s session for this browser (not a setting)',
  'hl2trx.station': 'your callsign and locator',
  'hl2trx.memories': 'your memories',
  'hl2trx.txProfiles': 'your transmit profiles',
  'hl2trx.cwMemories': 'your CW messages',
  'hl2trx.monitors': 'your saved layouts',
};

const FLAG = 'hl2trx.resetPending';

/** Ask for a reset at the next start (then reload). */
export function request(st: Pick<Storage, 'setItem'> = localStorage): void {
  st.setItem(FLAG, '1');
}

/** If a reset was asked for, every setting goes (all but KEEP). The keys removed. */
export function apply(st: Pick<Storage, 'getItem' | 'removeItem' | 'key' | 'length'>): string[] {
  if (st.getItem(FLAG) === null) return [];
  const gone: string[] = [];
  for (let i = st.length - 1; i >= 0; i--) {
    const k = st.key(i);
    if (k !== null && k.startsWith('hl2trx.') && !(k in KEEP)) gone.push(k);
  }
  for (const k of gone) st.removeItem(k);
  return gone;
}
