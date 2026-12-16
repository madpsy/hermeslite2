// The catalogue's entries whose state lives in a panel or window of the page (the Transmit panel's microphone, VOX,
// compressor, monitor; the voice keyer's messages; ...): the panel offers them here while it's mounted, through the
// same setters its own controls use, and ui/ctltargets.ts reaches them by id. One not offered now (its panel isn't
// there) does nothing.

export interface Provider {
  get?(): number | undefined;
  set?(v: number): void;
  on?(): boolean | undefined;
  setOn?(on: boolean): void;
  run?(): void;
}

const providers = new Map<string, Provider>();

/** Offer entries (id → how); returns their withdrawal. */
export function provide(map: Record<string, Provider>): () => void {
  for (const [id, p] of Object.entries(map)) providers.set(id, p);
  return () => {
    for (const [id, p] of Object.entries(map)) if (providers.get(id) === p) providers.delete(id);
  };
}

export function provider(id: string): Provider | undefined {
  return providers.get(id);
}
