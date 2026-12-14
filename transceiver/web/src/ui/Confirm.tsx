/** A question asked in the page, as a modal over it: unlike the browser's own confirm(), it doesn't stop the page
 *  (its meters, audio and links keep running while it's open). Esc or a click outside is No. */
import { useEffect, useRef, type ReactNode } from 'react';
import { createPortal } from 'react-dom';

export function Confirm({
  title,
  children,
  yes,
  danger,
  onYes,
  onNo,
}: {
  title: string;
  children?: ReactNode;
  /** The Yes button's words: what it does. */
  yes: string;
  /** Yes does something hard to undo: its button in red. */
  danger?: boolean;
  onYes: () => void;
  onNo: () => void;
}) {
  const no = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    no.current?.focus();
    const esc = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation();
        onNo();
      }
    };
    window.addEventListener('keydown', esc, true);
    return () => window.removeEventListener('keydown', esc, true);
  }, [onNo]);
  return createPortal(
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && onNo()}>
      <section className="picker confirm" role="alertdialog" aria-modal="true" aria-label={title}>
        <header>
          <h2>{title}</h2>
        </header>
        {children && <div className="confirm-body">{children}</div>}
        <div className="confirm-foot">
          <button className="btn" ref={no} onClick={onNo}>
            Cancel
          </button>
          <button className={`btn ${danger ? 'danger' : 'primary'}`} onClick={onYes}>
            {yes}
          </button>
        </div>
      </section>
    </div>,
    document.body,
  );
}
