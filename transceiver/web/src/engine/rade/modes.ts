// The RADE panel's Mode filter: the stations on FreeDV Reporter's list by the mode they last transmitted in, as
// their program reports it ("RADEV1", "RADEV2"). Nothing chosen: every station.

/** The RADE modes always offered, whether or not a station on the list uses one now. */
export const RADE_MODES = ['RADEV1', 'RADEV2'] as const;

/** Whether a station whose last transmission was in `mode` passes: anything when none is chosen; else only those
 * whose mode is one chosen (a station that hasn't transmitted yet has no mode, so it doesn't). */
export function modePasses(chosen: readonly string[], mode: string): boolean {
  return chosen.length === 0 || chosen.includes(mode.trim().toUpperCase());
}

/** The modes to offer: the RADE ones, any other RADE mode a station on the list reports, and any chosen before
 * that's in neither (kept, so it can be taken off). */
export function modeItems(modes: readonly string[], chosen: readonly string[]): { key: string; label: string }[] {
  const out: string[] = [...RADE_MODES];
  for (const m of modes.map((x) => x.trim().toUpperCase()))
    if (m.startsWith('RADE') && !out.includes(m)) out.push(m);
  for (const m of chosen) if (!out.includes(m)) out.push(m);
  return out.map((m) => ({ key: m, label: m }));
}
