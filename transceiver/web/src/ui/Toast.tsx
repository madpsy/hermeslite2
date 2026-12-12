import { useEffect, useRef, useState } from 'react';
import { useStore } from '../store';

/** The passing message: bottom centre, read out by screen readers, gone after 4 s (or a tap). In the main window
 * always; in a window of our own (`own`: its element) when it's the one in use, so what's said of a click there is
 * seen there. */
export function Toast({ own }: { own?: HTMLElement }) {
  const notice = useStore((s) => s.notice);
  const [shown, setShown] = useState<string | null>(null);
  // (a window opened after a message doesn't show it again)
  const seen = useRef(own ? notice : null);
  useEffect(() => {
    if (!notice || notice === seen.current) return;
    if (own && !own.ownerDocument.hasFocus()) return;
    setShown(notice.text);
    const t = window.setTimeout(() => setShown(null), 4000);
    return () => clearTimeout(t);
  }, [notice, own]);
  return (
    <div className="toast" role="status" aria-live="polite" hidden={shown === null} onClick={() => setShown(null)}>
      {shown}
    </div>
  );
}
