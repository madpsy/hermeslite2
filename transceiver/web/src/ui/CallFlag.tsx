// A call's country flag (none while the country table loads, or for a call it doesn't place), its country's name on
// hovering: drawn again once the table is in.

import { useEffect, useState } from 'react';
import * as cty from '../engine/cty';

export function CallFlag({ call }: { call: string }) {
  const [, setReady] = useState(false);
  useEffect(() => cty.onReady(() => setReady(true)), []);
  const e = call ? cty.lookup(call) : null;
  const f = e ? cty.flag(e.iso2) : '';
  return f ? (
    <span className="flag" title={e?.name}>
      {f}
    </span>
  ) : null;
}
