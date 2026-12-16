// The readout of what a control is adjusting (ui/readoutctl.ts): over the page for a moment, then gone.

import { useEffect, useState, useSyncExternalStore } from 'react';
import * as R from './readoutctl';

const SHOW_MS = 1200;

export function Readout() {
  const s = useSyncExternalStore(R.subscribe, R.current, R.current);
  const [, expire] = useState(0);
  useEffect(() => {
    if (!s) return;
    const t = setTimeout(() => expire((n) => n + 1), SHOW_MS + 20);
    return () => clearTimeout(t);
  }, [s]);
  if (!s || Date.now() - s.at > SHOW_MS) return null;
  return (
    <div className="readout" role="status" aria-live="polite">
      {s.text}
    </div>
  );
}
