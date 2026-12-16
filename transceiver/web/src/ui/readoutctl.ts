// A short readout while a control adjusts something ("Drive −4.5 dB", "Tuning step 100 Hz"): shown for a moment by
// ui/Readout.tsx, the latest replacing the last.

export interface Shown {
  text: string;
  at: number;
}

let now: Shown | null = null;
const subs = new Set<() => void>();

export function show(text: string): void {
  now = { text, at: Date.now() };
  for (const f of subs) f();
}

export function current(): Shown | null {
  return now;
}

export function subscribe(f: () => void): () => void {
  subs.add(f);
  return () => void subs.delete(f);
}
