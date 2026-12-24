/** A dialog of the log window: over it, Esc or a click outside closes it, the cursor put in it as it opens and back
 *  where it was as it closes. */
import { useEffect, useRef, type ReactNode } from 'react';

export function LogDialog({ title, onClose, wide, foot, children }: { title: string; onClose: () => void; wide?: boolean; foot?: ReactNode; children: ReactNode }) {
  const box = useRef<HTMLElement>(null);
  useEffect(() => {
    const doc = box.current?.ownerDocument;
    const was = doc?.activeElement as HTMLElement | null;
    if (!box.current?.contains(was)) (box.current?.querySelector<HTMLElement>('[data-first]') ?? box.current)?.focus();
    return () => {
      if (was?.isConnected) was.focus();
    };
  }, []);
  return (
    <div
      className="picker-wrap"
      onClick={(e) => e.target === e.currentTarget && onClose()}
      onKeyDown={(e) => {
        if (e.key !== 'Escape') return;
        e.stopPropagation();
        onClose();
      }}
    >
      <section className={`picker log-dlg ${wide ? 'wide' : ''}`} role="dialog" aria-modal="true" aria-label={title} tabIndex={-1} ref={box}>
        <header>
          <h2>{title}</h2>
          <button className="btn" onClick={onClose} aria-label="Close">
            ×
          </button>
        </header>
        <div className="log-dlg-body">{children}</div>
        {foot && <div className="confirm-foot log-dlg-foot">{foot}</div>}
      </section>
    </div>
  );
}
