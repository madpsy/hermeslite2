import { useEffect, useState } from 'react';
import { useStore } from '../store';

/** The passing message: bottom centre, read out by screen readers, gone after 4 s (or a tap). */
export function Toast() {
  const notice = useStore((s) => s.notice);
  const [shown, setShown] = useState<string | null>(null);
  useEffect(() => {
    if (!notice) return;
    setShown(notice.text);
    const t = window.setTimeout(() => setShown(null), 4000);
    return () => clearTimeout(t);
  }, [notice]);
  return (
    <div className="toast" role="status" aria-live="polite" hidden={shown === null} onClick={() => setShown(null)}>
      {shown}
    </div>
  );
}
